//! LOCAL CHANGE (xxun S07). The data of embedded objects ([MS-PPT] §2.10.27–2.10.34): a chart in
//! a `.ppt` is an OLE object, a picture of the chart on the slide and, in the object's own
//! storage, the numbers it was drawn from. The presentation keeps the picture; this module reads
//! the numbers.
//!
//! The storage is a compound file inside the `PowerPoint Document` stream (`ExOleObjStg`,
//! deflated when the record's instance is 1). Two kinds hold a table:
//!
//! - Microsoft Graph (`MSGraph.Chart.8`): a `Workbook` stream whose first part is the chart's
//!   datasheet, cells in the short record forms `Number` (0x0003: row, column, three attribute
//!   bytes, an IEEE double) and `Label` (0x0004: row, column, three attribute bytes, a character
//!   count in one byte, a flags byte, then one byte or — flag 1 — two bytes a character). Row 0 names the
//!   categories and column 0 the series, when the series are in rows, which is Graph's default.
//!   The chart's kind is the first chart-group record of the part that follows (`Bar` 0x1017,
//!   `Line` 0x1018, `Pie` 0x1019, `Area` 0x101A, `Scatter` 0x101B, `Radar` 0x103E).
//! - Excel (`Excel.Sheet.8`, `Excel.Chart.8`): a whole workbook. It is handed on as it is, for a
//!   workbook reader.

use deckcraft_model::ShapeId;

use crate::cfb::{self, u16_at};
use crate::doc::{self, Doc, rt};
use crate::record::Rec;

/// Storages inflated at most, each and together; rows, columns and cells of one datasheet.
const MAX_STORAGE: usize = 64 << 20;
const MAX_STORAGES: usize = 512 << 20;
const MAX_ROWS: usize = 4096;
const MAX_COLS: usize = 256;
const MAX_CELLS: usize = 200_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum DataCell {
    #[default]
    Empty,
    Number(f64),
    Text(String),
}

/// An embedded object that holds data, and the shape that shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Embedded {
    pub shape: ShapeId,
    /// The class of the object (`MSGraph.Chart.8`, `Excel.Sheet.8`).
    pub prog_id: String,
    /// The kind of a Microsoft Graph chart, when its records say: `Bar`, `Line`, `Pie`, `Area`,
    /// `Scatter`, `Radar`, `Surface`.
    pub chart: Option<&'static str>,
    /// A Microsoft Graph datasheet, row by row; empty for every other object.
    pub rows: Vec<Vec<DataCell>>,
    /// The object's `Workbook` stream when it is not a datasheet: an Excel workbook.
    pub workbook: Option<Vec<u8>>,
}

/// The compound file of an embedded object.
fn storage(d: &Doc, persist: u32, budget: &mut usize) -> Option<Vec<u8>> {
    let rec = d.persist.get(&persist).and_then(|&at| Rec::at(d.stream, at)).filter(|r| r.kind == rt::EX_OLE_OBJ_STG)?;
    if rec.instance != 1 {
        return (rec.data.len() <= *budget).then(|| rec.data.to_vec());
    }
    // Deflated: the size it inflates to, then a zlib stream.
    let size = usize::try_from(rec.u32(0)?).ok()?;
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(rec.data.get(4..)?, size.min(MAX_STORAGE).min(*budget)).ok()?;
    *budget = budget.saturating_sub(out.len());
    Some(out)
}

/// The cells of a Microsoft Graph datasheet and the chart's kind, from its `Workbook` stream.
/// No cell: `None` (the stream is another application's).
pub(crate) fn datasheet(stream: &[u8]) -> Option<(Vec<Vec<DataCell>>, Option<&'static str>)> {
    let mut rows: Vec<Vec<DataCell>> = Vec::new();
    let (mut cells, mut kind, mut at) = (0usize, None, 0usize);
    while let (Some(id), Some(len)) = (u16_at(stream, at), u16_at(stream, at + 2)) {
        let Some(body) = stream.get(at + 4..at + 4 + usize::from(len)) else { break };
        at += 4 + usize::from(len);
        let cell = match id {
            0x0003 => body.get(7..15).and_then(|b| <[u8; 8]>::try_from(b).ok()).map(|b| DataCell::Number(f64::from_le_bytes(b))),
            0x0004 => (|| {
                let count = usize::from(*body.get(7)?);
                let text = body.get(9..)?;
                Some(DataCell::Text(if body.get(8)? & 1 != 0 {
                    let units: Vec<u16> = text.as_chunks::<2>().0.iter().take(count).map(|c| u16::from_le_bytes(*c)).collect();
                    String::from_utf16_lossy(&units)
                } else {
                    text.iter().take(count).map(|&b| char::from(b)).collect()
                }))
            })(),
            0x1017..=0x101B | 0x103E | 0x103F => {
                kind = kind.or(Some(match id {
                    0x1017 => "Bar",
                    0x1018 => "Line",
                    0x1019 => "Pie",
                    0x101A => "Area",
                    0x101B => "Scatter",
                    0x103E => "Radar",
                    _ => "Surface",
                }));
                None
            }
            _ => None,
        };
        let Some(cell) = cell else { continue };
        let (Some(row), Some(col)) = (u16_at(body, 0).map(usize::from), u16_at(body, 2).map(usize::from)) else { continue };
        if row >= MAX_ROWS || col >= MAX_COLS || cells >= MAX_CELLS {
            continue;
        }
        cells += 1;
        if rows.len() <= row {
            rows.resize_with(row + 1, Vec::new);
        }
        if let Some(line) = rows.get_mut(row) {
            if line.len() <= col {
                line.resize(col + 1, DataCell::Empty);
            }
            if let Some(slot) = line.get_mut(col) {
                *slot = cell;
            }
        }
    }
    (cells > 0).then_some((rows, kind))
}

