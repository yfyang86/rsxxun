//! A workbook in Markdown, with the IR's JSON written beside it in the
//! same pass.
//!
//! Nothing here holds a sheet whole. Cells come from a [`SheetSource`] in
//! batches, are rendered on the pool's threads, and are written in order:
//! a row to the Markdown, a line to the JSON. The Markdown is the grid as
//! the application shows it — column letters over the table, row numbers
//! down its first column — so that every value has its address and a
//! formula's `A1` can be found:
//!
//! ```text
//! # sales.xlsx
//!
//! ## Summary
//!
//! |  | A | B | C |
//! |---|---|---|---|
//! | 1 | Item | Qty | Price |
//! | 2 | Apple | 3 | 1.5 |
//! | 3 | Total | 3 $=SUM(B2:B2)$ | 4.5 $=B2*C2$ |
//!
//! - **B3** — Ada (2026-11-24T10:00:00Z): check the sum
//! ```
//!
//! - **The used range**: from the first to the last row and column with a
//!   value or a formula. A row with nothing in it is not written; a gap
//!   of one empty row is an empty row, a gap of two or more is one row
//!   `| … |`.
//! - **A cell shows its value as the application shows it** (its number
//!   format applied), then its formula: inline math beside a value
//!   (`30 $=SUM(A1:A2)$`), display math when the cell holds nothing else
//!   (`\[=VLOOKUP(…)\]`). The formula is verbatim, with its `=`; a pipe
//!   in a cell is `\|`, as a pipe table needs.
//! - **After the table**: comments by address, pictures and text boxes,
//!   and a line on merged cells and hidden rows and columns. Defined
//!   names close the file.
//! - **The JSON** is `{"source": …, "ir": …}` as for any bundle, with the
//!   cells one to a line.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::Arc;

use crate::ir::json_stream::Json;
use crate::ir::sheets::{Batch, CellComment, Rendered, SheetHead, SheetSource, WorkbookStats, cell_json};
use crate::ir::{Block, BlockKind, Bundle, Cell, Comment, DefinedName, Formula, Kind, LinkTarget, Loss, Range, Resource, ResourceId, Sheet, SheetDoc, Source, Styles, column_letters, plain_text};
use crate::tasks::{Config as PoolConfig, Pool, Ticket};

use super::gfm::{anchor_slug, escape_text, url_target};

/// What the batches of a sheet are rendered against.
pub struct RenderContext {
    /// The first row of the batch, 0-based.
    pub from: u32,
    /// The first and the last column of the sheet's used range, 0-based.
    pub columns: (u32, u32),
    /// Where a link to a sheet of this workbook goes, by sheet name.
    pub sheet_anchors: Arc<HashMap<String, String>>,
}

/// A workbook already in the IR, as a source.
pub struct DocSource<'a> {
    doc: &'a SheetDoc,
    heads: Vec<SheetHead>,
    names: &'a [DefinedName],
    losses: &'a [Loss],
    /// Per sheet: the first cell not handed over yet.
    cursor: Vec<usize>,
}

impl<'a> DocSource<'a> {
    pub fn new(doc: &'a SheetDoc, names: &'a [DefinedName], losses: &'a [Loss]) -> DocSource<'a> {
        let heads = doc.sheets.iter().map(head_of).collect();
        let cursor = vec![0; doc.sheets.len()];
        DocSource { doc, heads, names, losses, cursor }
    }
}

/// A sheet's head: the sheet without its cells, and its used range.
pub fn head_of(sheet: &Sheet) -> SheetHead {
    let used = sheet.cells.iter().fold(None::<Range>, |used, &(row, col, _)| match used {
        None => Some(Range::new((row, col), (row, col))),
        Some(used) => Some(Range::new(
            (used.start.0.min(row), used.start.1.min(col)),
            (used.end.0.max(row), used.end.1.max(col)),
        )),
    });
    SheetHead {
        id: sheet.id.clone(),
        name: sheet.name.clone(),
        visibility: sheet.visibility,
        merged: sheet.merged.clone(),
        cols: sheet.cols.clone(),
        rows: sheet.rows.clone(),
        freeze: sheet.freeze,
        drawings: sheet.drawings.clone(),
        tables: sheet.tables.clone(),
        validations: sheet.validations.clone(),
        conditional_formats: sheet.conditional_formats.clone(),
        print: sheet.print.clone(),
        used,
    }
}

impl SheetSource for DocSource<'_> {
    fn sheets(&self) -> &[SheetHead] {
        &self.heads
    }

