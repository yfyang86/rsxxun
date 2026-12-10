//! Typst source generator for the anydoc document model.
//!
//! Emits a self-contained Typst document; the caller compiles it with the
//! in-process typst engine (see `pipeline::to_pdf`) and exports PDF. Image
//! payloads are handed to the compiler through the virtual file system, so
//! nothing is re-encoded.

use std::collections::{HashMap, HashSet};

use anydoc::model::{
    AssetId, Block, CellSlot, Document, ImageSource, Inline, LinkTarget, List, MarkerKind,
    Style, Table,
};

/// Virtual path each used asset is served under: `/img-NNN.ext`.
pub fn asset_vpath(name: &str) -> String {
    format!("/{name}")
}

/// Compile-ready Typst source plus the assets the virtual FS must serve.
pub struct TypstDoc {
    pub source: String,
    /// Virtual path (e.g. `/img-001.png`) -> asset id in the model.
    pub assets: HashMap<String, AssetId>,
}

pub fn render(doc: &Document, names: &HashMap<AssetId, String>, verbatim_math: bool) -> TypstDoc {
    let mut labels = HashSet::new();
    collect_labels(&doc.blocks, &mut labels);
    let mut r = Renderer {
        names,
        assets: HashMap::new(),
        notes: note_bodies(doc, verbatim_math, &labels),
        cjk: has_cjk(doc),
        verbatim_math,
        labels,
    };
    let body = r.blocks(&doc.blocks);
    let mut source = String::with_capacity(body.len() + 256);
    source.push_str(PREAMBLE);
    if r.cjk {
        source.push_str("#set text(lang: \"zh\")\n");
    }
    source.push('\n');
    source.push_str(&body);
    source.push('\n');
    TypstDoc { source, assets: r.assets }
}

const PREAMBLE: &str = r#"#set page(paper: "a4", margin: (x: 2.2cm, y: 2.2cm), numbering: "1")
#set text(size: 11pt)
#set par(leading: 0.65em, spacing: 1.15em)
#show raw.where(block: true): set block(fill: luma(248), inset: 8pt, radius: 4pt, width: 100%)
"#;

fn has_cjk(doc: &Document) -> bool {
    fn blocks_text(blocks: &[Block]) -> String {
        let mut s = String::new();
        for b in blocks {
            match b {
                Block::Heading { content, .. } | Block::Paragraph(content) => {
                    s.push_str(&inlines_plain(content));
                }
                Block::List(l) => {
                    for item in &l.items {
                        s.push_str(&blocks_text(&item.blocks));
                    }
                }
                Block::Table(t) => {
                    for row in &t.grid {
                        for slot in row {
                            if let CellSlot::Origin(c) = slot {
                                s.push_str(&blocks_text(&c.blocks));
                            }
                        }
                    }
                }
                Block::BlockQuote(bs) => s.push_str(&blocks_text(bs)),
                Block::CodeBlock { text, .. } | Block::Math(text) => s.push_str(text),
                Block::Rule => {}
            }
        }
        s
    }
    fn inlines_plain(inlines: &[Inline]) -> String {
        let mut s = String::new();
        for i in inlines {
            match i {
                Inline::Text { text, .. } => s.push_str(text),
                Inline::Link { content, .. } => s.push_str(&inlines_plain(content)),
                Inline::Image { alt, .. } => s.push_str(alt),
                Inline::Math(t) => s.push_str(t),
                _ => {}
            }
        }
        s
    }
    blocks_text(&doc.blocks).chars().any(|c| {
        ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{3400}'..='\u{4DBF}').contains(&c)
            || ('\u{F900}'..='\u{FAFF}').contains(&c)
    })
}

/// Pre-render note bodies so `NoteRef` can inline them as `#footnote[..]`.
fn note_bodies(
    doc: &Document,
    verbatim_math: bool,
    labels: &HashSet<String>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let names: HashMap<AssetId, String> = HashMap::new();
    let mut r = Renderer {
        names: &names,
        assets: HashMap::new(),
        notes: HashMap::new(),
        cjk: false,
        verbatim_math,
        labels: labels.clone(),
    };
    for note in &doc.notes {
        let body = r.blocks(&note.blocks);
        if !body.trim().is_empty() {
            map.insert(note.id.clone(), body);
        }
    }
    map
}

