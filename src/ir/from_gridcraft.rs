//! gridcraft's workbook to the IR: a [`SheetSource`].
//!
//! gridcraft reads a workbook whole — its public API has no streaming
//! reader — so the workbook in memory is the floor of this path. What
//! the IR adds on top is streamed:
//!
//! - **A first pass** walks the cells once without formatting anything:
//!   each sheet's used range (the cells with a value or a formula), the
//!   styles in use, what the reader could not carry. It is what makes
//!   progress honest — the rows are counted before the first is written
//!   — and keeps the style table to what cells use.
//! - **A second pass** hands the cells over in batches. A batch carries
//!   the step that makes each cell show what the application shows — its
//!   value through its number format — which runs on a pool thread.
//!
//! A cell's `value` is what the file holds: for a formula cell the result
//! it saved (`Empty` when it saved none). `shown` is that value formatted;
//! `formula` is what the formula bar shows. A number in a date format is
//! a `Date`.
//!
//! Not carried, each counted as a loss: charts, shapes that hold no text,
//! slicers, pivot tables, form controls, sparklines, a VBA project; and
//! for an Excel 97-2003 file, what gridcraft's import leaves out.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gridcraft_core::date::DateSystem;
use gridcraft_core::{CellRef, RangeRef, Value};
use gridcraft_model::style::{BorderLine, Color, HAlign, PatternType, Style as GcStyle, StyleId as GcStyleId, Theme, Underline, VAlign as GcVAlign, VertAlign};
use gridcraft_model::{Cell as GcCell, CfRule, Orientation, ShapeKind, Sheet, ValidationKind, Workbook};
use gridcraft_numfmt::{Formatted, NumberFormat, format_value_full};

use super::sheets::{Batch, SheetHead, SheetSource, Show};
use super::{
    Align, Baseline, Block, BlockKind, Border, Cell, CellProps, CellStyle, CellValue, CharProps, ColSpec, Colour, Comment,
    ConditionalFormat, DefinedName, Figure, Frame, LinkTarget, Loss, Losses, Media, MediaTable, NamedRange, ParaProps, PrintSetup, Range, Resource,
    RowSpec, Size, Styles, Validation, Visibility, text_paragraph,
};

/// What gridcraft says of every import from an Excel 97-2003 file: an
/// overview of what such an import leaves out.
const LEGACY_IMPORT: &str = "Imported from an Excel 97-2003";

/// A workbook as gridcraft read it, as a source for the writers.
pub struct GridcraftSource {
    sheets: Vec<Arc<Sheet>>,
    heads: Vec<SheetHead>,
    /// The rows of each sheet that hold something, in order.
    content_rows: Vec<Vec<u32>>,
    /// Cells a dynamic-array formula filled, per sheet, in order.
    spilled: Vec<Vec<CellRef>>,
    book: Arc<StyleBook>,
    styles: Vec<CellStyle>,
    names: Vec<DefinedName>,
    losses: Vec<Loss>,
    resources: Vec<Resource>,
    /// Ids for the comments handed over.
    ids: super::Ids,
}

/// What the second pass needs to show a cell.
struct StyleBook {
    /// gridcraft's style id -> the IR's.
    ids: HashMap<GcStyleId, super::StyleId>,
    /// Per IR style: its number format, and whether it shows a number as a date.
    formats: Vec<NumberFormat>,
    dates: Vec<bool>,
    date_system: DateSystem,
}