    fn names(&self) -> &[DefinedName] {
        self.names
    }

    fn losses(&self) -> &[Loss] {
        self.losses
    }

    fn next_batch(&mut self, sheet: usize, from: u32, rows: usize, cells: usize) -> Option<Batch> {
        let cells_of = &self.doc.sheets[sheet].cells;
        let last = self.heads[sheet].used?.end.0;
        if from > last {
            return None;
        }
        let start = self.cursor[sheet];
        let limit_row = from.saturating_add(rows.min(u32::MAX as usize) as u32);
        let mut end = start;
        while end < cells_of.len() && cells_of[end].0 < limit_row && end - start < cells {
            end += 1;
        }
        // A row is never cut in two.
        while end < cells_of.len() && end > start && cells_of[end].0 == cells_of[end - 1].0 {
            end += 1;
        }
        self.cursor[sheet] = end;
        // The last batch runs to the end of the used range.
        let through = if end == cells_of.len() { last } else { cells_of[end - 1].0 };
        Some(Batch {
            through,
            cells: cells_of[start..end].to_vec(),
            // Already in the IR: every cell shows what it shows.
            show: Box::new(|_| {}),
        })
    }
}

/// Rows of the work, for the pool's progress: every row of every used range.
pub fn rows_of_work(source: &dyn SheetSource) -> u64 {
    source.sheets().iter().filter_map(|head| head.used.map(|used| u64::from(used.end.0 - used.start.0 + 1))).sum()
}

/// Where the outputs go.
pub struct Outputs<'a> {
    pub markdown: &'a mut dyn Write,
    /// The IR as JSON, written with the Markdown.
    pub json: Option<&'a mut dyn Write>,
}

/// What the JSON says of where the workbook came from and what it holds
/// beside its cells.
pub struct Frame<'a> {
    pub source: &'a Source,
    pub resources: &'a [Resource],
    pub styles: &'a Styles,
}

/// Writes a workbook through the pool: the Markdown, and the IR's JSON
/// beside it. The source is read once. A pool that is stopped ends the
/// writing with its reason, and what was written is the caller's to remove.
pub fn write_workbook(
    source: &mut dyn SheetSource,
    frame: &Frame,
    links: &HashMap<ResourceId, String>,
    pool: &Pool,
    mut outputs: Outputs,
) -> anyhow::Result<WorkbookStats> {
    let heads = source.sheets().to_vec();
    let sheet_anchors = Arc::new(heads.iter().map(|head| (head.name.clone(), anchor_slug(&head.heading()))).collect::<HashMap<_, _>>());
    let mut stats = WorkbookStats { sheets: heads.len(), ..WorkbookStats::default() };
    let md = &mut outputs.markdown;
    let mut json = outputs.json.map(Json::new);

    let comment = super::markdown::loss_comment(source.losses());
    if !comment.is_empty() {
        writeln!(md, "{comment}")?;
    }
    writeln!(md, "# {}\n", escape_text(&frame.source.name))?;
    if let Some(json) = &mut json {
        json.begin_object()?;
        json.field("source", frame.source)?;
        json.object_field("ir")?;
        json.object_field("kind")?;
        json.object_field("Sheets")?;
        json.array_field("sheets")?;
    }

    for (index, head) in heads.iter().enumerate() {
        if let Some(cancel) = pool.stopped_why() {
            return Err(cancel.into());
        }
        writeln!(md, "## {}\n", escape_text(&head.heading()))?;
        if let Some(json) = &mut json {
            json.begin_object()?;
            json.field("id", &head.id)?;
            json.field("name", &head.name)?;
            json.field("visibility", &head.visibility)?;
            json.field("merged", &head.merged)?;
            json.field("cols", &head.cols)?;
            json.field("rows", &head.rows)?;
            json.field("freeze", &head.freeze)?;
            json.field("drawings", &head.drawings)?;
            json.field("tables", &head.tables)?;
            json.field("validations", &head.validations)?;
            json.field("conditional_formats", &head.conditional_formats)?;
            json.field("print", &head.print)?;
            json.array_field("cells")?;
        }
        let written = match head.used {
            None => {
                writeln!(md, "_(empty)_\n")?;
                Written::default()
            }
            Some(used) => {
                let written = write_sheet(source, index, used, &sheet_anchors, pool, md, json.as_mut())?;
                // The table ends; a blank line before what follows it.
                writeln!(md)?;
                written
            }
        };
        if let Some(json) = &mut json {
            json.end_array()?;
            json.end_object()?;
        }
        stats.rows += written.rows;
        stats.cells += written.cells;
        stats.formulas += written.formulas;
        stats.comments += written.comments.len();
        after_table(head, &written.comments, links, md)?;
    }

    if let Some(mut json) = json.take() {
        // The sheets, then the object of `Sheets` and that of `kind`.
        json.end_array()?;
        json.end_object()?;
        json.end_object()?;
        // What the IR holds beside its kind.
        json.field("resources", frame.resources)?;
        json.field("styles", frame.styles)?;
        json.field("names", source.names())?;
        json.field("losses", source.losses())?;
        // `ir`, then the file.
        json.end_object()?;
        json.end_object()?;
        json.finish().flush()?;
    }
    write_names(source.names(), md)?;
    md.flush()?;
    Ok(stats)
}