/// The embedded objects of `d` that hold data, for the shapes that show them (`shown`: a shape
/// and the id of its object in the document's list).
pub(crate) fn embedded(d: &Doc, shown: &[(ShapeId, u32)]) -> Vec<Embedded> {
    if shown.is_empty() {
        return Vec::new();
    }
    let listed = doc::embedded_objects(&d.document);
    let mut budget = MAX_STORAGES;
    let mut out = Vec::new();
    for (shape, id) in shown {
        let Some(object) = listed.iter().find(|o| o.id == *id) else { continue };
        let Some(bytes) = storage(d, object.storage, &mut budget) else { continue };
        let Ok(file) = cfb::CompoundFile::open(&bytes) else { continue };
        let Some(stream) = ["Workbook", "Book"].iter().find_map(|name| file.read_root_stream(name).ok()) else { continue };
        let (rows, chart, workbook) = match datasheet(&stream) {
            Some((rows, chart)) => (rows, chart, None),
            None => (Vec::new(), None, Some(bytes)),
        };
        out.push(Embedded { shape: *shape, prog_id: object.prog_id.clone(), chart, rows, workbook });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u16, body: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((body.len() as u16).to_le_bytes());
        out.extend(body);
        out
    }

    fn label(row: u16, col: u16, text: &str, wide: bool) -> Vec<u8> {
        let mut body = [row.to_le_bytes(), col.to_le_bytes()].concat();
        body.extend([0, 0, 0]);
        body.push(text.encode_utf16().count() as u8);
        body.push(u8::from(wide));
        if wide {
            body.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        } else {
            body.extend(text.bytes());
        }
        record(0x0004, &body)
    }

    fn number(row: u16, col: u16, value: f64) -> Vec<u8> {
        let mut body = [row.to_le_bytes(), col.to_le_bytes()].concat();
        body.extend([0, 0, 0]);
        body.extend(value.to_le_bytes());
        record(0x0003, &body)
    }

    #[test]
    fn a_datasheet_is_read_row_by_row_with_the_kind_of_its_chart() {
        let stream = [label(0, 1, "North", false), label(1, 0, "Sales", false), number(1, 1, 20.5), record(0x1018, &[0; 2]), record(0x1017, &[0; 6])].concat();
        let (rows, kind) = datasheet(&stream).expect("a datasheet");
        assert_eq!(kind, Some("Line"), "the first chart group names the kind");
        assert_eq!(rows[0], vec![DataCell::Empty, DataCell::Text("North".into())]);
        assert_eq!(rows[1], vec![DataCell::Text("Sales".into()), DataCell::Number(20.5)]);
    }

    /// Latin and CJK: a label in two bytes a character is read as UTF-16, not byte by byte.
    #[test]
    fn cjk_labels_of_a_datasheet_are_read() {
        let stream = [label(0, 1, "第一季度", true), label(1, 0, "营业收入", true), number(1, 1, 3.0)].concat();
        let (rows, _) = datasheet(&stream).expect("a datasheet");
        assert_eq!(rows[0][1], DataCell::Text("第一季度".into()));
        assert_eq!(rows[1][0], DataCell::Text("营业收入".into()));
    }

    #[test]
    fn a_stream_without_cells_or_cut_short_is_no_datasheet() {
        assert_eq!(datasheet(&record(0x0809, &[0; 16])), None);
        let mut cut = label(0, 0, "abc", false);
        cut.truncate(cut.len() - 5);
        assert_eq!(datasheet(&cut), None);
        // a cell outside the bounds is left out, not an allocation
        assert_eq!(datasheet(&number(60_000, 0, 1.0)), None);
    }
}
