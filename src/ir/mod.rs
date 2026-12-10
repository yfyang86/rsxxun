//! The common IR: one in-memory representation of a converted file, from
//! which Markdown (and later other outputs) is derived.
//!
//! Text, sheets and slides share the block and inline types and differ in
//! their container. Geometry and hints ride on the blocks, so a text box is
//! a paragraph with a frame. Text hints are resolved (what the text looks
//! like, not what was written over the style), and the named style stays on
//! the block. Nothing a reader saw and could not carry is dropped without
//! a line in [`Ir::losses`].
//!
//! A [`Bundle`] serialises as JSON with the IR under the field `ir`:
//! `{"source": {...}, "ir": {...}}`. Every block carries an id.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod from_anydoc;
pub mod from_deckcraft;
pub mod from_gridcraft;
pub mod from_wordcraft;
pub mod json_stream;
pub mod sheets;

/// Stable identity of an element inside one document ("b17"), so that a
/// database can store blocks and refer back to them.
pub type ElemId = String;
pub type ResourceId = u32;
pub type StyleId = u32;

/// A converted file: where it came from, and its IR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub source: Source,
    pub ir: Ir,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub name: String,
    /// docx, xlsx, pptx, doc, …
    pub format: String,
    /// The reader that produced this: "wordcraft", "anydoc", …
    pub engine: String,
    /// fast, accurate, ir
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ir {
    pub kind: Kind,
    pub resources: Vec<Resource>,
    pub styles: Styles,
    pub names: Vec<DefinedName>,
    pub losses: Vec<Loss>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Text(TextDoc),
    Sheets(SheetDoc),
    Slides(SlideDoc),
    /// No pages and no stories of its own (rtf, epub, html, csv).
    Flow(Vec<Block>),
}