/// What one sheet's rows came to.
#[derive(Debug, Default, Clone)]
struct Written {
    /// Rows of the used range.
    rows: u64,
    cells: u64,
    formulas: u64,
    comments: Vec<CellComment>,
}

/// One sheet's rows: cut into batches, rendered by the pool, written in
/// order.
fn write_sheet(
    source: &mut dyn SheetSource,
    index: usize,
    used: Range,
    sheet_anchors: &Arc<HashMap<String, String>>,
    pool: &Pool,
    md: &mut dyn Write,
    mut json: Option<&mut Json<&mut dyn Write>>,
) -> anyhow::Result<Written> {
    let ((r0, c0), (r1, c1)) = (used.start, used.end);
    // The head of the table: the column letters over their cells.
    let mut header = String::from("|  |");
    let mut rule = String::from("|---|");
    for col in c0..=c1 {
        header.push_str(&format!(" {} |", column_letters(col)));
        rule.push_str("---|");
    }
    writeln!(md, "{header}\n{rule}")?;
    let sheet_anchors = Arc::clone(sheet_anchors);
    let mut written = Written::default();
    // Rendered batches not yet written, with the rows each covers:
    // (ticket, rows, cells).
    let mut queued: VecDeque<(Ticket<Rendered>, u32, u64)> = VecDeque::new();
    // The first row of the used range no batch covers yet.
    let mut from = r0;
    let mut slicing = true;
    loop {
        if let Some(cancel) = pool.stopped_why() {
            return Err(cancel.into());
        }
        let step = pool.step();
        while slicing && queued.len() < step.window {
            match source.next_batch(index, from, step.rows, step.cells) {
                Some(Batch { through, mut cells, show }) => {
                    let rows = through - from + 1;
                    let count = cells.len() as u64;
                    let context = Arc::new(RenderContext { from, columns: (c0, c1), sheet_anchors: Arc::clone(&sheet_anchors) });
                    let ticket = pool.submit(move || {
                        show(&mut cells);
                        Ok(render_rows(cells, &context))
                    });
                    queued.push_back((ticket, rows, count));
                    from = through + 1;
                    slicing = through < r1;
                }
                None => slicing = false,
            }
        }
        let Some((ticket, rows, count)) = queued.pop_front() else { break };
        let rendered = pool.take(ticket)?;
        for line in &rendered.markdown {
            writeln!(md, "{line}")?;
        }
        if let Some(json) = json.as_deref_mut() {
            for cell in &rendered.json {
                json.element(cell)?;
            }
        }
        let bytes = |lines: &[String]| lines.iter().map(|line| line.len() as u64).sum::<u64>();
        written.cells += count;
        written.formulas += count_formulas(&rendered);
        written.comments.extend(rendered.comments);
        pool.progress(u64::from(rows), count, bytes(&rendered.markdown) + bytes(&rendered.json));
    }
    written.rows = u64::from(r1 - r0 + 1);
    Ok(written)
}

/// A batch's cells with a formula, read off its JSON lines.
fn count_formulas(rendered: &Rendered) -> u64 {
    rendered.json.iter().filter(|line| line.contains("\"formula\":")).count() as u64
}

/// An empty row of the table: its number, and nothing in its columns.
fn empty_row(row: u32, columns: usize) -> String {
    format!("| {} |{}", row + 1, "  |".repeat(columns))
}