struct Renderer<'a> {
    names: &'a HashMap<AssetId, String>,
    /// virtual path -> asset id, collected while rendering images
    assets: HashMap<String, AssetId>,
    notes: HashMap<String, String>,
    cjk: bool,
    verbatim_math: bool,
    /// Anchor ids that will actually exist as typst labels; links to
    /// anything else degrade to plain text (typst errors on dangling labels).
    labels: HashSet<String>,
}

/// Collect the labels non-empty headings will emit, wherever they nest.
fn collect_labels(blocks: &[Block], out: &mut HashSet<String>) {
    for b in blocks {
        match b {
            Block::Heading { anchor: Some(a), content, .. } => {
                if !inline_plain(content).trim().is_empty() {
                    out.insert(label_id(a));
                }
            }
            Block::List(l) => {
                for item in &l.items {
                    collect_labels(&item.blocks, out);
                }
            }
            Block::Table(t) => {
                for row in &t.grid {
                    for slot in row {
                        if let CellSlot::Origin(c) = slot {
                            collect_labels(&c.blocks, out);
                        }
                    }
                }
            }
            Block::BlockQuote(bs) => collect_labels(bs, out),
            _ => {}
        }
    }
}

fn inline_plain(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text { text, .. } => s.push_str(text),
            Inline::Image { alt, .. } => s.push_str(alt),
            Inline::Link { content, .. } => s.push_str(&inline_plain(content)),
            _ => {}
        }
    }
    s
}

impl<'a> Renderer<'a> {
    fn blocks(&mut self, blocks: &[Block]) -> String {
        blocks.iter().filter_map(|b| self.block(b)).collect::<Vec<_>>().join("\n\n")
    }

