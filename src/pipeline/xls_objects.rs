//! What gridcraft's Excel 97-2003 import leaves behind, put on its workbook.
//!
//! gridcraft reads an `.xls` through `craft-xls` and maps the result onto
//! its own model. `craft-xls` reads cell comments, pictures with their
//! anchors, conditional formats and the autofilter's range; the adapter
//! passes none of them on, although the model has a field for each and the
//! XLSX writer writes each. Neither layer reads hyperlinks or frozen panes.
//! That is a defect of the adapter (its `.xlsx` reader fills the same
//! fields). Until it is fixed there, [`graft`] reads the file a second time
//! with `craft-xls` for the first four and walks the Workbook stream for
//! the last two ([MS-XLS] §2.4.140 `HLink`, §2.4.346 `Window2`, §2.4.189
//! `Pane`). When the adapter maps them, this module goes.
//!
//! Charts are read by no layer; the workbook's note says so.

use std::sync::Arc;

use craft_xls as x;
use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::{
    Anchor, AnchorMode, AutoFilter, BorderLine, BorderStyle, CfOperator, CfRule, Color, Comment, CondFormat, Fill, Hyperlink, Image, NumFmt,
    PatternType, Sheet, Style, Underline, Workbook,
};

use super::xls_page_setup::{record, sheet_starts, u16_at};

const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;
const WINDOW2: u16 = 0x023E;
const PANE: u16 = 0x0041;
const HLINK: u16 = 0x01B8;

/// A link over a range is set on each of its cells, up to this many.
const MAX_LINK_CELLS: u32 = 4096;
const MAX_LINKS: usize = 65_536;

/// What was put on the workbook, and what was seen and could not be.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grafted {
    pub comments: usize,
    pub pictures: usize,
    pub hyperlinks: usize,
    pub cond_formats: usize,
    pub autofilters: usize,
    pub frozen: usize,
}

impl Grafted {
    /// ", 3 comments, 2 pictures": only what the workbook has.
    pub fn describe(&self) -> String {
        let mut out = String::new();
        for (n, one, many) in [
            (self.comments, "comment", "comments"),
            (self.pictures, "picture", "pictures"),
            (self.hyperlinks, "hyperlink", "hyperlinks"),
            (self.cond_formats, "conditional format", "conditional formats"),
            (self.autofilters, "autofilter", "autofilters"),
            (self.frozen, "sheet with frozen panes", "sheets with frozen panes"),
        ] {
            if n > 0 {
                out.push_str(&format!(", {n} {}", if n == 1 { one } else { many }));
            }
        }
        out
    }
}

fn cell(c: x::CellRef) -> CellRef {
    CellRef::new(c.row, c.col)
}

fn range(r: x::Range) -> RangeRef {
    RangeRef::new(cell(r.first), cell(r.last))
}

fn color(c: x::Color) -> Color {
    match c {
        x::Color::Rgb(rgb) => Color::Rgb(rgb),
        _ => Color::Auto,
    }
}

#[allow(unreachable_patterns)]
fn border(line: x::BorderLine) -> BorderLine {
    use x::BorderStyle as B;
    let style = match line.style {
        B::None => BorderStyle::None,
        B::Thin => BorderStyle::Thin,
        B::Medium => BorderStyle::Medium,
        B::Dashed => BorderStyle::Dashed,
        B::Dotted => BorderStyle::Dotted,
        B::Thick => BorderStyle::Thick,
        B::Double => BorderStyle::Double,
        B::Hair => BorderStyle::Hair,
        B::MediumDashed => BorderStyle::MediumDashed,
        B::DashDot => BorderStyle::DashDot,
        B::MediumDashDot => BorderStyle::MediumDashDot,
        B::DashDotDot => BorderStyle::DashDotDot,
        B::MediumDashDotDot => BorderStyle::MediumDashDotDot,
        B::SlantDashDot => BorderStyle::SlantDashDot,
        _ => BorderStyle::Thin,
    };
    BorderLine { style, color: color(line.color) }
}