/// A gap of empty rows, left out.
fn gap_row(columns: usize) -> String {
    format!("| … |{}", "  |".repeat(columns))
}

/// Renders the cells of one batch: a line to the Markdown per row, a line
/// to the JSON per cell.
pub fn render_rows(cells: Vec<(u32, u32, Cell)>, context: &RenderContext) -> Rendered {
    let mut rendered = Rendered::default();
    let (c0, c1) = context.columns;
    let width = (c1 - c0 + 1) as usize;
    // The first row not yet accounted for: rows with nothing in them
    // before the next one are an empty row, or a gap.
    let mut next_row = context.from;
    let mut i = 0;
    while i < cells.len() {
        let row = cells[i].0;
        let gap = row.saturating_sub(next_row);
        if gap == 1 {
            rendered.markdown.push(empty_row(next_row, width));
        } else if gap >= 2 {
            rendered.markdown.push(gap_row(width));
        }
        next_row = row + 1;
        let mut line = format!("| {} |", row + 1);
        // The first column not yet written in the row.
        let mut col = c0;
        while i < cells.len() && cells[i].0 == row {
            let (at, cell) = (cells[i].1, &cells[i].2);
            while col < at {
                line.push_str("  |");
                col += 1;
            }
            if col <= c1 {
                line.push(' ');
                line.push_str(&cell_text(cell, &context.sheet_anchors));
                line.push_str(" |");
                col += 1;
            }
            rendered.json.push(cell_json(row, at, cell));
            if let Some(comment) = &cell.comment {
                rendered.comments.push(CellComment { row, col: at, comment: comment.clone() });
            }
            i += 1;
        }
        while col <= c1 {
            line.push_str("  |");
            col += 1;
        }
        rendered.markdown.push(line);
    }
    rendered
}

/// What a cell says in the table.
pub fn cell_text(cell: &Cell, sheet_anchors: &HashMap<String, String>) -> String {
    let mut text = escape_cell(&cell.shown);
    if let Some(formula) = &cell.formula {
        let formula = formula_text(formula);
        if text.is_empty() {
            // A cell that holds nothing else: display math.
            text = format!("\\[{formula}\\]");
        } else {
            text.push_str(&format!(" ${formula}$"));
        }
    }
    if let Some(target) = &cell.hyperlink {
        let url = match target {
            LinkTarget::External(url) => Some(url_target(url)),
            LinkTarget::Relative(path) => Some(url_target(path)),
            // Inside this workbook: the section of the sheet it names, when there is one.
            LinkTarget::Anchor(place) => sheet_anchors.get(&sheet_of(place)).map(|anchor| format!("#{anchor}")),
        };
        if let Some(url) = url.filter(|_| !text.is_empty()) {
            text = format!("[{text}]({url})");
        }
    }
    text
}

/// A cell's value as Markdown: markup escaped, a line break `<br>`.
fn escape_cell(shown: &str) -> String {
    escape_text(shown.trim()).replace('\r', "").replace('\n', "<br>")
}

/// `=SUM(A1:A2)` as the formula bar shows it, an array formula in its
/// braces; on one line, with a pipe safe in a pipe table.
pub fn formula_text(formula: &Formula) -> String {
    let text = formula.text.trim();
    let with_equals = if text.starts_with('=') { text.to_string() } else { format!("={text}") };
    let safe = with_equals.replace('|', "\\|").replace(['\n', '\r'], " ");
    if formula.array.is_some() { format!("{{{safe}}}") } else { safe }
}

/// The sheet a place inside the workbook names: `Sheet2!A1` is `Sheet2`;
/// a bare name is a sheet's own.
fn sheet_of(place: &str) -> String {
    match place.split_once('!') {
        Some((sheet, _)) => sheet.trim_matches('\'').replace("''", "'"),
        None => place.to_string(),
    }
}