/// Reads gridcraft's workbook into a source. `warnings` is the reader's
/// report; `legacy` says the file was an Excel 97-2003 one.
pub fn from_gridcraft(workbook: &Workbook, warnings: &[String], legacy: bool, media: &mut MediaTable) -> GridcraftSource {
    let theme = &workbook.theme;
    let mut losses = Losses::default();
    let mut ids = super::Ids::default();
    // The default style is the first: a cell without one points at it.
    let mut book = StyleBook { ids: HashMap::new(), formats: Vec::new(), dates: Vec::new(), date_system: workbook.date_system };
    let mut styles = Vec::new();
    intern(GcStyleId::DEFAULT, workbook, theme, &mut book, &mut styles);

    let mut heads = Vec::new();
    let mut content_rows = Vec::new();
    let mut spilled = Vec::new();
    for sheet in &workbook.sheets {
        // Pass one: where the cells with something in them lie, and the styles they use.
        let mut used: Option<Range> = None;
        let mut rows: Vec<u32> = Vec::new();
        let mut style_ids: HashSet<GcStyleId> = HashSet::new();
        let grow = |used: Option<Range>, at: CellRef| {
            Some(match used {
                None => Range::new((at.row, at.col), (at.row, at.col)),
                Some(used) => Range::new((used.start.0.min(at.row), used.start.1.min(at.col)), (used.end.0.max(at.row), used.end.1.max(at.col))),
            })
        };
        for (at, cell) in sheet.cells.iter() {
            if !cell.has_content() {
                continue;
            }
            used = grow(used, at);
            if rows.last() != Some(&at.row) {
                rows.push(at.row);
            }
            if style_ids.insert(cell.style) {
                intern(cell.style, workbook, theme, &mut book, &mut styles);
            }
        }
        let mut spill: Vec<CellRef> = sheet.spill.keys().copied().collect();
        spill.sort_by_key(|at| (at.row, at.col));
        for &at in &spill {
            used = grow(used, at);
            if rows.last() != Some(&at.row) {
                rows.push(at.row);
            }
        }
        rows.sort_unstable();
        spilled.push(spill);
        content_rows.push(rows);

        // What is not carried.
        losses.add("chart", sheet.charts.len() as u32);
        losses.add("slicer", sheet.slicers.len() as u32);
        losses.add("pivot table", sheet.pivots.len() as u32);
        losses.add("form control", sheet.controls.len() as u32);
        losses.add("sparkline", sheet.sparklines.len() as u32);

        heads.push(SheetHead {
            id: format!("s{}", heads.len() + 1),
            name: sheet.name.clone(),
            visibility: match sheet.visibility {
                gridcraft_model::Visibility::Visible => Visibility::Visible,
                gridcraft_model::Visibility::Hidden => Visibility::Hidden,
                gridcraft_model::Visibility::VeryHidden => Visibility::VeryHidden,
            },
            merged: sheet.merges.iter().map(range_of).collect(),
            cols: sheet.cols.iter().filter(|(_, info)| info.size.is_some() || info.hidden).map(|(index, info)| ColSpec { index: *index, width: info.size.map(points), hidden: info.hidden }).collect(),
            rows: sheet.rows.iter().filter(|(_, info)| info.size.is_some() || info.hidden).map(|(index, info)| RowSpec { index: *index, height: info.size.map(points), hidden: info.hidden }).collect(),
            freeze: sheet.freeze,
            drawings: drawings(sheet, media, &mut ids, &mut losses),
            tables: sheet.tables.iter().map(|table| NamedRange { name: table.name.clone(), range: range_of(&table.range) }).collect(),
            validations: sheet.validations.iter().map(validation_of).collect(),
            conditional_formats: sheet.cond_formats.iter().map(|cf| ConditionalFormat { ranges: cf.ranges.iter().map(range_of).collect(), rule: describe_rule(&cf.rule), style: None }).collect(),
            print: PrintSetup {
                landscape: sheet.print.orientation == Orientation::Landscape,
                area: sheet.print.print_area.as_ref().map(range_of),
                titles: titles(sheet.print.title_rows, sheet.print.title_cols),
            },
            used,
        });
    }

    if workbook.vba_project.is_some() {
        losses.add("VBA project", 1);
    }
    if legacy {
        // The reader's overview of a legacy import is the first warning.
        if let Some(overview) = warnings.iter().find(|w| w.starts_with(LEGACY_IMPORT)) {
            // What was read and what was not; not the reader's advice on saving.
            let said = overview.split("Save as .xlsx").next().unwrap_or(overview).trim();
            losses.note("legacy import", said.to_string());
        }
    }
    for warning in warnings.iter().filter(|w| !(legacy && w.starts_with(LEGACY_IMPORT))) {
        losses.note("the reader's warning", warning.clone());
    }

    let names = workbook
        .names
        .iter()
        .map(|name| DefinedName { name: name.name.clone(), refers_to: name.formula.clone(), scope: name.scope.map(|sheet| format!("s{}", sheet + 1)) })
        .collect();
    let resources = media.resources.clone();
    GridcraftSource {
        sheets: workbook.sheets.clone(),
        heads,
        content_rows,
        spilled,
        book: Arc::new(book),
        styles,
        names,
        losses: losses.into_list(),
        resources,
        ids,
    }
}

impl GridcraftSource {
    /// The styles the cells use, by the ids the cells carry.
    pub fn styles(&self) -> Styles {
        Styles { paragraph: Default::default(), cell: self.styles.clone() }
    }

    pub fn resources(&self) -> &[Resource] {
        &self.resources
    }
}

/// A gridcraft cell as the IR has it, `shown` still empty.
fn cell_of(at: CellRef, cell: Option<&GcCell>, spilled: Option<&Value>, sheet: &Sheet, book: &StyleBook, ids: &mut super::Ids) -> Cell {
    let style = book_style(book, cell.map_or(GcStyleId::DEFAULT, |cell| cell.style));
    let date = book.dates[style as usize];
    let raw = match (cell, spilled) {
        (Some(cell), _) => cell.value.clone(),
        (None, Some(value)) => value.clone(),
        (None, None) => Value::Empty,
    };
    let value = match raw {
        Value::Empty => CellValue::Empty,
        Value::Number(number) if date => CellValue::Date(number),
        Value::Number(number) => CellValue::Number(number),
        Value::Text(text) => CellValue::Text(text.to_string()),
        Value::Bool(value) => CellValue::Bool(value),
        Value::Error(error) => CellValue::Error(error.as_str().to_string()),
        other => CellValue::Text(other.display()),
    };
    Cell {
        value,
        shown: String::new(),
        formula: cell.and_then(|cell| cell.formula.as_ref()).map(|formula| super::Formula { text: formula.text.clone(), array: formula.array.as_ref().map(range_of) }),
        style,
        hyperlink: sheet.hyperlinks.get(&at).map(|link| target_of(&link.target, link.external)),
            comment: sheet.comments.get(&at).map(|comment| {
                // A thread: the comment, and each answer with its author and, when the
                // file says, its time.
                Comment {
                    id: ids.next("c"),
                    author: comment.author.clone(),
                    date: comment.dates.first().filter(|date| !date.is_empty()).cloned(),
                    blocks: vec![text_paragraph(ids, &comment.text)],
                    replies: comment
                        .replies
                        .iter()
                        .enumerate()
                        .map(|(index, (author, text))| Comment {
                            id: ids.next("c"),
                            author: author.clone(),
                            date: comment.dates.get(index + 1).filter(|date| !date.is_empty()).cloned(),
                            blocks: vec![text_paragraph(ids, text)],
                            replies: Vec::new(),
                        })
                        .collect(),
                }
            }),
    }
}