    fn block(&mut self, block: &Block) -> Option<String> {
        match block {
            Block::Heading { level, anchor, content } => {
                let text = self.inlines(content);
                if text.trim().is_empty() {
                    return None;
                }
                let eq = "=".repeat((*level).clamp(1, 12) as usize);
                let label = anchor.as_ref().map(|a| format!(" <{}>", label_id(a))).unwrap_or_default();
                Some(format!("{eq} {text}{label}"))
            }
            Block::Paragraph(inlines) => {
                let text = self.paragraph(inlines);
                if text.trim().is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            Block::List(list) => self.list(list, 0),
            Block::Table(t) => self.table(t),
            Block::BlockQuote(bs) => {
                let inner = self.blocks(bs);
                if inner.trim().is_empty() {
                    return None;
                }
                Some(format!("#quote[\n{inner}\n]"))
            }
            Block::CodeBlock { lang, text } => {
                let fence = "`".repeat(run_len(text, '`').max(2) + 1);
                let lang = lang.as_deref().unwrap_or("");
                Some(format!("{fence}{lang}\n{text}\n{fence}"))
            }
            Block::Rule => Some("#line(length: 100%)".into()),
            Block::Math(tex) => match (self.verbatim_math, latex_to_typst(tex)) {
                (false, Some(t)) => Some(format!("$ {t} $")),
                _ => {
                    // Conversion failed or disabled: keep the source verbatim.
                    let esc = escape_text(tex);
                    Some(format!(
                        "#block(fill: luma(246), inset: 8pt, radius: 4pt, width: 100%)\n#text(size: 9pt, fill: luma(90))[{esc}]"
                    ))
                }
            },
        }
    }

    fn paragraph(&mut self, inlines: &[Inline]) -> String {
        let mut out = String::new();
        let mut inlines = inlines;
        if let Some(Inline::Checkbox(checked)) = inlines.first() {
            out.push_str(if *checked { "#checkbox(check: true) " } else { "#checkbox(check: false) " });
            inlines = &inlines[1..];
        }
        out.push_str(&self.inlines(inlines));
        let guarded = out.lines().map(guard_line).collect::<Vec<_>>().join("\n");
        // A hard linebreak at the very end of a paragraph is meaningless and
        // poisonous when the next block starts with `#func(`: the trailing
        // backslash would land in code mode.
        let trimmed = guarded.trim_end();
        trimmed.strip_suffix('\\').unwrap_or(trimmed).trim_end().to_string()
    }

    fn list(&mut self, list: &List, depth: usize) -> Option<String> {
        if list.items.is_empty() {
            return None;
        }
        let indent = "  ".repeat(depth);
        let mut out = String::new();
        for item in &list.items {
            let marker = match (&item.marker_label, list.marker) {
                (Some(label), _) => format!("- {} ", escape_text(label)),
                (None, MarkerKind::Bullet) => "- ".to_string(),
                (None, _) => "+ ".to_string(), // typst renumbers; source start is advisory
            };
            // Item body without nested lists (rendered after, indented one level deeper).
            let body_blocks: Vec<&Block> =
                item.blocks.iter().filter(|b| !matches!(b, Block::List(_))).collect();
            let rendered: Vec<String> =
                body_blocks.iter().filter_map(|b| self.block(b)).collect();
            let body = rendered.join("\n");
            let pad = " ".repeat(marker.chars().count());
            let body_indented = body
                .lines()
                .enumerate()
                .map(|(li, l)| if li == 0 || l.trim().is_empty() { l.to_string() } else { format!("{pad}{l}") })
                .collect::<Vec<_>>()
                .join("\n");
            out.push_str(&indent);
            out.push_str(&marker);
            out.push_str(&body_indented);
            for b in &item.blocks {
                if let Block::List(sub) = b {
                    if let Some(s) = self.list(sub, depth + 1) {
                        out.push('\n');
                        out.push_str(&s);
                    }
                }
            }
            out.push('\n');
        }
        Some(out.trim_end_matches('\n').to_string())
    }

    fn table(&mut self, t: &Table) -> Option<String> {
        if t.grid.is_empty() {
            return None;
        }
        // Column count = widest row by *consumed* columns: ragged Word grids
        // understate their width when only slot counts are summed.
        let cols: usize = t
            .grid
            .iter()
            .map(|row| {
                row.iter()
                    .filter_map(|s| match s {
                        CellSlot::Origin(c) => Some(c.col_span.max(1) as usize),
                        CellSlot::Covered { .. } => None,
                    })
                    .sum()
            })
            .max()
            .unwrap_or(0);
        if cols == 0 {
            return None;
        }
        let mut rows = Vec::new();
        // Typst auto-places cells at the first FREE SLOT in row-major order
        // and errors when a colspan does not fit the columns remaining at
        // that slot — it does not skip to the next row. So this emitter
        // mirrors typst's flow exactly and pads any gap before a cell with
        // empty `[]` fillers, keeping every emitted span legal.
        let mut occupied: Vec<bool> = Vec::new(); // row-major, grows on demand
        let mark = |x: usize, y: usize, c: usize, r: usize, occupied: &mut Vec<bool>| {
            let need = (y + r) * cols;
            if occupied.len() < need {
                occupied.resize(need, false);
            }
            for yy in y..y + r {
                for xx in x..x + c {
                    occupied[yy * cols + xx] = true;
                }
            }
        };
        let rect_free = |x: usize, y: usize, c: usize, r: usize, occupied: &Vec<bool>| {
            (y..y + r).all(|yy| (x..x + c).all(|xx| occupied.get(yy * cols + xx).is_none_or(|b| !*b)))
        };
        let mut flow = 0usize; // typst's auto_index equivalent
        let next_slot = |from: usize, occupied: &Vec<bool>| -> usize {
            let mut idx = from;
            loop {
                if occupied.get(idx).is_none_or(|b| !*b) {
                    return idx;
                }
                idx += 1;
            }
        };
        for (ri, row) in t.grid.iter().enumerate() {
            let is_header = ri < t.header_rows;
            let mut row_cells = Vec::new();
            for slot in row {
                let CellSlot::Origin(cell) = slot else { continue };
                let c = (cell.col_span.max(1) as usize).min(cols);
                let r = cell.row_span.max(1) as usize;
                // Where this cell must land: first slot whose whole
                // rectangle is free and whose colspan fits the row width.
                let mut idx = flow;
                loop {
                    let slot = next_slot(idx, &occupied);
                    let (x, y) = (slot % cols, slot / cols);
                    if x + c <= cols && rect_free(x, y, c, r, &occupied) {
                        idx = slot;
                        break;
                    }
                    idx = slot + 1; // skip the slot typst would have chosen
                };
                // Pad every skipped slot with an empty filler cell so that
                // typst's flow reaches `idx` exactly.
                let mut cursor = flow;
                while cursor < idx {
                    let filler_at = next_slot(cursor, &occupied);
                    if filler_at >= idx {
                        break;
                    }
                    let (fx, fy) = (filler_at % cols, filler_at / cols);
                    mark(fx, fy, 1, 1, &mut occupied);
                    row_cells.push("[]".to_string());
                    cursor = filler_at + 1;
                }
                mark(idx % cols, idx / cols, c, r, &mut occupied);
                flow = idx + if c == cols { c * r } else { c };
                // Join the cell's blocks with explicit typst linebreaks.
                // (A blanket "\n" -> "\ \n" rewrite would corrupt nested
                // #table(...) code, whose newlines are not markup.)
                let parts: Vec<String> =
                    cell.blocks.iter().filter_map(|b| self.block(b)).collect();
                let body = parts.join("\\ \n");
                // Inside #table(...) arguments we are in code mode: cell
                // constructors are written WITHOUT the leading '#'.
                let cell_src = if c > 1 || r > 1 {
                    format!("table.cell(colspan: {c}, rowspan: {r})[{body}]")
                } else {
                    format!("[{body}]")
                };
                row_cells.push(cell_src);
            }
            if row_cells.is_empty() {
                continue;
            }
            if is_header {
                rows.push(format!("  table.header({}),", row_cells.join(", ")));
            } else {
                rows.push(format!("  {},", row_cells.join(", ")));
            }
        }
        let col_spec = vec!["auto"; cols].join(", ");
        Some(format!(
            "#table(\n  columns: ({col_spec}),\n  stroke: 0.5pt + luma(160),\n  inset: 6pt,\n{}\n)",
            rows.join("\n")
        ))
    }

    fn inlines(&mut self, inlines: &[Inline]) -> String {
        /// Inline `#func(...)` emissions glued to following text parse as
        /// field access or arithmetic (`#box(..).The`, `#image(..)--x`);
        /// an invisible guard after each call makes the boundary explicit.
        fn guarded(s: String) -> String {
            const ZWSP: char = '\u{200B}';
            let mut s = s;
            s.push(ZWSP);
            s
        }
        let mut out = String::new();
        for i in inlines {
            match i {
                Inline::Text { text, style } => out.push_str(&styled(text, *style)),
                Inline::Link { content, target } => {
                    let label = self.inlines(content);
                    if label.trim().is_empty() {
                        continue;
                    }
                    match target {
                        LinkTarget::External(url) | LinkTarget::Relative(url) => {
                            out.push_str(&guarded(format!("#link(\"{}\")[{label}]", escape_string(url))))
                        }
                        LinkTarget::Anchor(a) => {
                            let id = label_id(a);
                            if self.labels.contains(&id) {
                                out.push_str(&guarded(format!("#link(<{id}>)[{label}]")));
                            } else {
                                // Dangling anchor (e.g. a Word TOC bookmark
                                // whose heading lost it): plain text, not an
                                // error.
                                out.push_str(&label);
                            }
                        }
                    }
                }
                Inline::Image { alt, source } => match source {
                    ImageSource::Asset(id) => {
                        let Some(name) = self.names.get(id).cloned() else {
                            out.push_str(&styled(alt, Style::PLAIN));
                            continue;
                        };
                        let vpath = asset_vpath(&name);
                        self.assets.insert(vpath.clone(), *id);
                        out.push_str(&guarded(self.image_element(&vpath, alt)));
                    }
                    ImageSource::External(url) => {
                        // No network in the compiler world: show a link.
                        out.push_str(&guarded(format!(
                            "#box(stroke: 0.5pt + luma(180), inset: 4pt)[#link(\"{}\")[image: {}]]",
                            escape_string(url),
                            styled(alt, Style::PLAIN)
                        )));
                    }
                    ImageSource::Unavailable => {
                        if !alt.is_empty() {
                            out.push_str(&styled(alt, Style::PLAIN));
                        }
                    }
                },
                Inline::Anchor(_) => {}
                Inline::NoteRef(id) => {
                    if let Some(body) = self.notes.get(id) {
                        out.push_str(&guarded(format!("#footnote[{body}]")));
                    }
                }
                Inline::LineBreak => out.push_str("\\\n"),
                Inline::Math(tex) => match (self.verbatim_math, latex_to_typst(tex)) {
                    (false, Some(t)) => out.push_str(&format!("${t}$")),
                    _ => out.push_str(&guarded(format!(
                        "#box(fill: luma(246), inset: 3pt, outset: 1pt, radius: 3pt)[#text(size: 8.5pt)[{}]]",
                        escape_text(tex)
                    ))),
                },
                Inline::Checkbox(checked) => {
                    out.push_str(if *checked {
                        "#checkbox(check: true) "
                    } else {
                        "#checkbox(check: false) "
                    });
                }
            }
        }
        out
    }

    /// `#image(..)` at natural size; to_pdf widens oversized images to fit
    /// the text column by rewriting this exact emission.
    fn image_element(&self, vpath: &str, _alt: &str) -> String {
        format!("#image(\"{vpath}\")")
    }
}

/// Wrap text in typst emphasis markers, escaping first.
///
/// Typst refuses `*`/`_` markers glued to a neighbouring alphanumeric on
/// either side (`x*5*43` is an unclosed delimiter), so invisible zero-width
/// spaces guard the markers. They render as nothing and only add a break
/// opportunity where Word itself had none mid-word.
fn styled(text: &str, style: Style) -> String {
    const ZWSP: char = '\u{200B}';
    if style.code {
        let n = run_len(text, '`').max(1) + 1;
        let pad = text.starts_with('`') || text.ends_with('`') || text.starts_with(' ') || text.ends_with(' ');
        let core = if pad && !text.is_empty() { format!(" {text} ") } else { text.to_string() };
        return format!("{}{}{}", "`".repeat(n), core, "`".repeat(n));
    }
    if style == Style::PLAIN || text.trim().is_empty() {
        return escape_text(text);
    }
    // Split edge whitespace BEFORE escaping: a "/" hiding behind a space
    // (" / ") becomes core-edge once the spaces move outside the markers,
    // and must be escaped there or it glues into `/*` with the marker.
    let lead: String = text.chars().take_while(|c| c.is_whitespace()).collect();
    let trail: String = text.chars().rev().take_while(|c| c.is_whitespace()).collect();
    let core_len = text.chars().count() - lead.chars().count() - trail.chars().count();
    let core_raw: String = text.chars().skip(lead.chars().count()).take(core_len).collect();
    let core = escape_text(&core_raw);
    let trail_rev: String = trail.chars().rev().collect();
    let mut open = String::new();
    let mut close = String::new();
    if style.bold {
        open.push('*');
        close.insert(0, '*');
    }
    if style.italic {
        open.push('_');
        close.insert(0, '_');
    }
    if style.strike {
        return format!("{lead}#strike[{ZWSP}{core}{ZWSP}]{trail_rev}");
    }
    format!("{lead}{ZWSP}{open}{core}{close}{ZWSP}{trail_rev}")
}

/// Strip invisible separators Word documents sprinkle through text
/// (zero-width space/no-break space/word joiner): they poison delimiter
/// adjacency on both sides (ours and typst's) and render as nothing anyway.
fn strip_zero_width(s: &str) -> String {
    if !s.chars().any(|c| matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2060}')) {
        return s.to_string();
    }
    s.chars().filter(|c| !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2060}')).collect()
}