#[allow(unreachable_patterns)]
fn pattern(p: x::Pattern) -> PatternType {
    use x::Pattern as P;
    match p {
        P::None => PatternType::None,
        P::Solid => PatternType::Solid,
        P::Gray50 => PatternType::Gray50,
        P::Gray75 => PatternType::Gray75,
        P::Gray25 => PatternType::Gray25,
        P::DarkHorizontal => PatternType::DarkHorizontal,
        P::DarkVertical => PatternType::DarkVertical,
        P::DarkDown => PatternType::DarkDown,
        P::DarkUp => PatternType::DarkUp,
        P::DarkGrid => PatternType::DarkGrid,
        P::DarkTrellis => PatternType::DarkTrellis,
        P::LightHorizontal => PatternType::LightHorizontal,
        P::LightVertical => PatternType::LightVertical,
        P::LightDown => PatternType::LightDown,
        P::LightUp => PatternType::LightUp,
        P::LightGrid => PatternType::LightGrid,
        P::LightTrellis => PatternType::LightTrellis,
        P::Gray125 => PatternType::Gray125,
        P::Gray0625 => PatternType::Gray0625,
        _ => PatternType::Solid,
    }
}

/// The differential style of a conditional format: only what the rule
/// changes is set, the rest is the default a differential format leaves
/// unsaid.
#[allow(unreachable_patterns)]
fn dxf(f: &x::DifferentialFormat) -> Style {
    let mut style = Style::default();
    if let Some(bold) = f.bold {
        style.font.bold = bold;
        style.dxf_stated.bold = true;
    }
    if let Some(italic) = f.italic {
        style.font.italic = italic;
        style.dxf_stated.italic = true;
    }
    if let Some(strike) = f.strike {
        style.font.strike = strike;
        style.dxf_stated.strike = true;
    }
    if let Some(underline) = f.underline {
        style.font.underline = match underline {
            x::Underline::None => Underline::None,
            x::Underline::Double => Underline::Double,
            x::Underline::SingleAccounting => Underline::SingleAccounting,
            x::Underline::DoubleAccounting => Underline::DoubleAccounting,
            _ => Underline::Single,
        };
        style.dxf_stated.underline = true;
    }
    if let Some(c) = f.font_color {
        style.font.color = color(c);
    }
    if let Some(code) = &f.number_format {
        style.num_fmt = NumFmt::new(code);
    }
    if let Some(fill) = f.fill {
        // A fill that names a colour and no pattern is a solid one: that is
        // how the format's dialog writes "this colour".
        let named = fill.pattern.map(pattern).unwrap_or(PatternType::Solid);
        style.fill = Fill { pattern: named, fg: fill.fg.map(color).unwrap_or(Color::Auto), bg: fill.bg.map(color).unwrap_or(Color::Auto) };
        // In a solid differential fill the colour shown is the background
        // one (ECMA-376 §18.8.20, as Excel writes its own).
        if named == PatternType::Solid && fill.fg.is_none() && fill.bg.is_some() {
            style.fill.fg = style.fill.bg;
        }
    }
    for (slot, line) in
        [(&mut style.borders.left, f.left), (&mut style.borders.right, f.right), (&mut style.borders.top, f.top), (&mut style.borders.bottom, f.bottom)]
    {
        if let Some(line) = line {
            *slot = border(line);
        }
    }
    style
}

fn cond_format(cf: &x::ConditionalFormat, priority: u32) -> CondFormat {
    let style = Box::new(dxf(&cf.format));
    let rule = match &cf.rule {
        x::ConditionRule::CellIs { operator, formula1, formula2 } => CfRule::CellIs {
            op: match operator {
                x::Operator::Between => CfOperator::Between,
                x::Operator::NotBetween => CfOperator::NotBetween,
                x::Operator::Equal => CfOperator::Equal,
                x::Operator::NotEqual => CfOperator::NotEqual,
                x::Operator::Greater => CfOperator::Greater,
                x::Operator::Less => CfOperator::Less,
                x::Operator::GreaterOrEqual => CfOperator::GreaterOrEqual,
                x::Operator::LessOrEqual => CfOperator::LessOrEqual,
            },
            a: formula1.clone(),
            b: formula2.clone(),
            style,
        },
        x::ConditionRule::Expression { formula } => CfRule::Expression { formula: formula.clone(), style },
    };
    CondFormat { ranges: cf.ranges.iter().map(|r| range(*r)).collect(), rule, priority, stop_if_true: true }
}