/// Where a cell's link goes, as the IR says it. A place in this workbook
/// is `Sheet2!A1`, or the same written as a relationship to `#Sheet2!A1`
/// (openpyxl writes it so): both lead to the sheet's section. Anything
/// else is the file's target as it stands.
fn target_of(target: &str, external: bool) -> LinkTarget {
    if let Some(place) = target.strip_prefix('#').filter(|place| !place.is_empty()) {
        return LinkTarget::Anchor(place.to_string());
    }
    if !external {
        LinkTarget::Anchor(target.to_string())
    } else if is_web(target) {
        LinkTarget::External(target.to_string())
    } else {
        LinkTarget::Relative(target.to_string())
    }
}

/// gridcraft says a link is outside the workbook for a file path too.
fn is_web(target: &str) -> bool {
    target.contains("://") || target.starts_with("mailto:")
}

impl SheetSource for GridcraftSource {
    fn sheets(&self) -> &[SheetHead] {
        &self.heads
    }

    fn names(&self) -> &[DefinedName] {
        &self.names
    }

    fn losses(&self) -> &[Loss] {
        &self.losses
    }

    fn next_batch(&mut self, sheet: usize, from: u32, rows: usize, cells: usize) -> Option<Batch> {
        let last = self.heads[sheet].used?.end.0;
        if from > last {
            return None;
        }
        let limit = from.saturating_add(rows.max(1).min(u32::MAX as usize) as u32);
        let model = Arc::clone(&self.sheets[sheet]);
        let last_col = self.heads[sheet].used?.end.1;
        let range = RangeRef::new(CellRef::new(from, 0), CellRef::new(limit.saturating_sub(1), last_col));
        let stored = model.cells.iter_range(range).filter(|(_, cell)| cell.has_content()).map(|(at, cell)| (at, (Some(cell), None)));
        let spilled = self.spilled[sheet].iter().filter(|at| from <= at.row && at.row < limit).map(|at| (*at, (None, model.spill.get(at))));
        let mut merged = merge(stored, spilled).peekable();
        let mut out: Vec<(u32, u32, Cell)> = Vec::new();
        while out.len() < cells {
            let Some((at, (cell, spilled))) = merged.next() else { break };
            out.push((at.row, at.col, cell_of(at, cell, spilled, &model, &self.book, &mut self.ids)));
        }
        // A row is never cut in two.
        if let Some(row) = out.last().map(|(row, _, _)| *row) {
            while merged.peek().is_some_and(|(at, _)| at.row == row) {
                let (at, (cell, spilled)) = merged.next().expect("peeked just above");
                out.push((at.row, at.col, cell_of(at, cell, spilled, &model, &self.book, &mut self.ids)));
            }
        }
        // The batch runs to the end of the used range only when nothing is
        // left after its last row: neither in its row range (cut by the
        // cell limit) nor beyond it.
        let included = out.last().map(|(row, _, _)| *row);
        let through = match included {
            // Cut short, by the cell limit or by the row range: the next
            // batch starts after the last row taken.
            Some(row) if merged.peek().is_some() || self.content_rows[sheet].iter().any(|beyond| *beyond > row) => row,
            // To the end.
            Some(_) => last,
            // Nothing in the row range: run up to the row before the next
            // one with something in it.
            None => self.content_rows[sheet].iter().find(|beyond| **beyond >= limit).map_or(last, |next| next - 1),
        };
        Some(Batch { through, cells: out, show: self.shower() })
    }
}

/// A cell as the two sequences give it: the cell the store holds, or the value
/// a spilled formula left; at most one is set.
type Sourced<'a> = (CellRef, (Option<&'a GcCell>, Option<&'a Value>));

/// Two sequences of cells, each in sheet order, as one in sheet order.
fn merge<'a>(left: impl Iterator<Item = Sourced<'a>> + 'a, right: impl Iterator<Item = Sourced<'a>> + 'a) -> impl Iterator<Item = Sourced<'a>> + 'a {
    let mut left = left.peekable();
    let mut right = right.peekable();
    std::iter::from_fn(move || {
        let take_left = match (left.peek(), right.peek()) {
            (None, None) => return None,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some((a, _)), Some((b, _))) => (a.row, a.col) <= (b.row, b.col),
        };
        if take_left { left.next() } else { right.next() }
    })
}

impl GridcraftSource {
    /// The step a batch runs on a pool thread: every cell takes what it shows.
    fn shower(&self) -> Show {
        let book = Arc::clone(&self.book);
        Box::new(move |cells| {
            for (_, _, cell) in cells {
                cell.shown = shown(&cell.value, &book.formats[cell.style as usize], book.date_system);
            }
        })
    }
}