/// What comes under a sheet's table: comments, pictures and text boxes,
/// and what the table cannot show.
fn after_table(head: &SheetHead, comments: &[CellComment], links: &HashMap<ResourceId, String>, md: &mut dyn Write) -> anyhow::Result<()> {
    // Paragraphs, separated by a blank line.
    let mut parts = Vec::new();
    if !comments.is_empty() {
        let mut comments = comments.to_vec();
        comments.sort_by_key(|comment| (comment.row, comment.col));
        let lines: Vec<String> = comments
            .iter()
            .flat_map(|CellComment { row, col, comment }| {
                let author = signed(comment);
                let lead = if author.is_empty() { String::new() } else { format!(" — {author}") };
                let said = format!("- **{}**{lead}: {}", Range::new((*row, *col), (*row, *col)).a1(), escape_cell(&plain_text(&comment.blocks)));
                let replies = comment.replies.iter().map(|reply| {
                    let author = signed(reply);
                    let lead = if author.is_empty() { String::new() } else { format!("{author}: ") };
                    format!("  - {lead}{}", escape_cell(&plain_text(&reply.blocks)))
                });
                std::iter::once(said).chain(replies)
            })
            .collect();
        parts.push(lines.join("\n"));
    }
    let mut drawings: Vec<&Block> = head.drawings.iter().collect();
    drawings.sort_by(|a, b| frame_key(a).partial_cmp(&frame_key(b)).unwrap_or(std::cmp::Ordering::Equal));
    for block in drawings {
        match &block.kind {
            BlockKind::Figure(figure) => {
                let link = match (figure.resource, &figure.src) {
                    (Some(id), _) => links.get(&id).cloned(),
                    (None, Some(src)) => Some(url_target(src)),
                    (None, None) => None,
                };
                let alt = escape_text(if figure.alt.is_empty() { "picture" } else { &figure.alt });
                parts.push(match link {
                    Some(link) => format!("![{alt}]({link})"),
                    None => alt,
                });
            }
            // A text box: its words.
            _ => {
                let text = plain_text(std::slice::from_ref(block));
                if !text.trim().is_empty() {
                    parts.push(escape_cell(&text));
                }
            }
        }
    }
    let mut notes = Vec::new();
    if !head.merged.is_empty() {
        notes.push(format!("Merged cells: {}.", head.merged.iter().map(Range::a1).collect::<Vec<_>>().join(", ")));
    }
    let rows = hidden(&head.rows.iter().map(|row| (row.index, row.hidden)).collect::<Vec<_>>(), |row| (row + 1).to_string());
    if let Some(rows) = rows {
        notes.push(format!("Hidden rows: {rows}."));
    }
    let cols = hidden(&head.cols.iter().map(|col| (col.index, col.hidden)).collect::<Vec<_>>(), column_letters);
    if let Some(cols) = cols {
        notes.push(format!("Hidden columns: {cols}."));
    }
    if !notes.is_empty() {
        parts.push(notes.join(" "));
    }
    if !parts.is_empty() {
        writeln!(md, "{}\n", parts.join("\n\n"))?;
    }
    Ok(())
}

/// Who wrote a comment, and when: `Ada (2026-11-24T10:00:00Z)`.
fn signed(comment: &Comment) -> String {
    let author = comment.author.trim();
    if author.is_empty() {
        return String::new();
    }
    match comment.date.as_deref().filter(|date| !date.is_empty()) {
        Some(date) => format!("{author} ({date})"),
        None => author.to_string(),
    }
}

/// Where a block sits, to read it top to bottom and left to right.
fn frame_key(block: &Block) -> (f32, f32) {
    block.frame.as_ref().map_or((f32::MAX, f32::MAX), |frame| (frame.y, frame.x))
}

/// `3, 5, 8–10` for the lines that are hidden, each named by `name`;
/// `None` when none is. The lines come in order.
fn hidden(lines: &[(u32, bool)], name: impl Fn(u32) -> String) -> Option<String> {
    let mut said = Vec::new();
    let mut run: Option<(u32, u32)> = None;
    for &(index, is_hidden) in lines {
        if !is_hidden {
            continue;
        }
        run = Some(match run {
            Some((from, to)) if to + 1 == index => (from, index),
            Some((from, to)) => {
                said.push(say_run(from, to, &name));
                (index, index)
            }
            None => (index, index),
        });
    }
    if let Some((from, to)) = run {
        said.push(say_run(from, to, &name));
    }
    (!said.is_empty()).then(|| said.join(", "))
}

fn say_run(from: u32, to: u32, name: &impl Fn(u32) -> String) -> String {
    if from == to {
        name(from)
    } else {
        format!("{}–{}", name(from), name(to))
    }
}

fn write_names(names: &[DefinedName], md: &mut dyn Write) -> anyhow::Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    writeln!(md, "## Defined names\n")?;
    for name in names {
        writeln!(md, "- **{}**: {}", escape_text(&name.name), escape_text(&name.refers_to))?;
    }
    Ok(())
}