// ── text ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextDoc {
    pub body: Vec<Block>,
    pub sections: Vec<Section>,
    /// Footnotes and endnotes.
    pub notes: Vec<Note>,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// The body ends here (exclusive block index); `None` for the last section.
    pub upto: Option<usize>,
    pub props: SectionProps,
    pub headers: Vec<Story>,
    pub footers: Vec<Story>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionProps {
    pub page: Option<Size>,
    pub landscape: bool,
    pub margins: Option<Insets>,
    pub columns: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub variant: StoryVariant,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoryVariant {
    Default,
    FirstPage,
    EvenPages,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub kind: NoteKind,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteKind {
    Footnote,
    Endnote,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub date: Option<String>,
    pub blocks: Vec<Block>,
    /// The answers to it in a thread, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Comment>,
}

// ── blocks and inlines ──────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: ElemId,
    pub kind: BlockKind,
    /// Where the block sits, when the source positions it (points, in the
    /// frame of its page, slide, canvas or cell).
    pub frame: Option<Frame>,
    /// The named style it was given, when it was given one.
    pub style: Option<String>,
    /// Nothing a reader needs: a rule, an empty spacer, decoration.
    pub decorative: bool,
    /// How the source draws the shape the block sits in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<ShapeLook>,
}

impl Block {
    pub fn new(id: ElemId, kind: BlockKind) -> Self {
        Block { id, kind, frame: None, style: None, decorative: false, look: None }
    }
}

/// A shape's own look, apart from its text: its geometry and its fill and
/// line. Markdown shows none of it; the slide's picture does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeLook {
    /// `rect`, `ellipse`, `roundRect`, a custom path…
    pub geometry: String,
    pub fill: Option<Colour>,
    pub line: Option<Border>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BlockKind {
    Paragraph(Paragraph),
    Heading(Heading),
    List(List),
    Table(Table),
    Figure(Figure),
    Code {
        language: Option<String>,
        text: String,
    },
    Math {
        latex: String,
    },
    Quote {
        children: Vec<Block>,
    },
    Field(Field),
    /// A comment starts or ends here.
    CommentRef(CommentRef),
    Break {
        break_kind: BreakKind,
    },
    /// A horizontal rule.
    Rule,
    /// Children that belong together and are laid out in flow.
    Group {
        children: Vec<Block>,
    },
    /// Children placed by their own frames inside this block's frame.
    Canvas {
        children: Vec<Block>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    pub runs: Vec<Inline>,
    pub props: ParaProps,
    /// The hints of the paragraph's own style, resolved: what every run in
    /// it has before it says anything. Markdown marks what differs from it.
    pub base: CharProps,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heading {
    /// 1 to 9.
    pub level: u8,
    /// The section number as the source shows it ("2.1", "第3章", "A"),
    /// when the heading is numbered.
    pub number: Option<String>,
    pub runs: Vec<Inline>,
    pub props: ParaProps,
    /// The hints of the heading style itself (headings are often bold).
    pub base: CharProps,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParaProps {
    pub align: Align,
    pub indent_left: Option<f32>,
    pub indent_first: Option<f32>,
    pub space_before: Option<f32>,
    pub space_after: Option<f32>,
    /// Line spacing as a multiple of the single line.
    pub line_spacing: Option<f32>,
    pub keep_with_next: bool,
    /// (numbering definition, level) when the paragraph is a list item.
    pub numbering: Option<(u32, u32)>,
}

impl Default for ParaProps {
    fn default() -> Self {
        ParaProps {
            align: Align::Left,
            indent_left: None,
            indent_first: None,
            space_before: None,
            space_after: None,
            line_spacing: None,
            keep_with_next: false,
            numbering: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    /// The application decides: a sheet shows text on the left and
    /// numbers on the right.
    General,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub ordered: bool,
    pub start: u64,
    pub marker: Option<Marker>,
    pub items: Vec<ListItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListItem {
    pub blocks: Vec<Block>,
    /// A marker text the source overrides ("a)", "第3条").
    pub marker_label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Marker {
    Bullet,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    /// Numbering by words: 一, 二, 三 …
    Ideograph,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub rows: Vec<TableRow>,
    /// Columns of the grid; a spanned cell covers several.
    pub col_count: u32,
    /// Rows at the top that name the columns: those the source marks as
    /// repeating headers, else the ones that read as a header
    /// ([`Table::infer_header_rows`]). `0` when none does.
    pub header_rows: u32,
    pub widths: Vec<Option<f32>>,
    pub caption: Option<Vec<Block>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    pub height: Option<f32>,
    /// Columns that lie empty before the first cell.
    pub grid_before: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableCell {
    pub blocks: Vec<Block>,
    pub col_span: u32,
    pub row_span: u32,
    pub props: CellProps,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellProps {
    pub fill: Option<Colour>,
    /// Top, right, bottom, left.
    pub borders: Vec<Option<Border>>,
    pub valign: VAlign,
}

/// How a row is set apart from the rows below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Apart {
    Bold,
    Fill(Colour),
}

impl Table {
    /// The rows at the top that name the columns, for a table whose source
    /// marks none as a header: a first row that reads as one, and the rows
    /// under it that go on naming — the row that subdivides a band of merged
    /// cells, or another row set apart the same way. A first row reads as a
    /// header when it has merged cells, when all its words are bold or all
    /// its cells share a fill, or when it holds short labels above a row
    /// with a longer cell. `0` when it reads as data.
    pub fn infer_header_rows(&self) -> u32 {
        let Some(first) = self.rows.first() else { return 0 };
        let words = |row: &TableRow| {
            row.cells.iter().map(|cell| plain_text(&cell.blocks)).filter(|text| !text.trim().is_empty()).collect::<Vec<_>>()
        };
        let band = first.cells.iter().any(|cell| cell.col_span > 1);
        let labels = words(first);
        let longest = labels.iter().map(|text| text.chars().count()).max().unwrap_or(0);
        let longer_below = self.rows.iter().skip(1).any(|row| {
            row.cells.iter().map(|cell| plain_text(&cell.blocks)).any(|text| text.chars().count() > longest)
        });
        let short_labels = !labels.is_empty() && longest <= 20 && longer_below;
        if !(band || apart(first).is_some() || short_labels) {
            return 0;
        }
        let mut rows = 1;
        while rows < self.rows.len() && rows < 3 {
            let (above, row) = (&self.rows[rows - 1], &self.rows[rows]);
            let names = rows == 1 && band && !words(row).is_empty() && subdivides(above, row);
            let set_apart = apart(above).is_some_and(|how| apart(row) == Some(how));
            if names || set_apart {
                rows += 1;
            } else {
                break;
            }
        }
        rows as u32
    }
}

/// Whether `row` starts a cell inside a merged cell of `above`: it names
/// columns the row above only groups.
fn subdivides(above: &TableRow, row: &TableRow) -> bool {
    let spans = |table_row: &TableRow| {
        let mut col = table_row.grid_before;
        let mut out = Vec::new();
        for cell in &table_row.cells {
            out.push((col, col + cell.col_span.max(1)));
            col += cell.col_span.max(1);
        }
        out
    };
    spans(row).iter().any(|&(start, _)| {
        spans(above).iter().any(|&(from, to)| to - from > 1 && from < start && start < to)
    })
}

/// How a row is set apart: all its words bold, or all its cells on one fill.
fn apart(row: &TableRow) -> Option<Apart> {
    let cells: Vec<&TableCell> = row.cells.iter().filter(|cell| !plain_text(&cell.blocks).trim().is_empty()).collect();
    if cells.is_empty() {
        return None;
    }
    if cells.iter().all(|cell| all_bold(&cell.blocks)) {
        return Some(Apart::Bold);
    }
    let fill = cells[0].props.fill?;
    cells.iter().all(|cell| cell.props.fill == Some(fill)).then_some(Apart::Fill(fill))
}

/// The words of `blocks`, without their formatting.
pub fn plain_text(blocks: &[Block]) -> String {
    let mut out = Vec::new();
    words(blocks, &mut out);
    out.into_iter().map(|(text, _)| text).collect()
}

/// Whether every word of `blocks` is bold (`false` when there is none).
fn all_bold(blocks: &[Block]) -> bool {
    let mut out = Vec::new();
    words(blocks, &mut out);
    let spoken: Vec<_> = out.into_iter().filter(|(text, _)| !text.trim().is_empty()).collect();
    !spoken.is_empty() && spoken.iter().all(|(_, bold)| *bold)
}

/// A paragraph of plain text.
pub fn text_paragraph(ids: &mut Ids, text: &str) -> Block {
    Block::new(
        ids.next("b"),
        BlockKind::Paragraph(Paragraph { runs: vec![Inline::Text { text: text.into(), props: CharProps::default() }], props: ParaProps::default(), base: CharProps::default() }),
    )
}

/// Collects `(text, bold)` for every word, with a line break between blocks.
fn words(blocks: &[Block], out: &mut Vec<(String, bool)>) {
    for block in blocks {
        if block.decorative {
            continue;
        }
        match &block.kind {
            BlockKind::Paragraph(paragraph) => inlines(&paragraph.runs, out),
            BlockKind::Heading(heading) => inlines(&heading.runs, out),
            BlockKind::List(list) => {
                for item in &list.items {
                    words(&item.blocks, out);
                }
            }
            BlockKind::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        words(&cell.blocks, out);
                        out.push(("\t".into(), false));
                    }
                }
            }
            BlockKind::Figure(figure) => {
                out.push((figure.alt.clone(), false));
                words(&figure.caption, out);
            }
            BlockKind::Code { text, .. } | BlockKind::Math { latex: text } => out.push((text.clone(), false)),
            BlockKind::Quote { children } | BlockKind::Group { children } | BlockKind::Canvas { children } => words(children, out),
            BlockKind::Field(field) => words(&field.result, out),
            BlockKind::CommentRef(_) | BlockKind::Break { .. } | BlockKind::Rule => {}
        }
        if out.last().is_none_or(|(text, _)| !text.ends_with('\n')) {
            out.push(("\n".into(), false));
        }
    }
}

fn inlines(list: &[Inline], out: &mut Vec<(String, bool)>) {
    for inline in list {
        match inline {
            Inline::Text { text, props } => out.push((text.clone(), props.bold)),
            Inline::LineBreak => out.push(("\n".into(), false)),
            Inline::Tab => out.push(("\t".into(), false)),
            Inline::Link { runs, .. } => inlines(runs, out),
            Inline::Image { alt, .. } => out.push((alt.clone(), false)),
            Inline::Math { latex, .. } => out.push((latex.clone(), false)),
            Inline::Checkbox { checked } => out.push((if *checked { "[x] " } else { "[ ] " }.into(), false)),
            Inline::FieldStart { .. } | Inline::FieldEnd | Inline::NoteRef { .. } | Inline::Bookmark { .. } | Inline::CommentRef(_) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Border {
    pub style: String,
    pub width: f32,
    pub colour: Option<Colour>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub media: Media,
    pub resource: Option<ResourceId>,
    /// A picture the source only references by address.
    pub src: Option<String>,
    pub alt: String,
    /// How the source crops the picture: left, top, right, bottom, as
    /// fractions of its sides. The bytes are written whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f32; 4]>,
    pub caption: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Media {
    Image,
    Video,
    Audio,
    Chart(Box<Chart>),
    /// An embedded object shown through a preview picture.
    Object,
}

/// What a chart shows, as data: what an agent or a database can use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    pub kind: String,
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub points: Vec<CellValue>,
}

/// A field that stands on its own (its result is blocks). A field inside a
/// paragraph is an [`Inline::FieldStart`] … [`Inline::FieldEnd`] pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub instruction: String,
    pub result: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentRef {
    pub id: String,
    pub start: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BreakKind {
    Line,
    Page,
    Column,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Inline {
    Text {
        text: String,
        props: CharProps,
    },
    LineBreak,
    Tab,
    Link {
        target: LinkTarget,
        runs: Vec<Inline>,
    },
    Image {
        resource: Option<ResourceId>,
        src: Option<String>,
        alt: String,
    },
    /// A reference to a note of the document, by note id.
    NoteRef {
        id: String,
    },
    Bookmark {
        id: String,
    },
    /// A comment starts or ends here.
    CommentRef(CommentRef),
    Math {
        latex: String,
        /// On lines of its own (`\[ … \]`) or inside the text (`$ … $`).
        display: bool,
    },
    Checkbox {
        checked: bool,
    },
    /// A complex field opens here; what follows up to [`Inline::FieldEnd`]
    /// is its result.
    FieldStart {
        instruction: String,
    },
    FieldEnd,
}

/// Text hints, resolved: what the text looks like, not what was written
/// over the style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharProps {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub code: bool,
    pub hidden: bool,
    pub colour: Option<Colour>,
    pub background: Option<Colour>,
    pub size_pt: Option<f32>,
    pub font: Option<String>,
    pub baseline: Baseline,
}

impl Default for CharProps {
    fn default() -> Self {
        CharProps {
            bold: false,
            italic: false,
            strike: false,
            underline: false,
            code: false,
            hidden: false,
            colour: None,
            background: None,
            size_pt: None,
            font: None,
            baseline: Baseline::Normal,
        }
    }
}

impl CharProps {
    /// The hints Markdown can mark.
    pub fn marker_style(&self) -> ::anydoc::model::Style {
        ::anydoc::model::Style {
            bold: self.bold,
            italic: self.italic,
            strike: self.strike,
            code: self.code,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Baseline {
    #[default]
    Normal,
    Super,
    Sub,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkTarget {
    External(String),
    Relative(String),
    Anchor(String),
}

// ── geometry ────────────────────────────────────────────────────────────────

/// Whether a box lies whole outside the page it belongs to: nothing of it
/// shows. A box that only runs past an edge shows in part, and is inside.
pub fn outside(x: f32, y: f32, width: f32, height: f32, page: &Size) -> bool {
    page.width > 0.0 && page.height > 0.0 && (x + width <= 0.0 || y + height <= 0.0 || x >= page.width || y >= page.height)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub size: Size,
    pub rotation_deg: f32,
    /// Whether the block floats (text wraps around it) or sits in the flow.
    pub floating: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Insets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// 0xRRGGBB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colour(pub u32);

impl Colour {
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Colour((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
    }
}

// ── sheets ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetDoc {
    pub sheets: Vec<Sheet>,
}

/// One sheet. The cells come last, so that a file can be written sheet
/// by sheet and row by row without holding a sheet whole
/// (`ir::sheets`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub id: ElemId,
    pub name: String,
    pub visibility: Visibility,
    pub merged: Vec<Range>,
    pub cols: Vec<ColSpec>,
    pub rows: Vec<RowSpec>,
    pub freeze: Option<(u32, u32)>,
    /// Pictures, charts and text boxes with their frames.
    pub drawings: Vec<Block>,
    pub tables: Vec<NamedRange>,
    pub validations: Vec<Validation>,
    pub conditional_formats: Vec<ConditionalFormat>,
    pub print: PrintSetup,
    /// The non-empty cells, row-major: (row, column, cell).
    pub cells: Vec<(u32, u32, Cell)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
    VeryHidden,
}

/// One cell of a sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    /// What the cell holds. For a formula cell, the result the file saved
    /// with the formula; `Empty` when it saved none.
    pub value: CellValue,
    /// What the cell shows: its value through its number format
    /// (`2026-01-31`, `12.5%`, `¥1,234.00`, `#DIV/0!`); empty when the
    /// cell holds a formula and nothing else.
    pub shown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<Formula>,
    pub style: StyleId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hyperlink: Option<LinkTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Comment>,
}

impl Cell {
    /// A cell that shows its value as it is, without a number format: a
    /// reader that applies one sets `shown` itself.
    pub fn shown(value: CellValue) -> Cell {
        let shown = match &value {
            CellValue::Empty => String::new(),
            CellValue::Text(text) => text.clone(),
            CellValue::Number(number) | CellValue::Date(number) => number.to_string(),
            CellValue::Bool(value) => if *value { "TRUE" } else { "FALSE" }.to_string(),
            CellValue::Error(error) => error.clone(),
        };
        Cell { value, shown, formula: None, style: StyleId::default(), hyperlink: None, comment: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CellValue {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    Error(String),
    /// A date or a time, as the workbook's serial number.
    Date(f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Formula {
    /// As the formula bar shows it, without the leading `=`.
    pub text: String,
    /// The range a legacy array formula fills; the formula lives in the
    /// top-left cell.
    pub array: Option<Range>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    /// First row and column, 0-based.
    pub start: (u32, u32),
    /// Last row and column, 0-based, inclusive.
    pub end: (u32, u32),
}

impl Range {
    pub fn new(start: (u32, u32), end: (u32, u32)) -> Range {
        Range { start, end }
    }

    /// `A1`, `B3:C5`: the range as a sheet names it.
    pub fn a1(&self) -> String {
        let cell = |(row, col)| format!("{}{}", column_letters(col), row + 1);
        if self.start == self.end {
            cell(self.start)
        } else {
            format!("{}:{}", cell(self.start), cell(self.end))
        }
    }
}

/// `A`, `B`, …, `Z`, `AA`, … for a column counted from 0.
pub fn column_letters(mut col: u32) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default()
}

/// A named range: a table of a sheet (`Sheet1!A1:C5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedRange {
    pub name: String,
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColSpec {
    pub index: u32,
    pub width: Option<f32>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowSpec {
    pub index: u32,
    pub height: Option<f32>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Validation {
    pub ranges: Vec<Range>,
    pub rule: String,
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConditionalFormat {
    pub ranges: Vec<Range>,
    pub rule: String,
    pub style: Option<StyleId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PrintSetup {
    pub landscape: bool,
    pub area: Option<Range>,
    pub titles: Option<String>,
}

// ── slides ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlideDoc {
    /// The slide, in points.
    pub size: Size,
    pub slides: Vec<Slide>,
    /// The masters and their layouts, and the deck's own settings: the text
    /// a slide shows behind its own shapes, carried once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backdrops: Vec<Backdrop>,
    /// How the slide list groups the slides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<DeckSection>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    pub id: ElemId,
    /// The slide's number as the deck shows it (`first_slide_number` counted in).
    pub number: u32,
    pub name: String,
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Colour>,
    /// The slide as it renders: what an audience sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<ResourceId>,
    /// The title, as PowerPoint's outline reads it: the block whose text the
    /// Markdown heading shows. It is not repeated as a block there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<ElemId>,
    /// The shapes in natural reading order, each with its frame.
    pub blocks: Vec<Block>,
    /// Speaker notes: kept apart from what the audience sees.
    pub notes: Vec<Block>,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackdropKind {
    Master,
    Layout,
    /// Text the deck's own settings carry (the footer of Header & Footer).
    Settings,
}

/// A master, a layout, or the deck's settings: text shown behind a slide's
/// own shapes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backdrop {
    pub id: ElemId,
    pub name: String,
    pub kind: BackdropKind,
    /// The master a layout belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<ElemId>,
    pub blocks: Vec<Block>,
}

/// A group of slides in the slide list ("Section 1: 1–4").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSection {
    pub name: String,
    pub slides: Vec<ElemId>,
}

// ── shared tables ───────────────────────────────────────────────────────────

/// A picture, video or other media file. The bytes travel beside the IR,
/// never inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resource {
    pub id: ResourceId,
    /// blake3 of the bytes, in hex.
    pub hash: String,
    pub media_type: String,
    pub name: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Styles {
    /// Paragraph styles by id.
    pub paragraph: BTreeMap<String, ParaStyle>,
    /// Cell styles by id.
    pub cell: Vec<CellStyle>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParaStyle {
    pub name: String,
    pub based_on: Option<String>,
    pub next: Option<String>,
    /// Set for heading styles: the outline level, 0-based.
    pub outline_level: Option<u8>,
    pub props: ParaProps,
    pub runs: CharProps,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellStyle {
    pub number_format: Option<String>,
    pub props: CharProps,
    pub cell: CellProps,
    pub align: Align,
    /// A cell style as a grid cell sees it.
    pub valign: VAlign,
}

/// A bundle together with the bytes of its resources, by resource id.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    pub bundle: Bundle,
    pub media: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefinedName {
    pub name: String,
    pub refers_to: String,
    /// The sheet a local name belongs to.
    pub scope: Option<ElemId>,
}

/// Something the reader saw and could not carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loss {
    pub feature: String,
    pub count: u32,
    pub detail: Option<String>,
}

/// Collects losses while a reader runs, one line per feature.
#[derive(Debug, Default)]
pub struct Losses(BTreeMap<String, Loss>);

impl Losses {
    pub fn add(&mut self, feature: &str, count: u32) {
        // Nothing of a kind is nothing lost.
        if count == 0 {
            return;
        }
        let loss = self.0.entry(feature.to_string()).or_insert_with(|| {
            Loss { feature: feature.to_string(), count: 0, detail: None }
        });
        loss.count += count;
    }

    /// Notes a feature once, with a detail.
    pub fn note(&mut self, feature: &str, detail: impl Into<String>) {
        let loss = self.0.entry(feature.to_string()).or_insert_with(|| {
            Loss { feature: feature.to_string(), count: 0, detail: None }
        });
        loss.count += 1;
        if loss.detail.is_none() {
            loss.detail = Some(detail.into());
        }
    }

    pub fn into_list(self) -> Vec<Loss> {
        self.0.into_values().collect()
    }
}

/// Hands out element ids inside one document.
#[derive(Debug, Default)]
pub struct Ids(u32);

impl Ids {
    /// The next id with the given prefix: "b12", "n3".
    pub fn next(&mut self, prefix: &str) -> ElemId {
        self.0 += 1;
        format!("{prefix}{}", self.0)
    }
}

/// The media files of a document, registered by name. The same picture
/// used twice is one resource.
#[derive(Debug, Default)]
pub struct MediaTable {
    by_name: BTreeMap<String, ResourceId>,
    pub resources: Vec<Resource>,
    /// The bytes of each resource, by id: they travel beside the IR.
    pub bytes: Vec<Vec<u8>>,
}

impl MediaTable {
    /// Register `bytes` under `name`; returns the resource id.
    pub fn register(&mut self, name: &str, media_type: &str, bytes: Vec<u8>) -> ResourceId {
        if let Some(id) = self.by_name.get(name) {
            return *id;
        }
        let id = self.resources.len() as ResourceId;
        self.resources.push(Resource {
            id,
            hash: blake3::hash(&bytes).to_hex().to_string(),
            media_type: media_type.to_string(),
            name: name.to_string(),
            bytes: bytes.len(),
        });
        self.bytes.push(bytes);
        self.by_name.insert(name.to_string(), id);
        id
    }

    /// The id of a registered name.
    pub fn get(&self, name: &str) -> Option<ResourceId> {
        self.by_name.get(name).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_bundle() -> Bundle {
        let para = |id: &str, text: &str| {
            Block::new(
                id.into(),
                BlockKind::Paragraph(Paragraph {
                    runs: vec![Inline::Text { text: text.into(), props: CharProps::default() }],
                    props: ParaProps::default(),
                    base: CharProps::default(),
                }),
            )
        };
        let mut losses = Losses::default();
        losses.add("animation", 2);
        losses.add("animation", 1);
        losses.note("opaque object", "ChartEx");
        Bundle {
            source: Source {
                name: "deck.pptx".into(),
                format: "pptx".into(),
                engine: "deckcraft".into(),
                mode: "ir".into(),
            },
            ir: Ir {
                kind: Kind::Flow(vec![para("b1", "Title"), para("b2", "Body")]),
                resources: vec![],
                styles: Styles::default(),
                names: vec![],
                losses: losses.into_list(),
            },
        }
    }

    #[test]
    fn the_ir_round_trips_through_json() {
        let bundle = text_bundle();
        let json = serde_json::to_string_pretty(&bundle).unwrap();
        let back: Bundle = serde_json::from_str(&json).unwrap();
        assert_eq!(back, bundle);
    }

    #[test]
    fn a_deck_round_trips_and_says_only_what_it_has() {
        let para = |id: &str, text: &str, x: f32| {
            let mut block = Block::new(
                id.into(),
                BlockKind::Paragraph(Paragraph { runs: vec![Inline::Text { text: text.into(), props: CharProps::default() }], props: ParaProps::default(), base: CharProps::default() }),
            );
            block.frame = Some(Frame { x, y: 10.0, size: Size { width: 100.0, height: 20.0 }, rotation_deg: 0.0, floating: false });
            block.look = Some(ShapeLook { geometry: "ellipse".into(), fill: Some(Colour::rgb(1, 2, 3)), line: None });
            block
        };
        let figure = Block::new(
            "b3".into(),
            BlockKind::Figure(Figure { media: Media::Image, resource: Some(0), src: None, alt: "bands".into(), crop: Some([0.1, 0.0, 0.2, 0.0]), caption: Vec::new() }),
        );
        let slide = Slide {
            id: "s1".into(),
            number: 1,
            name: "Slide 1".into(),
            hidden: false,
            layout: Some("Title and Content".into()),
            background: Some(Colour::rgb(255, 255, 255)),
            picture: Some(1),
            title: Some("b1".into()),
            blocks: vec![para("b1", "Title", 0.0), para("b2", "Body", 0.0), figure],
            notes: vec![para("b4", "Say hello", 0.0)],
            comments: Vec::new(),
        };
        let bare = Slide {
            id: "s2".into(),
            number: 2,
            name: "Slide 2".into(),
            hidden: true,
            layout: None,
            background: None,
            picture: None,
            title: None,
            blocks: Vec::new(),
            notes: Vec::new(),
            comments: Vec::new(),
        };
        let bundle = Bundle {
            source: Source { name: "deck.pptx".into(), format: "pptx".into(), engine: "deckcraft".into(), mode: "ir".into() },
            ir: Ir {
                kind: Kind::Slides(SlideDoc {
                    size: Size { width: 960.0, height: 540.0 },
                    slides: vec![slide, bare],
                    backdrops: vec![Backdrop { id: "m1".into(), name: "Office".into(), kind: BackdropKind::Master, of: None, blocks: vec![para("b5", "Footer text", 0.0)] }],
                    sections: vec![DeckSection { name: "Part one".into(), slides: vec!["s1".into(), "s2".into()] }],
                }),
                resources: vec![Resource { id: 0, hash: "00".into(), media_type: "image/png".into(), name: "image1.png".into(), bytes: 74 }],
                styles: Styles::default(),
                names: vec![],
                losses: Vec::new(),
            },
        };
        let json = serde_json::to_string_pretty(&bundle).unwrap();
        let back: Bundle = serde_json::from_str(&json).unwrap();
        assert_eq!(back, bundle);
        // What a slide has is said; what it has not is not in the file at all.
        let json: serde_json::Value = serde_json::from_str(&json).unwrap();
        let (first, second) = (&json["ir"]["kind"]["Slides"]["slides"][0], &json["ir"]["kind"]["Slides"]["slides"][1]);
        assert_eq!((first["picture"].as_u64(), first["title"].as_str(), first["number"].as_u64()), (Some(1), Some("b1"), Some(1)));
        assert_eq!((second.get("picture"), second.get("title"), second.get("layout"), second["hidden"].as_bool()), (None, None, None, Some(true)));
        assert_eq!(first["blocks"][0]["look"]["geometry"], "ellipse");
        assert_eq!(first["blocks"][2]["kind"]["crop"], serde_json::json!([0.1, 0.0, 0.2, 0.0]));
        assert!(first["blocks"][2].get("look").is_none(), "the picture has no look of its own");
        assert_eq!(json["ir"]["kind"]["Slides"]["backdrops"][0]["kind"], "Master");
        assert_eq!(json["ir"]["kind"]["Slides"]["sections"][0]["slides"], serde_json::json!(["s1", "s2"]));
        // A deck with none of these does not carry empty lists.
        let bare = Bundle { ir: Ir { kind: Kind::Slides(SlideDoc { size: Size { width: 1.0, height: 1.0 }, slides: Vec::new(), backdrops: Vec::new(), sections: Vec::new() }), ..bundle.ir.clone() }, ..bundle.clone() };
        let text = serde_json::to_string(&bare).unwrap();
        assert!(!text.contains("backdrops") && !text.contains("sections"), "{text}");
    }

    #[test]
    fn the_ir_sits_in_a_json_field_next_to_its_source() {
        let json = serde_json::to_value(text_bundle()).unwrap();
        assert!(json["source"]["format"].is_string());
        assert!(json["ir"]["kind"].is_object());
        // A tagged variant carries its tag inside the content:
        // {"kind": "Paragraph", "runs": [{"kind": "Text", "text": "Title", …}]}
        let block = &json["ir"]["kind"]["Flow"][0];
        let paragraph = &block["kind"];
        assert_eq!(paragraph["kind"], "paragraph");
        assert_eq!(paragraph["runs"][0]["kind"], "text");
        assert_eq!(paragraph["runs"][0]["text"], "Title");
        assert_eq!(json["ir"]["losses"][0]["count"], 3);
        assert!(json["ir"]["losses"][0]["detail"].is_null());
        assert_eq!(json["ir"]["losses"][1]["detail"], "ChartEx");
    }

    #[test]
    fn ids_are_unique_and_prefixed() {
        let mut ids = Ids::default();
        assert_eq!(ids.next("b"), "b1");
        assert_eq!(ids.next("b"), "b2");
        assert_eq!(ids.next("n"), "n3");
    }

    #[test]
    fn media_are_registered_by_content() {
        let mut media = MediaTable::default();
        let a = media.register("image1.png", "image/png", b"same bytes".to_vec());
        let b = media.register("image2.png", "image/png", b"other".to_vec());
        assert_eq!(media.register("image1.png", "image/png", b"same bytes".to_vec()), a);
        assert_ne!(a, b);
        assert_eq!(media.resources.len(), 2);
        assert_eq!(media.bytes.len(), 2);
        assert_eq!(media.bytes[1], b"other");
        assert_eq!(media.resources[0].hash, blake3::hash(b"same bytes").to_hex().to_string());
        assert_eq!(media.resources[0].bytes, 10);
    }

    // ── tables ──────────────────────────────────────────────────────────────

    fn cell(text: &str, col_span: u32, bold: bool) -> TableCell {
        let runs = vec![Inline::Text { text: text.into(), props: CharProps { bold, ..CharProps::default() } }];
        let blocks = if text.is_empty() {
            Vec::new()
        } else {
            vec![Block::new("b".into(), BlockKind::Paragraph(Paragraph { runs, props: ParaProps::default(), base: CharProps::default() }))]
        };
        TableCell { blocks, col_span, row_span: 1, props: CellProps { fill: None, borders: Vec::new(), valign: VAlign::Top } }
    }

    fn table(rows: Vec<Vec<TableCell>>) -> Table {
        let cols = rows.iter().map(|row| row.iter().map(|cell| cell.col_span).sum::<u32>()).max().unwrap_or(0);
        Table {
            rows: rows.into_iter().map(|cells| TableRow { cells, height: None, grid_before: 0 }).collect(),
            col_count: cols,
            header_rows: 0,
            widths: Vec::new(),
            caption: None,
        }
    }

    #[test]
    fn a_band_over_the_row_of_names_is_a_two_row_header() {
        let t = table(vec![
            vec![cell("Region", 2, false), cell("Product", 3, false), cell("Total", 1, false)],
            vec![
                cell("North", 1, false), cell("South", 1, false), cell("Widgets", 1, false), cell("Notes", 1, false), cell("Gadgets", 1, false), cell("", 1, false),
            ],
            vec![cell("Q1", 1, false), cell("Q2", 1, false), cell("log", 1, false), cell("", 1, false), cell("", 1, false), cell("4", 1, false)],
        ]);
        assert_eq!(t.infer_header_rows(), 2);
    }

    #[test]
    fn a_band_counts_the_row_under_it_unless_that_row_splits_it_the_same_way() {
        // A title band over a row of three cells: the row under it names the columns.
        let named = table(vec![vec![cell("2024 年", 3, false)], vec![cell("一月", 1, false), cell("二月", 1, false), cell("三月", 1, false)]]);
        assert_eq!(named.infer_header_rows(), 2);
        // Two bands split alike: the row below is data.
        let alike = table(vec![vec![cell("进账", 2, false), cell("出账", 1, false)], vec![cell("a", 2, false), cell("b", 1, false)]]);
        assert_eq!(alike.infer_header_rows(), 1);
        assert_eq!(table(vec![vec![cell("合计", 3, false)]]).infer_header_rows(), 1);
    }

    #[test]
    fn a_row_set_apart_by_bold_names_the_columns() {
        let one = table(vec![vec![cell("Name", 1, true), cell("Value", 1, true)], vec![cell("a", 1, false), cell("1", 1, false)]]);
        assert_eq!(one.infer_header_rows(), 1);
        let two = table(vec![
            vec![cell("Domain", 1, true), cell("Seed", 1, true)],
            vec![cell("Before", 1, true), cell("After", 1, true)],
            vec![cell("1.50", 1, false), cell("2.75", 1, false)],
        ]);
        assert_eq!(two.infer_header_rows(), 2);
    }

    #[test]
    fn short_labels_above_a_longer_cell_are_a_header_and_data_is_not() {
        let labels = table(vec![
            vec![cell("Level", 1, false), cell("Meaning", 1, false)],
            vec![cell("High", 1, false), cell("A failure at this level stops all work for the day and costs more than the yearly budget.", 1, false)],
        ]);
        assert_eq!(labels.infer_header_rows(), 1);
        let codes = table(vec![
            vec![cell("1040", 1, false), cell("Apples", 1, false)],
            vec![cell("1050", 1, false), cell("Pears", 1, false)],
        ]);
        assert_eq!(codes.infer_header_rows(), 0);
        let form = table(vec![
            vec![cell("项目背景", 1, false), cell("本项目旨在说明表格表头如何判定的一段较长的说明文字。", 1, false)],
            vec![cell("负责人", 1, false), cell("张三", 1, false)],
        ]);
        assert_eq!(form.infer_header_rows(), 0);
    }

    #[test]
    fn plain_text_walks_lines_lists_and_tables() {
        let run = |text: &str| Inline::Text { text: text.into(), props: CharProps::default() };
        let paragraph = |runs: Vec<Inline>| {
            Block::new("b".into(), BlockKind::Paragraph(Paragraph { runs, props: ParaProps::default(), base: CharProps::default() }))
        };
        let item = |text: &str| ListItem { blocks: vec![paragraph(vec![run(text)])], marker_label: None };
        let list = Block::new(
            "b".into(),
            BlockKind::List(List { ordered: false, start: 1, marker: Some(Marker::Bullet), items: vec![item("one"), item("two")] }),
        );
        let blocks = vec![
            paragraph(vec![
                run("A "),
                Inline::Link { target: LinkTarget::External("https://x".into()), runs: vec![run("link")] },
                Inline::LineBreak,
                run("next line"),
            ]),
            list,
            Block::new("b".into(), BlockKind::Table(table(vec![vec![cell("x", 1, false), cell("y", 1, false)]]))),
        ];
        assert_eq!(plain_text(&blocks), "A link\nnext line\none\ntwo\nx\n\ty\n\t\n");
        // Whitespace is a caller's to trim; a bookmark is not text.
        assert_eq!(plain_text(&[paragraph(vec![run("  "), Inline::Bookmark { id: "b1".into() }])]), "  \n");
    }
}