/// Interns a style: gives it its IR id, its number format.
fn intern(id: GcStyleId, workbook: &Workbook, theme: &Theme, book: &mut StyleBook, styles: &mut Vec<CellStyle>) {
    if book.ids.contains_key(&id) {
        return;
    }
    let style = workbook.styles.get(id);
    let format = NumberFormat::parse(style.num_fmt.as_str());
    book.dates.push(format.is_date());
    book.formats.push(format);
    let index = styles.len() as super::StyleId;
    book.ids.insert(id, index);
    styles.push(cell_style(style, theme));
}

fn book_style(book: &StyleBook, id: GcStyleId) -> super::StyleId {
    book.ids.get(&id).copied().unwrap_or(0)
}

/// A style as a cell of the IR sees it.
fn cell_style(style: &GcStyle, theme: &Theme) -> CellStyle {
    let font = &style.font;
    let rgb = |color: Color| color.resolve(theme).map(|[r, g, b]| Colour::rgb(r, g, b));
    let line = |line: &BorderLine| {
        (!line.is_none()).then(|| Border { style: format!("{:?}", line.style).to_ascii_lowercase(), width: line.style.width(), colour: rgb(line.color) })
    };
    CellStyle {
        number_format: (style.num_fmt.as_str() != "General").then(|| style.num_fmt.as_str().to_string()),
        props: CharProps {
            bold: font.bold,
            italic: font.italic,
            strike: font.strike,
            underline: !matches!(font.underline, Underline::None),
            code: false,
            hidden: false,
            colour: rgb(font.color),
            background: None,
            size_pt: Some(font.size),
            font: (!font.name.is_empty()).then(|| font.name.clone()),
            baseline: match font.vert {
                VertAlign::Baseline => Baseline::Normal,
                VertAlign::Superscript => Baseline::Super,
                VertAlign::Subscript => Baseline::Sub,
            },
        },
        cell: CellProps {
            fill: (style.fill.pattern != PatternType::None).then(|| rgb(style.fill.fg)).flatten(),
            borders: vec![line(&style.borders.top), line(&style.borders.right), line(&style.borders.bottom), line(&style.borders.left)],
            valign: match style.align.v {
                GcVAlign::Top => super::VAlign::Top,
                GcVAlign::Center => super::VAlign::Middle,
                GcVAlign::Bottom | GcVAlign::Justify | GcVAlign::Distributed => super::VAlign::Bottom,
            },
        },
        align: match style.align.h {
            HAlign::General => Align::General,
            HAlign::Left => Align::Left,
            HAlign::Center | HAlign::CenterAcross => Align::Center,
            HAlign::Right => Align::Right,
            HAlign::Justify | HAlign::Fill | HAlign::Distributed => Align::Justify,
        },
        valign: match style.align.v {
            GcVAlign::Top => super::VAlign::Top,
            GcVAlign::Center => super::VAlign::Middle,
            GcVAlign::Bottom | GcVAlign::Justify | GcVAlign::Distributed => super::VAlign::Bottom,
        },
    }
}

/// What a cell shows: its value through its number format, digits kept
/// for a General number (never an exponent), a space where a repeat fill
/// would expand.
fn shown(value: &CellValue, format: &NumberFormat, system: DateSystem) -> String {
    let value = match value {
        CellValue::Empty => return String::new(),
        CellValue::Number(number) | CellValue::Date(number) => Value::Number(*number),
        CellValue::Text(text) => Value::Text(Arc::from(text.as_str())),
        CellValue::Bool(value) => Value::Bool(*value),
        CellValue::Error(error) => return error.clone(),
    };
    let Formatted { text, fill, .. } = format_value_full(&value, format, system);
    match fill {
        Some((_, at)) if text.is_char_boundary(at) => format!("{} {}", &text[..at], &text[at..]),
        _ => text,
    }
}