/// Where a picture sits, from the cell corners of its client anchor: `dx`
/// in 1/1024 of the column, `dy` in 1/256 of the row.
fn anchor(sheet: &Sheet, a: x::ClientAnchor) -> Anchor {
    let (c1, r1, c2, r2) = (u32::from(a.col1), u32::from(a.row1), u32::from(a.col2), u32::from(a.row2));
    let dx = sheet.col_width(c1) * f32::from(a.dx1.min(1024)) / 1024.0;
    let dy = sheet.row_height(r1) * f32::from(a.dy1.min(256)) / 256.0;
    let x1 = sheet.col_left(c1) + f64::from(dx);
    let y1 = sheet.row_top(r1) + f64::from(dy);
    let x2 = sheet.col_left(c2) + f64::from(sheet.col_width(c2) * f32::from(a.dx2.min(1024)) / 1024.0);
    let y2 = sheet.row_top(r2) + f64::from(sheet.row_height(r2) * f32::from(a.dy2.min(256)) / 256.0);
    Anchor { cell: CellRef::new(r1, c1), dx, dy, width: (x2 - x1).max(1.0) as f32, height: (y2 - y1).max(1.0) as f32, mode: AnchorMode::MoveAndSize }
}

fn graft_sheet(sheet: &mut Sheet, from: &x::Sheet, next_image: &mut u32, done: &mut Grafted) {
    for note in &from.notes {
        // A note without its text object is an empty box: nothing to keep.
        if note.text.is_empty() {
            continue;
        }
        sheet.comments.insert(
            cell(note.cell),
            Comment {
                author: note.author.clone(),
                text: note.text.clone(),
                replies: Vec::new(),
                threaded: false,
                resolved: false,
                visible: note.visible,
                dates: Vec::new(),
                note_box: None,
            },
        );
        done.comments += 1;
    }
    for picture in &from.pictures {
        if picture.data.is_empty() {
            continue;
        }
        *next_image += 1;
        sheet.images.push(Image {
            id: *next_image,
            anchor: anchor(sheet, picture.anchor),
            data: Arc::clone(&picture.data),
            mime: picture.mime.to_string(),
            alt: String::new(),
        });
        done.pictures += 1;
    }
    for cf in &from.conditional_formats {
        if cf.ranges.is_empty() {
            continue;
        }
        let priority = sheet.cond_formats.len() as u32 + 1;
        sheet.cond_formats.push(cond_format(cf, priority));
        done.cond_formats += 1;
    }
    if let Some(r) = from.autofilter {
        if sheet.autofilter.is_none() {
            sheet.autofilter = Some(AutoFilter { range: range(r), criteria: Vec::new() });
            done.autofilters += 1;
        }
    }
}

/// A whole column or row of the workbook as its own grid has it: 65,536
/// rows, 256 columns. gridcraft widens `K1:K65536` to the whole column of
/// the larger grid and writes a rule's range as `K:K`, which openpyxl
/// refuses to read; the range the file states is written instead.
fn in_xls_grid(mut r: RangeRef) -> RangeRef {
    if r.start.row == 0 && r.end.row == gridcraft_core::MAX_ROWS - 1 {
        r.end.row = 65_535;
    }
    if r.start.col == 0 && r.end.col == gridcraft_core::MAX_COLS - 1 {
        r.end.col = 255;
    }
    r
}

// ---------------------------------------------------------------- the stream

fn u32_at(body: &[u8], at: usize) -> Option<u32> {
    body.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// UTF-16 text of `units` code units at `at`, up to its first NUL.
fn utf16(body: &[u8], at: usize, units: usize) -> Option<String> {
    let bytes = body.get(at..at.checked_add(units.checked_mul(2)?)?)?;
    let text: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|u| *u != 0).collect();
    Some(String::from_utf16_lossy(&text))
}

/// A HyperlinkString ([MS-OSHARED] §2.3.7.9): a count of characters, then
/// the characters. Gives the text and the offset after it.
fn hyperlink_string(body: &[u8], at: usize) -> Option<(String, usize)> {
    let chars = u32_at(body, at)? as usize;
    let text = utf16(body, at + 4, chars)?;
    Some((text, at + 4 + chars * 2))
}

const URL_MONIKER: [u8; 16] = [0xE0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B];
const FILE_MONIKER: [u8; 16] = [0x03, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];

/// One link: the range it covers and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub first: (u32, u32),
    pub last: (u32, u32),
    pub target: String,
    pub external: bool,
}