/// Escape text so it cannot introduce Typst markup.
fn escape_text(s: &str) -> String {
    let s = &strip_zero_width(s);
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\\' | '#' | '$' | '%' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '@' | '~'
            | '"' | '\'' => {
                out.push('\\');
                out.push(c);
            }
            '/' => {
                // Escape any slash that forms a comment opener (`//`, `/*`)
                // or closes one (`*/`): an unterminated block comment is a
                // fatal parse error. Edges too — the caller may wrap the
                // run in `*…*`/`_…_` markers, so a leading/trailing slash
                // can become adjacent to a `*`.
                let prev = if i == 0 { None } else { chars.get(i - 1) };
                let next = if i + 1 >= chars.len() { None } else { chars.get(i + 1) };
                if i == 0
                    || i + 1 >= chars.len()
                    || next == Some(&'/')
                    || prev == Some(&'/')
                    || next == Some(&'*')
                    || prev == Some(&'*')
                {
                    out.push('\\');
                }
                out.push('/');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Escape for a Typst string literal.
fn escape_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Neutralize line-initial markers (headings, lists, comments, terms).
fn guard_line(line: &str) -> String {
    let trimmed = line.trim_start();
    let lead = &line[..line.len() - trimmed.len()];
    let needs_guard = {
        let mut chars = trimmed.chars();
        match chars.next() {
            Some('-') | Some('+') | Some('=') | Some('>') => true,
            // A leading `/` opens a term-list item (`/ term: desc`) in
            // addition to `//`/`/*` comments; ASCII art often starts with one.
            Some('/') => true,
            Some(c) if c.is_ascii_digit() => {
                let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
                matches!(trimmed[digits.len()..].chars().next(), Some('.'))
            }
            _ => false,
        }
    };
    if needs_guard {
        format!("{lead}\\{trimmed}")
    } else {
        line.to_string()
    }
}

/// Longest run of `c` in `s`, plus one.
fn run_len(s: &str, c: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for x in s.chars() {
        if x == c {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}

/// Typst label-safe id for anchors.
fn label_id(a: &str) -> String {
    let cleaned: String = a
        .chars()
        .map(|c| if c.is_whitespace() || matches!(c, '>' | '<' | '[' | ']' | '"' | '\'' | '#' | '\\') { '-' } else { c })
        .collect();
    if cleaned.is_empty() { "anchor".into() } else { cleaned }
}

/// Pragmatic LaTeX math → Typst math translation for the common subset:
/// greek letters, `\frac`, `\sqrt`, scripts, operator symbols, spacing
/// macros, `\left`/`\right`, `\mathrm`, `\text`. Returns `None` when the
/// input is too malformed to translate (caller keeps it verbatim).
pub fn latex_to_typst(tex: &str) -> Option<String> {
    let tex = tex.trim();
    if tex.is_empty() {
        return None;
    }
    // Inline `$...$` math must stay on one line; LaTeX sources from OMML
    // often carry newlines. Collapse all whitespace runs to single spaces.
    let tex: String = tex.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = tex.chars().collect();
    let mut i = 0usize;
    let mut out = String::with_capacity(tex.len() + 16);
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            i += 1;
            if i >= chars.len() {
                return None;
            }
            // Collect the macro name: letters, or a single non-letter.
            let mut name = String::new();
            if chars[i].is_ascii_alphabetic() {
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    name.push(chars[i]);
                    i += 1;
                }
            } else {
                name.push(chars[i]);
                i += 1;
            }
            match name.as_str() {
                // Fractions and roots take braced arguments.
                "frac" | "dfrac" | "tfrac" => {
                    let a = read_group(&chars, &mut i)?;
                    let b = read_group(&chars, &mut i)?;
                    out.push_str(&format!("({a})/({b})"));
                }
                "sqrt" => {
                    if chars.get(i) == Some(&'[') {
                        // optional root index: \sqrt[n]{x}
                        let mut j = i + 1;
                        while j < chars.len() && chars[j] != ']' {
                            j += 1;
                        }
                        if j >= chars.len() {
                            return None;
                        }
                        let n: String = chars[i + 1..j].iter().collect();
                        i = j + 1;
                        let x = read_group(&chars, &mut i)?;
                        out.push_str(&format!("root({n}, {x})"));
                    } else {
                        let x = read_group(&chars, &mut i)?;
                        out.push_str(&format!("sqrt({x})"));
                    }
                }
                "text" | "mathrm" | "operatorname" => {
                    // Upright text: read the group raw, no math translation
                    // (letter splitting would mangle words like "kg").
                    let a = read_group_raw(&chars, &mut i)?;
                    push_separated(&mut out, &format!("upright(\"{}\")", a.replace('"', "\\\"").replace('\\', "\\\\")));
                }
                // Spacing macros vanish or become a space.
                "," | ";" | ":" | "!" | " " | "quad" | "qquad" => out.push(' '),
                "left" | "right" | "big" | "Big" | "bigg" | "displaystyle" | "limits" => {}
                // Greek and common symbols keep their names as typst math
                // identifiers/symbols; the table renames the exceptions.
                _ => {
                    // Known symbol or identifier: emit as typst math. Anything
                    // else as a bare identifier would be a fatal typst error,
                    // so it renders upright instead (visible, never fatal).
                    match symbol(&name) {
                        Some(sym) => push_separated(&mut out, sym),
                        None if is_known_math_name(&name) => push_separated(&mut out, &name),
                        None => push_separated(
                            &mut out,
                            &format!("upright(\"{}\")", name.replace('"', "\\\"")),
                        ),
                    }
                }
            }
        } else if c == '{' {
            // Remaining braces are LaTeX grouping: typst needs parens for
            // grouped operands.
            let group = read_group(&chars, &mut i)?;
            if group.chars().count() == 1 {
                out.push_str(&group);
            } else {
                out.push_str(&format!("({group})"));
            }
        } else if c == '^' || c == '_' {
            i += 1;
            out.push(c);
            // The argument (group or single token) goes in parens when it
            // spans multiple characters.
            if chars.get(i) == Some(&'{') {
                let g = read_group(&chars, &mut i)?;
                if g.chars().count() == 1 {
                    out.push_str(&g);
                } else {
                    out.push_str(&format!("({g})"));
                }
            } else if let Some(&n) = chars.get(i) {
                out.push(n);
                i += 1;
            }
        } else if c.is_ascii_alphabetic() {
            // Typst math parses a letter run as ONE identifier, which must
            // be defined; plain variables are single letters. Split runs
            // (`dx` → `d x`, `mc` → `m c`), and break letter-digit glue too
            // (`k6` would parse as unknown variable `k6`).
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let digits_follow = chars.get(i).is_some_and(|c| c.is_ascii_digit());
            let run: String = chars[start..i].iter().collect();
            if run.chars().count() == 1 && !digits_follow {
                push_separated(&mut out, &run);
            } else {
                let mut spaced =
                    run.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
                if digits_follow {
                    spaced.push(' ');
                }
                push_separated(&mut out, &spaced);
            }
        } else if c.is_ascii_digit() {
            // A digit run glued to a following letter is also one identifier
            // (`6k`); break it the same way.
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let run: String = chars[start..i].iter().collect();
            let letters_follow = chars.get(i).is_some_and(|c| c.is_ascii_alphabetic());
            let tail = if letters_follow { " " } else { "" };
            push_separated(&mut out, &format!("{run}{tail}"));
        } else {
            out.push(c);
            i += 1;
        }
    }
    Some(out)
}

/// Read a `{...}` group verbatim, without translating the contents.
fn read_group_raw(chars: &[char], i: &mut usize) -> Option<String> {
    if chars.get(*i) != Some(&'{') {
        return None;
    }
    let mut depth = 0usize;
    let start = *i + 1;
    let mut j = start;
    while j < chars.len() {
        match chars[j] {
            '{' => depth += 1,
            '}' => {
                if depth == 0 {
                    let inner: String = chars[start..j].iter().collect();
                    *i = j + 1;
                    return Some(inner);
                }
                depth -= 1;
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// Read a `{...}` group starting at `i` (which must point at `{`),
/// translating its contents. Advances `i` past the closing brace.
fn read_group(chars: &[char], i: &mut usize) -> Option<String> {
    if chars.get(*i) != Some(&'{') {
        return None;
    }
    let mut depth = 0usize;
    let start = *i + 1;
    let mut j = start;
    while j < chars.len() {
        match chars[j] {
            '{' => depth += 1,
            '}' => {
                if depth == 0 {
                    let inner: String = chars[start..j].iter().collect();
                    *i = j + 1;
                    return latex_to_typst(&inner);
                }
                depth -= 1;
            }
            _ => {}
        }
        j += 1;
    }
    None // unbalanced
}

/// LaTeX macro → typst math symbol/name; `None` when the name already
/// matches typst's identifier (greek, `sum`, `integral`, ...).
/// Push `s` into the translated math, inserting a separating space when the
/// boundary characters would otherwise glue two tokens together.
fn push_separated(out: &mut String, s: &str) {
    let needs_space = s.chars().next().is_some_and(|c| c.is_alphanumeric())
        && out.chars().last().is_some_and(|c| c.is_alphanumeric());
    if needs_space {
        out.push(' ');
    }
    out.push_str(s);
}

/// LaTeX macro names that are valid typst math identifiers as-is (greek and
/// the big operators that kept their names).
fn is_known_math_name(name: &str) -> bool {
    const KNOWN: &[&str] = &[
        "alpha", "beta", "gamma", "delta", "epsilon", "varepsilon", "zeta", "eta", "theta",
        "vartheta", "iota", "kappa", "lambda", "mu", "nu", "xi", "pi", "varpi", "rho",
        "varrho", "sigma", "varsigma", "tau", "upsilon", "phi", "varphi", "chi", "psi",
        "omega", "Gamma", "Delta", "Theta", "Lambda", "Xi", "Pi", "Sigma", "Upsilon",
        "Phi", "Psi", "Omega", "sum", "product", "coprod", "int", "iint", "iiint",
        "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh",
        "cosh", "tanh", "log", "ln", "lg", "exp", "det", "dim", "deg", "gcd", "max",
        "min", "sup", "inf", "lim", "vec", "hat", "bar", "dot", "ddot", "tilde",
    ];
    KNOWN.contains(&name)
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "le" | "leq" => "<=",
        "ge" | "geq" => ">=",
        "ne" | "neq" => "!=",
        "approx" => "approx",
        "times" => "times",
        "cdot" => "dot",
        "cdots" => "dots.c",
        "ldots" | "dots" => "dots",
        "vdots" => "dots.v",
        "pm" => "plus.minus",
        "mp" => "minus.plus",
        "to" | "rightarrow" => "arrow.r",
        "leftarrow" | "gets" => "arrow.l",
        "Rightarrow" => "arrow.r.double",
        "Leftarrow" => "arrow.l.double",
        "leftrightarrow" => "arrow.l.r",
        "infty" => "infinity",
        "partial" => "diff",
        "nabla" => "nabla",
        "in" => "in",
        "notin" => "in.not",
        "subset" => "subset",
        "subseteq" => "subset.eq",
        "cup" => "union",
        "cap" => "sect",
        "emptyset" | "varnothing" => "set",
        "forall" => "forall",
        "exists" => "exists",
        "equiv" => "equiv",
        "sim" => "tilde",
        "propto" => "prop",
        "angle" => "angle",
        "perp" => "bot",
        "parallel" => "parallel",
        "ldotp" => ".",
        "int" => "integral",
        "iint" => "integral.double",
        "iiint" => "integral.triple",
        "oint" => "integral.contour",
        "coprod" => "coproduct",
        _ => return None,
    })
}