/// Pictures, text boxes and equations with their frames; the rest of what
/// is drawn is counted as lost.
fn drawings(sheet: &Sheet, media: &mut MediaTable, ids: &mut super::Ids, losses: &mut Losses) -> Vec<Block> {
    let mut out = Vec::new();
    for image in &sheet.images {
        let resource = media.register(&format!("image-{}.{}", image.id, extension(&image.mime)), &image.mime, (*image.data).clone());
        let anchor = image.anchor;
        let alt = if image.alt.is_empty() { anchor.cell.a1() } else { image.alt.clone() };
        out.push(Block {
            frame: Some(Frame { x: (sheet.col_left(anchor.cell.col) + f64::from(anchor.dx)) as f32, y: (sheet.row_top(anchor.cell.row) + f64::from(anchor.dy)) as f32, size: Size { width: anchor.width, height: anchor.height }, rotation_deg: 0.0, floating: true }),
            ..Block::new(ids.next("b"), BlockKind::Figure(Figure { media: Media::Image, resource: Some(resource), src: None, alt, crop: None, caption: Vec::new() }))
        });
    }
    for (at, picture) in &sheet.cell_pictures {
        let resource = media.register(&format!("picture-{}.{}", at.a1(), extension(&picture.mime)), &picture.mime, picture.data.clone());
        let alt = if picture.alt.is_empty() { at.a1() } else { picture.alt.clone() };
        out.push(Block {
            frame: Some(Frame { x: sheet.col_left(at.col) as f32, y: sheet.row_top(at.row) as f32, size: Size { width: sheet.col_width(at.col), height: sheet.row_height(at.row) }, rotation_deg: 0.0, floating: false }),
            ..Block::new(ids.next("b"), BlockKind::Figure(Figure { media: Media::Image, resource: Some(resource), src: None, alt, crop: None, caption: Vec::new() }))
        });
    }
    let mut shapes = 0;
    for shape in &sheet.shapes {
        let kind = match shape.kind {
            ShapeKind::TextBox if !shape.text.trim().is_empty() => BlockKind::Paragraph(super::Paragraph {
                runs: vec![super::Inline::Text { text: shape.text.clone(), props: CharProps::default() }],
                props: ParaProps::default(),
                base: CharProps::default(),
            }),
            ShapeKind::Equation if !shape.text.trim().is_empty() => BlockKind::Math { latex: shape.text.clone() },
            _ => {
                shapes += 1;
                continue;
            }
        };
        let anchor = shape.anchor;
        out.push(Block {
            frame: Some(Frame { x: (sheet.col_left(anchor.cell.col) + f64::from(anchor.dx)) as f32, y: (sheet.row_top(anchor.cell.row) + f64::from(anchor.dy)) as f32, size: Size { width: anchor.width, height: anchor.height }, rotation_deg: shape.rotation, floating: true }),
            ..Block::new(ids.next("b"), kind)
        });
    }
    losses.add("shape", shapes);
    out
}