/// An HLink record ([MS-XLS] §2.4.140): a range and a Hyperlink Object
/// ([MS-OSHARED] §2.3.7.1). `None` for a moniker that is neither a URL nor
/// a file, and for a record cut short.
pub(crate) fn hlink(body: &[u8]) -> Option<Link> {
    let first = (u32::from(u16_at(body, 0)?), u32::from(u16_at(body, 4)?));
    let last = (u32::from(u16_at(body, 2)?), u32::from(u16_at(body, 6)?));
    // the range, the object's class id, its version
    let flags = u32_at(body, 28)?;
    let mut at = 32;
    let (has_moniker, has_location, has_display, has_frame, moniker_as_string) =
        (flags & 0x01 != 0, flags & 0x08 != 0, flags & 0x10 != 0, flags & 0x80 != 0, flags & 0x100 != 0);
    if has_display {
        at = hyperlink_string(body, at)?.1;
    }
    if has_frame {
        at = hyperlink_string(body, at)?.1;
    }
    let mut address = None;
    if has_moniker && moniker_as_string {
        let (text, next) = hyperlink_string(body, at)?;
        address = Some(text);
        at = next;
    } else if has_moniker {
        let class = body.get(at..at + 16)?;
        at += 16;
        if class == URL_MONIKER {
            let bytes = u32_at(body, at)? as usize;
            address = Some(utf16(body, at + 4, bytes / 2)?);
            at += 4 + bytes;
        } else if class == FILE_MONIKER {
            let up = usize::from(u16_at(body, at)?);
            let ansi_len = u32_at(body, at + 2)? as usize;
            let ansi = body.get(at + 6..(at + 6).checked_add(ansi_len)?)?;
            let mut path: String = ansi.iter().take_while(|b| **b != 0).map(|b| char::from(*b)).collect();
            // end of the server part, the version, 20 reserved bytes
            at += 6 + ansi_len + 24;
            let unicode_size = u32_at(body, at)? as usize;
            at += 4;
            if unicode_size > 0 {
                let bytes = u32_at(body, at)? as usize;
                path = utf16(body, at + 6, bytes / 2)?;
                at += unicode_size;
            }
            address = Some(format!("{}{}", "../".repeat(up.min(32)), path.replace('\\', "/")));
        } else {
            return None;
        }
    }
    let location = if has_location { hyperlink_string(body, at).map(|(text, _)| text).filter(|text| !text.is_empty()) } else { None };
    let (target, external) = match (address, location) {
        (Some(address), Some(location)) => (format!("{address}#{location}"), true),
        (Some(address), None) => (address, true),
        (None, Some(location)) => (location, false),
        (None, None) => return None,
    };
    (!target.is_empty()).then_some(Link { first, last, target, external })
}

/// What the records of one sheet say of its frozen panes and links.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SheetExtras {
    pub name: String,
    /// Frozen rows and columns.
    pub freeze: Option<(u32, u32)>,
    pub links: Vec<Link>,
}

pub(crate) fn sheet_extras(workbook: &[u8]) -> Vec<SheetExtras> {
    sheet_starts(workbook)
        .into_iter()
        .map(|(name, start)| {
            let mut extras = SheetExtras { name, ..Default::default() };
            let (mut frozen, mut pane) = (false, None);
            let (mut depth, mut at) = (0usize, start);
            while let Some((kind, body, next)) = record(workbook, at) {
                at = next;
                match kind {
                    BOF => depth += 1,
                    EOF => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    _ if depth != 1 => {}
                    // fFrozen: the panes are frozen, not split
                    WINDOW2 => frozen = u16_at(body, 0).is_some_and(|flags| flags & 0x0008 != 0),
                    // of frozen panes: columns to the left, rows above
                    PANE => pane = u16_at(body, 0).zip(u16_at(body, 2)),
                    HLINK if extras.links.len() < MAX_LINKS => extras.links.extend(hlink(body)),
                    _ => {}
                }
            }
            if let (true, Some((cols, rows))) = (frozen, pane) {
                if cols > 0 || rows > 0 {
                    extras.freeze = Some((u32::from(rows), u32::from(cols)));
                }
            }
            extras
        })
        .collect()
}