/// The Markdown of a workbook already in the IR: no pool, no JSON.
pub fn to_markdown(bundle: &Bundle, links: &HashMap<ResourceId, String>) -> anyhow::Result<String> {
    let Kind::Sheets(doc) = &bundle.ir.kind else { return Ok(String::new()) };
    let mut source = DocSource::new(doc, &bundle.ir.names, &bundle.ir.losses);
    let mut md = Vec::new();
    let pool = Pool::start(PoolConfig { name: bundle.source.name.clone(), threads: 0, memory_limit: 0, total_rows: rows_of_work(&source), begun: None, memory_before: None });
    let frame = Frame { source: &bundle.source, resources: &bundle.ir.resources, styles: &bundle.ir.styles };
    write_workbook(&mut source, &frame, links, &pool, Outputs { markdown: &mut md, json: None })?;
    pool.finish(Ok(()));
    Ok(String::from_utf8(md)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{CellValue, CharProps, ColSpec, Inline, Ir, ParaProps, Paragraph, PrintSetup, RowSpec, SheetDoc, Styles, Visibility};

    fn text(value: &str) -> Cell {
        Cell::shown(CellValue::Text(value.into()))
    }

    fn formula(text_: &str, saved: Option<f64>) -> Cell {
        let mut cell = match saved {
            Some(saved) => Cell::shown(CellValue::Number(saved)),
            None => Cell::shown(CellValue::Empty),
        };
        cell.formula = Some(Formula { text: text_.into(), array: None });
        cell
    }

    fn sheet(id: &str, name: &str, visibility: Visibility, cells: Vec<(u32, u32, Cell)>) -> Sheet {
        Sheet {
            id: id.into(),
            name: name.into(),
            visibility,
            merged: Vec::new(),
            cols: Vec::new(),
            rows: Vec::new(),
            freeze: None,
            drawings: Vec::new(),
            tables: Vec::new(),
            validations: Vec::new(),
            conditional_formats: Vec::new(),
            print: PrintSetup::default(),
            cells,
        }
    }

    fn workbook() -> Bundle {
        let mut total = formula("SUM(B2:B2)", Some(3.0));
        total.comment = Some(Comment {
            id: "c1".into(),
            author: "Ada".into(),
            date: Some("2026-11-24T10:00:00Z".into()),
            replies: Vec::new(),
            blocks: vec![Block::new(
                "b1".into(),
                BlockKind::Paragraph(Paragraph {
                    runs: vec![Inline::Text { text: "check *the* sum".into(), props: CharProps::default() }],
                    props: ParaProps::default(),
                    base: CharProps::default(),
                }),
            )],
        });
        let mut link = text("go");
        link.hyperlink = Some(LinkTarget::Anchor("Data".into()));
        let mut summary = sheet(
            "s1",
            "Summary",
            Visibility::Visible,
            vec![
                (0, 0, text("Item")),
                (0, 1, text("Qty")),
                (0, 2, text("Price")),
                (1, 0, text("Apple")),
                (1, 1, Cell::shown(CellValue::Number(3.0))),
                (1, 2, Cell::shown(CellValue::Number(1.5))),
                (2, 0, text("Total")),
                (2, 1, total),
                (2, 2, formula("=B2*C2", Some(4.5))),
                (3, 0, link),
                // Row 5 holds nothing: one empty row. Rows 7 to 9 hold nothing: a gap.
                (5, 0, text("after one gap")),
                (9, 0, formula("VLOOKUP(\"x\",A1:B3,2,FALSE)", None)),
                (9, 1, text("a|b")),
            ],
        );
        summary.merged = vec![Range::new((0, 0), (0, 2))];
        summary.rows = vec![RowSpec { index: 7, height: None, hidden: true }, RowSpec { index: 8, height: Some(12.0), hidden: false }];
        let mut data = sheet("s2", "Data", Visibility::Hidden, vec![(0, 0, text("far"))]);
        data.cols = vec![ColSpec { index: 1, width: Some(40.0), hidden: true }];
        Bundle {
            source: Source { name: "sales.xlsx".into(), format: "xlsx".into(), engine: "gridcraft".into(), mode: "ir".into() },
            ir: Ir {
                kind: Kind::Sheets(SheetDoc { sheets: vec![summary, data, sheet("s3", "Empty", Visibility::Visible, Vec::new())] }),
                resources: Vec::new(),
                styles: Styles::default(),
                names: vec![DefinedName { name: "Total".into(), refers_to: "Summary!$B$3".into(), scope: None }],
                losses: vec![Loss { feature: "chart".into(), count: 1, detail: None }],
            },
        }
    }

    const EXPECTED: &str = "<!-- xxun did not carry: chart (1) -->\n\
# sales.xlsx\n\n\
## Summary\n\n\
|  | A | B | C |\n\
|---|---|---|---|\n\
| 1 | Item | Qty | Price |\n\
| 2 | Apple | 3 | 1.5 |\n\
| 3 | Total | 3 $=SUM(B2:B2)$ | 4.5 $=B2*C2$ |\n\
| 4 | [go](#data-hidden) |  |  |\n\
| 5 |  |  |  |\n\
| 6 | after one gap |  |  |\n\
| … |  |  |  |\n\
| 10 | \\[=VLOOKUP(\"x\",A1:B3,2,FALSE)\\] | a\\|b |  |\n\
\n\
- **B3** — Ada (2026-11-24T10:00:00Z): check \\*the\\* sum\n\
\n\
Merged cells: A1:C1. Hidden rows: 8.\n\
\n\
## Data (hidden)\n\n\
|  | A |\n\
|---|---|\n\
| 1 | far |\n\
\n\
Hidden columns: B.\n\
\n\
## Empty\n\n\
_(empty)_\n\n\
## Defined names\n\n\
- **Total**: Summary!$B$3\n";

    #[test]
    fn the_markdown_is_the_grid_with_its_addresses() {
        let md = to_markdown(&workbook(), &HashMap::new()).unwrap();
        assert_eq!(md, EXPECTED);
    }

    #[test]
    fn the_json_written_as_it_comes_is_the_bundle() {
        let bundle = workbook();
        let Kind::Sheets(doc) = &bundle.ir.kind else { unreachable!() };
        let mut source = DocSource::new(doc, &bundle.ir.names, &bundle.ir.losses);
        let mut md = Vec::new();
        let mut json = Vec::new();
        let pool = Pool::start(PoolConfig { name: "sales.xlsx".into(), threads: 0, memory_limit: 0, total_rows: rows_of_work(&source), begun: None, memory_before: None });
        let frame = Frame { source: &bundle.source, resources: &bundle.ir.resources, styles: &bundle.ir.styles };
        let stats = write_workbook(&mut source, &frame, &HashMap::new(), &pool, Outputs { markdown: &mut md, json: Some(&mut json) }).unwrap();
        pool.finish(Ok(()));
        assert_eq!(String::from_utf8(md).unwrap(), EXPECTED);
        // What is written piece by piece reads back as what was given.
        let back: Bundle = serde_json::from_slice(&json).unwrap();
        assert_eq!(back, bundle);
        let text = String::from_utf8(json).unwrap();
        // A cell to a line, compact, under the sheet's other fields.
        let cell = text.lines().find(|line| line.contains(r#"[0,0,{"value":"#)).unwrap();
        assert_eq!(cell.trim().trim_end_matches(','), r#"[0,0,{"value":{"Text":"Item"},"shown":"Item","style":0}]"#);
        // The IR's own fields follow the sheets, each on a line of its own.
        assert!(text.contains("\n    \"resources\": [],\n    \"styles\": ") && text.contains("\n    \"losses\": "), "{text}");
        assert_eq!(stats, WorkbookStats { sheets: 3, rows: 11, cells: 14, formulas: 3, comments: 1 });
    }

    #[test]
    fn through_a_pool_of_threads_the_rows_keep_their_order() {
        // 5,000 rows of four cells: five batches by the 16,384 cells of one.
        let mut sheet = sheet("s1", "Many", Visibility::Visible, Vec::new());
        for row in 0..5_000u32 {
            for col in 0..4u32 {
                sheet.cells.push((row, col, Cell::shown(CellValue::Number(f64::from(row * 10 + col)))));
            }
        }
        let bundle = Bundle {
            source: Source { name: "many.xlsx".into(), format: "xlsx".into(), engine: "gridcraft".into(), mode: "ir".into() },
            ir: Ir {
                kind: Kind::Sheets(SheetDoc { sheets: vec![sheet] }),
                resources: Vec::new(),
                styles: Styles::default(),
                names: Vec::new(),
                losses: Vec::new(),
            },
        };
        let Kind::Sheets(doc) = &bundle.ir.kind else { unreachable!() };
        let mut source = DocSource::new(doc, &bundle.ir.names, &bundle.ir.losses);
        let pool = Pool::start(PoolConfig { name: "many.xlsx".into(), threads: 4, memory_limit: 0, total_rows: rows_of_work(&source), begun: None, memory_before: None });
        let mut md = Vec::new();
        let mut json = Vec::new();
        let frame = Frame { source: &bundle.source, resources: &bundle.ir.resources, styles: &bundle.ir.styles };
        let stats = write_workbook(&mut source, &frame, &HashMap::new(), &pool, Outputs { markdown: &mut md, json: Some(&mut json) }).unwrap();
        let report = pool.finish(Ok(()));
        assert_eq!(report.outcome, crate::tasks::Outcome::Done);
        assert_eq!(stats, WorkbookStats { sheets: 1, rows: 5_000, cells: 20_000, formulas: 0, comments: 0 });
        // Every row of the used range was counted, and more than one batch
        // was in flight at a time.
        assert_eq!(report.rows, 5_000);
        assert!(report.in_flight_most >= 2, "{} in flight at most", report.in_flight_most);
        let md = String::from_utf8(md).unwrap();
        let rows: Vec<&str> = md.lines().filter(|line| line.starts_with("| ") && !line.starts_with("|  |")).collect();
        assert_eq!(rows.len(), 5_000);
        assert_eq!(rows[0], "| 1 | 0 | 1 | 2 | 3 |");
        assert_eq!(rows[4_999], "| 5000 | 49990 | 49991 | 49992 | 49993 |");
        // What is written piece by piece reads back as what was given.
        let back: Bundle = serde_json::from_slice(&json).unwrap();
        assert_eq!(back, bundle);
    }

    #[test]
    fn a_batch_cut_by_its_cells_does_not_end_the_sheet() {
        let bundle = workbook();
        let Kind::Sheets(doc) = &bundle.ir.kind else { unreachable!() };
        let mut source = DocSource::new(doc, &bundle.ir.names, &bundle.ir.losses);
        // Rows enough for the whole first sheet, cells enough for four.
        let mut seen = Vec::new();
        let mut from = 0;
        while let Some(batch) = source.next_batch(0, from, 4_096, 4) {
            for (row, col, _) in &batch.cells {
                seen.push((*row, *col));
            }
            assert!(batch.through >= from);
            from = batch.through + 1;
        }
        assert_eq!(from, 10, "the sheet's used range ends with row 10 (0-based 9)");
        assert_eq!(seen.len(), 13, "every cell of the first sheet once");
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_cell_says_what_it_shows_and_what_it_computes() {
        let anchors = HashMap::new();
        let array = Formula { text: "C1:C3*2".into(), array: Some(Range::new((0, 2), (2, 2))) };
        assert_eq!(formula_text(&array), "{=C1:C3*2}");
        let at = |row: u32, col: u32| Range::new((row, col), (row, col)).a1();
        assert_eq!((at(0, 0), at(3, 27), at(9, 701)), ("A1".to_string(), "AB4".to_string(), "ZZ10".to_string()));
        let mut cell = Cell::shown(CellValue::Text("two\nlines".into()));
        cell.hyperlink = Some(LinkTarget::External("https://x.test/a b".into()));
        assert_eq!(cell_text(&cell, &anchors), "[two<br>lines](https://x.test/a%20b)");
        assert_eq!(cell_text(&Cell::shown(CellValue::Bool(true)), &anchors), "TRUE");
        let mut lost = Cell::shown(CellValue::Empty);
        lost.hyperlink = Some(LinkTarget::Anchor("Nowhere!A1".into()));
        assert_eq!(cell_text(&lost, &anchors), "", "a link on nothing shows nothing");
    }

    #[test]
    fn hidden_lines_are_said_in_runs() {
        let lines = |pairs: &[(u32, bool)]| hidden(pairs, |n| (n + 1).to_string());
        assert_eq!(lines(&[(0, false), (2, true), (3, true), (4, true), (6, true), (9, true), (10, false)]).as_deref(), Some("3–5, 7, 10"));
        assert_eq!(lines(&[(1, true)]).as_deref(), Some("2"));
        assert_eq!(lines(&[(1, false)]), None);
    }
}