/// The last part of a media type: `image/png` is `png`.
fn extension(mime: &str) -> &str {
    mime.rsplit('/').next().filter(|ext| ext.len() <= 8 && ext.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin")
}

fn validation_of(validation: &gridcraft_model::Validation) -> Validation {
    let mut rule = format!("{:?}", validation.kind);
    match validation.kind {
        ValidationKind::Any => {}
        ValidationKind::List | ValidationKind::Custom if !validation.f1.is_empty() => rule.push_str(&format!(" {}", validation.f1)),
        _ => {
            rule.push_str(&format!(" {:?} {}", validation.op, validation.f1));
            if let Some(f2) = &validation.f2 {
                rule.push_str(&format!(" and {f2}"));
            }
        }
    }
    let prompt = validation.show_input.then(|| match (validation.input_title.trim(), validation.input_message.trim()) {
        ("", "") => None,
        (title, "") => Some(title.to_string()),
        ("", message) => Some(message.to_string()),
        (title, message) => Some(format!("{title}: {message}")),
    }).flatten();
    Validation { ranges: validation.ranges.iter().map(range_of).collect(), rule, prompt }
}

/// A conditional format's rule in a line: its kind and what it compares.
fn describe_rule(rule: &CfRule) -> String {
    use gridcraft_model::CfValueKind;
    let value = |kind: &CfValueKind| match kind {
        CfValueKind::Min => "min".to_string(),
        CfValueKind::Max => "max".to_string(),
        CfValueKind::Number(n) => n.to_string(),
        CfValueKind::Percent(n) => format!("{n}%"),
        CfValueKind::Percentile(n) => format!("percentile {n}"),
        CfValueKind::Formula(text) => text.clone(),
    };
    match rule {
        CfRule::CellIs { op, a, b, .. } => match b {
            Some(b) => format!("{op:?} {a} and {b}"),
            None => format!("{op:?} {a}"),
        },
        CfRule::Expression { formula, .. } => format!("formula {formula}"),
        CfRule::ContainsText { text, .. } => format!("contains {text}"),
        CfRule::NotContainsText { text, .. } => format!("does not contain {text}"),
        CfRule::BeginsWith { text, .. } => format!("begins with {text}"),
        CfRule::EndsWith { text, .. } => format!("ends with {text}"),
        CfRule::Blanks { .. } => "is blank".to_string(),
        CfRule::NoBlanks { .. } => "is not blank".to_string(),
        CfRule::Errors { .. } => "is an error".to_string(),
        CfRule::NoErrors { .. } => "is not an error".to_string(),
        CfRule::Duplicate { .. } => "is a duplicate".to_string(),
        CfRule::Unique { .. } => "is unique".to_string(),
        CfRule::Top10 { bottom, percent, rank, .. } => {
            format!("{} {rank}{}", if *bottom { "bottom" } else { "top" }, if *percent { " percent" } else { "" })
        }
        CfRule::AboveAverage { below, equal, std_dev, .. } => {
            format!("{} average{}{}", if *below { "below" } else { "above" }, if *equal { " or equal" } else { "" }, if *std_dev > 0 { format!(" by {std_dev} standard deviations") } else { String::new() })
        }
        CfRule::TimePeriod { period, .. } => format!("in {period}"),
        CfRule::ColorScale { stops, .. } => format!("colour scale ({})", stops.iter().map(|(kind, _)| value(kind)).collect::<Vec<_>>().join(", ")),
        CfRule::DataBar { min, max, .. } => format!("data bar from {} to {}", value(min), value(max)),
        CfRule::IconSet { set, thresholds, .. } => format!("icon set {set} at {}", thresholds.iter().map(value).collect::<Vec<_>>().join(", ")),
    }
}

/// `1:3,A:B`: the rows and columns a sheet repeats on every printed page.
fn titles(rows: Option<(u32, u32)>, cols: Option<(u32, u32)>) -> Option<String> {
    let rows = rows.map(|(from, to)| if from == to { format!("{}", from + 1) } else { format!("{}:{}", from + 1, to + 1) });
    let cols = cols.map(|(from, to)| if from == to { super::column_letters(from) } else { format!("{}:{}", super::column_letters(from), super::column_letters(to)) });
    let said: Vec<String> = rows.into_iter().chain(cols).collect();
    (!said.is_empty()).then(|| said.join(","))
}

fn range_of(range: &RangeRef) -> Range {
    Range::new((range.start.row, range.start.col), (range.end.row, range.end.col))
}

/// A size gridcraft gives in pixels at 96 dpi, in points.
fn points(pixels: f32) -> f32 {
    pixels * 0.75
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Bundle, CellValue, Kind, Source};
    use crate::render::sheets::{Frame, Outputs, write_workbook};
    use crate::tasks::{Config as PoolConfig, Pool};
    use gridcraft_core::CellError;
    use gridcraft_model::style::{Font, NumFmt};
    use gridcraft_model::Formula as GcFormula;

    fn workbook() -> Workbook {
        let mut wb = Workbook::new();
        let percent = wb.styles.intern(GcStyle { num_fmt: NumFmt::new("0.0%"), ..GcStyle::default() });
        let date = wb.styles.intern(GcStyle { num_fmt: NumFmt::new("yyyy-mm-dd"), ..GcStyle::default() });
        let bold = wb.styles.intern(GcStyle { font: Font { bold: true, ..Font::default() }, ..GcStyle::default() });
        let sheet = Arc::make_mut(&mut wb.sheets[0]);
        sheet.cells.set(CellRef::new(0, 0), GcCell::value(Value::from("Item")));
        sheet.cells.set(CellRef::new(0, 1), GcCell::styled(Value::from(0.125), percent));
        sheet.cells.set(CellRef::new(0, 2), GcCell::styled(Value::from(45_000.0), date));
        sheet.cells.set(CellRef::new(1, 0), GcCell::value(Value::from(10.0)));
        sheet.cells.set(CellRef::new(2, 0), GcCell::value(Value::from(20.0)));
        let sum = GcCell { value: Value::from(30.0), formula: Some(Arc::new(GcFormula::new("=A2+A3"))), ..GcCell::styled(Value::from(30.0), bold) };
        sheet.cells.set(CellRef::new(2, 1), sum);
        let failed = GcCell { value: Value::from(CellError::Div0), formula: Some(Arc::new(GcFormula::new("=1/0"))), ..GcCell::default() };
        sheet.cells.set(CellRef::new(2, 2), failed);
        sheet.cells.set(CellRef::new(4, 0), GcCell::formula(GcFormula::new("=VLOOKUP(1,A2:A3,2)")));
        sheet.cells.set(CellRef::new(6, 2), GcCell::value(Value::from(CellError::NA)));
        sheet.comments.insert(
            CellRef::new(2, 1),
            gridcraft_model::Comment {
                author: "Ada".into(),
                text: "check the sum".into(),
                replies: vec![("Bob".into(), "done".into())],
                threaded: true,
                resolved: false,
                visible: false,
                dates: vec!["2026-11-24T10:00:00Z".into()],
                note_box: None,
            },
        );
        sheet.merges.push(RangeRef::new(CellRef::new(0, 0), CellRef::new(0, 2)));
        sheet.hyperlinks.insert(
            CellRef::new(1, 2),
            gridcraft_model::Hyperlink { target: "Hidden!A1".into(), tooltip: None, external: false },
        );
        sheet.cells.set(CellRef::new(1, 2), GcCell::value(Value::from("go")));
        let mut hidden = Sheet::new("Hidden");
        hidden.visibility = gridcraft_model::Visibility::Hidden;
        hidden.cells.set(CellRef::new(0, 0), GcCell::value(Value::from("far")));
        wb.sheets.push(Arc::new(hidden));
        wb.names.push(gridcraft_model::DefinedName { name: "Total".into(), scope: None, formula: "Sheet1!$B$3".into(), comment: String::new(), hidden: false });
        wb
    }

    fn write(wb: &Workbook, warnings: &[String], legacy: bool, threads: usize) -> (String, Bundle, crate::ir::sheets::WorkbookStats) {
        let mut media = MediaTable::default();
        let mut source = from_gridcraft(wb, warnings, legacy, &mut media);
        let styles = source.styles();
        let resources = source.resources().to_vec();
        let source_info = Source { name: "book.xlsx".into(), format: "xlsx".into(), engine: "gridcraft".into(), mode: "ir".into() };
        let frame = Frame { source: &source_info, resources: &resources, styles: &styles };
        let mut md = Vec::new();
        let mut json = Vec::new();
        let pool = Pool::start(PoolConfig { name: "book.xlsx".into(), threads, memory_limit: 0, total_rows: 0, begun: None, memory_before: None });
        let stats = write_workbook(&mut source, &frame, &HashMap::new(), &pool, Outputs { markdown: &mut md, json: Some(&mut json) }).unwrap();
        assert_eq!(pool.finish(Ok(())).outcome, crate::tasks::Outcome::Done);
        (String::from_utf8(md).unwrap(), serde_json::from_slice(&json).unwrap(), stats)
    }

    fn cell(bundle: &Bundle, sheet: usize, row: u32, col: u32) -> &Cell {
        let Kind::Sheets(doc) = &bundle.ir.kind else { unreachable!() };
        doc.sheets[sheet].cells.iter().find(|(r, c, _)| *r == row && *c == col).map(|(_, _, cell)| cell).unwrap_or_else(|| panic!("no cell at {row},{col}"))
    }

    #[test]
    fn cells_show_what_the_application_shows_and_keep_what_the_file_holds() {
        let (md, bundle, stats) = write(&workbook(), &[], false, 2);
        let shown = |sheet: usize, row: u32, col: u32| cell(&bundle, sheet, row, col).shown.clone();
        assert_eq!(shown(0, 0, 1), "12.5%");
        assert_eq!(shown(0, 0, 2), "2023-03-15");
        assert_eq!(shown(0, 2, 1), "30");
        assert_eq!(shown(0, 2, 2), "#DIV/0!");
        assert_eq!(shown(0, 4, 0), "", "a formula with no saved result shows the formula only");
        assert_eq!(cell(&bundle, 0, 0, 2).value, CellValue::Date(45_000.0), "a number in a date format is a date");
        assert_eq!(cell(&bundle, 0, 0, 1).value, CellValue::Number(0.125));
        let sum = cell(&bundle, 0, 2, 1);
        assert_eq!(sum.formula.as_ref().map(|f| f.text.as_str()), Some("A2+A3"));
        assert_eq!(sum.value, CellValue::Number(30.0));
        let comment = sum.comment.as_ref().unwrap();
        assert_eq!(comment.author, "Ada");
        assert_eq!(comment.date.as_deref(), Some("2026-11-24T10:00:00Z"));
        assert_eq!(comment.blocks.len(), 1);
        assert_eq!(comment.replies.len(), 1, "the one answer, with its author");
        assert_eq!((comment.replies[0].author.as_str(), comment.replies[0].date.as_deref()), ("Bob", None));
        assert!(matches!(cell(&bundle, 0, 1, 2).hyperlink, Some(LinkTarget::Anchor(ref place)) if place == "Hidden!A1"));
        // The styles in use, and no more.
        assert_eq!(bundle.ir.styles.cell.len(), 4, "the default, percent, date and bold");
        assert_eq!(bundle.ir.styles.cell[1].number_format.as_deref(), Some("0.0%"));
        assert!(bundle.ir.styles.cell[3].props.bold);
        // Only what holds something is a cell of the IR.
        assert_eq!(bundle.ir.names[0].refers_to, "Sheet1!$B$3");
        let Kind::Sheets(doc) = &bundle.ir.kind else { unreachable!() };
        assert_eq!(doc.sheets[0].cells.len(), 10);
        assert_eq!(doc.sheets[0].merged, [Range::new((0, 0), (0, 2))]);
        assert_eq!(stats, crate::ir::sheets::WorkbookStats { sheets: 2, rows: 8, cells: 11, formulas: 3, comments: 1 });
        assert_eq!(
            md,
            concat!(
                "# book.xlsx\n\n\
             ## Sheet1\n\n\
             |  | A | B | C |\n\
             |---|---|---|---|\n\
             | 1 | Item | 12.5% | 2023-03-15 |\n\
             | 2 | 10 |  | [go](#hidden-hidden) |\n\
             | 3 | 20 | 30 $=A2+A3$ | #DIV/0! $=1/0$ |\n\
             | 4 |  |  |  |\n\
             | 5 | \\[=VLOOKUP(1,A2:A3,2)\\] |  |  |\n\
             | 6 |  |  |  |\n\
             | 7 |  |  | #N/A |\n\
             \n\
             - **B3** — Ada (2026-11-24T10:00:00Z): check the sum\n",
                "  - Bob: done\n\n\
             Merged cells: A1:C1.\n\n\
             ## Hidden (hidden)\n\n\
             |  | A |\n\
             |---|---|\n\
             | 1 | far |\n\n\
             ## Defined names\n\n\
             - **Total**: Sheet1!$B$3\n",
            )
        );
    }

    #[test]
    fn a_link_to_a_place_in_this_workbook_leads_to_the_sheet_however_the_file_writes_it() {
        let mut wb = workbook();
        let sheet = Arc::make_mut(&mut wb.sheets[0]);
        let mut linked = |place: CellRef, text: &str, target: &str, external: bool| {
            sheet.hyperlinks.insert(place, gridcraft_model::Hyperlink { target: target.into(), tooltip: None, external });
            sheet.cells.set(place, GcCell::value(Value::from(text)));
        };
        // The same place as a relationship to `#Hidden!A1`, as openpyxl writes it.
        linked(CellRef::new(1, 1), "go too", "#Hidden!A1", true);
        // A cell of another workbook, and a page: the file's target as it stands.
        linked(CellRef::new(3, 0), "other book", "../other/Book.xlsx#Sheet1!A2", true);
        linked(CellRef::new(3, 1), "page", "https://example.com/page#part", true);
        let (md, bundle, _) = write(&wb, &[], false, 2);
        let target = |row: u32, col: u32| cell(&bundle, 0, row, col).hyperlink.clone();
        assert!(matches!(target(1, 1), Some(LinkTarget::Anchor(ref place)) if place == "Hidden!A1"));
        assert!(matches!(target(3, 0), Some(LinkTarget::Relative(ref path)) if path == "../other/Book.xlsx#Sheet1!A2"));
        assert!(matches!(target(3, 1), Some(LinkTarget::External(ref url)) if url == "https://example.com/page#part"));
        assert!(md.contains("| 2 | 10 | [go too](#hidden-hidden) | [go](#hidden-hidden) |\n"), "{md}");
        assert!(md.contains("| 4 | [other book](../other/Book.xlsx#Sheet1!A2) | [page](https://example.com/page#part) |  |\n"), "{md}");
    }

    #[test]
    fn batches_are_cut_by_rows_and_by_cells_and_lose_no_row() {
        let mut wb = Workbook::new();
        let sheet = Arc::make_mut(&mut wb.sheets[0]);
        // 30 rows of 10 cells: past the 256 cells of a level 1 batch several times over.
        for row in 0..30u32 {
            for col in 0..10u32 {
                sheet.cells.set(CellRef::new(row, col), GcCell::value(Value::from(f64::from(row * 100 + col))));
            }
        }
        let mut media = MediaTable::default();
        let mut source = from_gridcraft(&wb, &[], false, &mut media);
        // A batch of 4 rows at most, 25 cells at most.
        let mut seen = Vec::new();
        let mut from = 0;
        let mut batches = 0;
        while let Some(batch) = source.next_batch(0, from, 4, 25) {
            assert!(batch.through >= from);
            // 25 cells is two rows and half of a third; the third is not cut.
            assert_eq!(batch.cells.len(), 30, "three whole rows");
            for (row, col, _) in &batch.cells {
                seen.push((*row, *col));
            }
            from = batch.through + 1;
            batches += 1;
        }
        assert_eq!(batches, 10, "30 rows, three to a batch");
        assert_eq!(seen.len(), 300);
        assert_eq!(seen[0], (0, 0));
        assert_eq!(seen[299], (29, 9));
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "every cell once, in order");
    }

    #[test]
    fn a_range_that_reaches_the_end_of_the_sheet_is_not_the_end_by_itself() {
        // 300 rows of 10 cells. A batch may cover 4,096 rows — the whole
        // sheet — but only 100 cells: ten rows. It once ended the sheet at
        // its hundredth cell, and 290 rows were never written.
        let mut wb = Workbook::new();
        let sheet = Arc::make_mut(&mut wb.sheets[0]);
        for row in 0..300u32 {
            for col in 0..10u32 {
                sheet.cells.set(CellRef::new(row, col), GcCell::value(Value::from(f64::from(row))));
            }
        }
        // A row far below, past any batch's row range that stopped at row 299's batch.
        sheet.cells.set(CellRef::new(9_000, 3), GcCell::value(Value::from(1.0)));
        let mut media = MediaTable::default();
        let mut source = from_gridcraft(&wb, &[], false, &mut media);
        let mut seen = Vec::new();
        let mut from = 0;
        let mut batches = 0;
        while let Some(batch) = source.next_batch(0, from, 4_096, 100) {
            assert!(batch.through >= from, "a batch covers at least the row it starts at");
            for (row, col, _) in &batch.cells {
                seen.push((*row, *col));
            }
            from = batch.through + 1;
            batches += 1;
            assert!(batches < 100);
        }
        // Thirty batches of ten rows, one over the empty stretch, one for the row far below.
        assert_eq!(batches, 32);
        assert_eq!(seen.len(), 3_001, "every cell");
        assert_eq!(seen[2_999], (299, 9));
        assert_eq!(seen[3_000], (9_000, 3));
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "every cell once, in order");
    }

    #[test]
    fn what_is_not_carried_is_counted() {
        let warnings = vec![
            "Imported from an Excel 97-2003 (.xls) workbook: values were read. Charts, pictures, comments and other features are not imported yet.".to_string(),
            "shared formula 7 could not be expanded".to_string(),
        ];
        let (md, bundle, _) = write(&workbook(), &warnings, true, 0);
        let loss = |feature: &str| bundle.ir.losses.iter().find(|l| l.feature == feature);
        let legacy = loss("legacy import").expect("a legacy import says what it leaves out");
        let detail = legacy.detail.as_deref().unwrap();
        assert!(detail.starts_with("Imported from an Excel 97-2003") && detail.ends_with("are not imported yet."), "{detail}");
        assert_eq!(loss("the reader's warning").unwrap().detail.as_deref(), Some("shared formula 7 could not be expanded"));
        assert!(md.starts_with("<!-- xxun did not carry: "), "{md}");
        // Not a legacy file: the notice is the reader's warning like any other.
        let (_, bundle, _) = write(&workbook(), &warnings, false, 0);
        assert!(bundle.ir.losses.iter().all(|l| l.feature != "legacy import"));
    }
}