/// Put on `book` — as gridcraft read it from `bytes`, an Excel 97-2003 file
/// whose Workbook stream is `stream` — the comments, pictures, conditional
/// formats, autofilter, frozen panes and hyperlinks of each sheet.
pub fn graft(book: &mut Workbook, bytes: &[u8], stream: Option<&[u8]>) -> Grafted {
    let mut done = Grafted::default();
    if let Ok(read) = x::read(bytes) {
        // gridcraft made one sheet for each sheet of this reader, in order.
        let same = read.workbook.sheets.len() == book.sheets.len();
        let mut next_image = 0u32;
        for (i, sheet) in book.sheets.iter_mut().enumerate() {
            let from = if same { read.workbook.sheets.get(i) } else { read.workbook.sheets.iter().find(|s| s.name == sheet.name) };
            let Some(from) = from.filter(|from| from.name == sheet.name) else { continue };
            if from.notes.is_empty() && from.pictures.is_empty() && from.conditional_formats.is_empty() && from.autofilter.is_none() {
                continue;
            }
            graft_sheet(Arc::make_mut(sheet), from, &mut next_image, &mut done);
        }
    }
    for sheet in book.sheets.iter_mut() {
        if sheet.validations.iter().flat_map(|v| &v.ranges).any(|r| in_xls_grid(*r) != *r) {
            for validation in &mut Arc::make_mut(sheet).validations {
                for r in &mut validation.ranges {
                    *r = in_xls_grid(*r);
                }
            }
        }
    }
    for extras in stream.map(sheet_extras).unwrap_or_default() {
        if extras.freeze.is_none() && extras.links.is_empty() {
            continue;
        }
        let Some(sheet) = book.sheets.iter_mut().find(|sheet| sheet.name == extras.name) else { continue };
        let sheet = Arc::make_mut(sheet);
        if let Some(freeze) = extras.freeze {
            sheet.freeze = Some(freeze);
            done.frozen += 1;
        }
        for link in extras.links {
            let mut cells = 0;
            'range: for row in link.first.0..=link.last.0.max(link.first.0) {
                for col in link.first.1..=link.last.1.max(link.first.1) {
                    if cells >= MAX_LINK_CELLS {
                        break 'range;
                    }
                    cells += 1;
                    sheet.hyperlinks.insert(CellRef::new(row, col), Hyperlink { target: link.target.clone(), tooltip: None, external: link.external });
                }
            }
            done.hyperlinks += 1;
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hyperlink_string_bytes(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut out = (units.len() as u32).to_le_bytes().to_vec();
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        out
    }

    fn hlink_head(rows: (u16, u16), cols: (u16, u16), flags: u32) -> Vec<u8> {
        let mut body = Vec::new();
        for v in [rows.0, rows.1, cols.0, cols.1] {
            body.extend(v.to_le_bytes());
        }
        body.extend([0u8; 16]);
        body.extend(2u32.to_le_bytes());
        body.extend(flags.to_le_bytes());
        body
    }

    #[test]
    fn a_url_link_is_read_with_its_range() {
        let mut body = hlink_head((2, 3), (1, 1), 0x01 | 0x02 | 0x10);
        body.extend(hyperlink_string_bytes("shown"));
        body.extend(URL_MONIKER);
        let url: Vec<u8> = "https://example.org/a".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        body.extend((url.len() as u32).to_le_bytes());
        body.extend(url);
        let link = hlink(&body).expect("a link");
        assert_eq!(link, Link { first: (2, 1), last: (3, 1), target: "https://example.org/a".into(), external: true });
    }

    #[test]
    fn a_link_to_a_place_in_the_workbook_is_not_external() {
        let mut body = hlink_head((0, 0), (0, 0), 0x08);
        body.extend(hyperlink_string_bytes("Sheet2!A1"));
        let link = hlink(&body).expect("a link");
        assert_eq!((link.target.as_str(), link.external), ("Sheet2!A1", false));
    }

    #[test]
    fn a_file_link_keeps_its_path_and_the_place_in_it() {
        let mut body = hlink_head((0, 0), (0, 0), 0x01 | 0x08);
        body.extend(FILE_MONIKER);
        body.extend(1u16.to_le_bytes());
        body.extend(9u32.to_le_bytes());
        body.extend(b"dir\\b.xls\0".iter().take(9));
        body.extend([0u8; 24]);
        body.extend(0u32.to_le_bytes());
        body.extend(hyperlink_string_bytes("Data!B2"));
        let link = hlink(&body).expect("a link");
        assert_eq!((link.target.as_str(), link.external), ("../dir/b.xls#Data!B2", true));
    }

    #[test]
    fn a_link_cut_short_is_no_link() {
        let mut body = hlink_head((0, 0), (0, 0), 0x01);
        body.extend(URL_MONIKER);
        body.extend(400u32.to_le_bytes());
        body.extend([b'h', 0]);
        assert_eq!(hlink(&body), None);
        assert_eq!(hlink(&[0u8; 10]), None);
    }

    #[test]
    fn a_differential_fill_with_one_colour_is_solid() {
        let format = x::DifferentialFormat {
            bold: Some(true),
            fill: Some(x::DxfFill { pattern: None, fg: None, bg: Some(x::Color::Rgb(0xFFC7CE)) }),
            ..Default::default()
        };
        let style = dxf(&format);
        assert!(style.font.bold && style.dxf_stated.bold);
        assert_eq!(style.fill.pattern, PatternType::Solid);
        assert_eq!(style.fill.fg, Color::Rgb(0xFFC7CE));
    }
}
