//! The page setup of each sheet of an Excel 97-2003 workbook, read from the
//! Workbook stream.
//!
//! gridcraft's `.xls` reader imports a sheet's print area and nothing else
//! of its page setup: every sheet prints on Letter, upright, at 100 %, with
//! default margins and no header. That is a defect of that reader (its
//! `.xlsx` reader fills the same fields); until it is fixed there, the
//! records are read here and applied to the workbook before it is laid out
//! for print ([`apply`]). When the reader reads them, this module goes.
//!
//! What is read, per sheet ([MS-XLS] §2.4): `Setup` (paper, orientation,
//! scale, fit to pages, page order, header and footer margins), the four
//! margins, `Header` and `Footer`, `HCenter`/`VCenter`, `PrintGrid`,
//! `PrintRowCol`, `WsBool` (fit to page) and the manual page breaks.

use gridcraft_model::{Orientation, PageOrder, Workbook};

const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;
const BOUNDSHEET: u16 = 0x0085;
const SETUP: u16 = 0x00A1;
const LEFT_MARGIN: u16 = 0x0026;
const RIGHT_MARGIN: u16 = 0x0027;
const TOP_MARGIN: u16 = 0x0028;
const BOTTOM_MARGIN: u16 = 0x0029;
const HEADER: u16 = 0x0014;
const FOOTER: u16 = 0x0015;
const HCENTER: u16 = 0x0083;
const VCENTER: u16 = 0x0084;
const PRINT_GRID: u16 = 0x002B;
const PRINT_ROW_COL: u16 = 0x002A;
const WS_BOOL: u16 = 0x0081;
const H_BREAKS: u16 = 0x001B;
const V_BREAKS: u16 = 0x001A;

/// Most sheets and most page breaks read: a hostile stream names as many as
/// it likes.
const MAX_SHEETS: usize = 4096;
const MAX_BREAKS: usize = 1026;

/// What one sheet says of its pages. `None`: the sheet does not say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageSetup {
    pub name: String,
    /// Paper by the name gridcraft's print layout knows.
    pub paper: Option<&'static str>,
    pub landscape: Option<bool>,
    pub scale: Option<u16>,
    /// Pages wide and tall, when the sheet is fitted to pages.
    pub fit_to: Option<(u16, u16)>,
    /// Left, right, top, bottom, header, footer, in inches.
    pub margins: [Option<f32>; 6],
    pub header: Option<String>,
    pub footer: Option<String>,
    pub center_h: Option<bool>,
    pub center_v: Option<bool>,
    pub gridlines: Option<bool>,
    pub headings: Option<bool>,
    pub over_then_down: Option<bool>,
    pub row_breaks: Vec<u32>,
    pub col_breaks: Vec<u32>,
}

/// The records of a BIFF stream from `at`: (type, body, offset of the next).
pub(crate) fn record(stream: &[u8], at: usize) -> Option<(u16, &[u8], usize)> {
    let head = stream.get(at..at.checked_add(4)?)?;
    let kind = u16::from_le_bytes([head[0], head[1]]);
    let len = usize::from(u16::from_le_bytes([head[2], head[3]]));
    let body = stream.get(at + 4..at.checked_add(4 + len)?)?;
    Some((kind, body, at + 4 + len))
}

pub(crate) fn u16_at(body: &[u8], at: usize) -> Option<u16> {
    body.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn f64_at(body: &[u8], at: usize) -> Option<f64> {
    body.get(at..at + 8).map(|b| f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
}

/// A margin in inches, when it is one a page can have.
fn inches(value: Option<f64>) -> Option<f32> {
    value.filter(|v| v.is_finite() && (0.0..=50.0).contains(v)).map(|v| v as f32)
}

/// A string as BIFF8 stores it after its length: a flags byte, then one or
/// two bytes a character.
fn string(body: &[u8], chars: usize) -> Option<String> {
    let wide = body.first()? & 1 != 0;
    let text = body.get(1..)?;
    if wide {
        let units: Vec<u16> = text.chunks_exact(2).take(chars).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        (units.len() == chars).then(|| String::from_utf16_lossy(&units))
    } else {
        let bytes = text.get(..chars)?;
        Some(bytes.iter().map(|b| char::from(*b)).collect())
    }
}

/// The paper Excel numbers `code` ([MS-XLS] §2.4.257), by the name
/// gridcraft's layout takes. Sizes it does not know keep the default.
fn paper(code: u16) -> Option<&'static str> {
    Some(match code {
        1 | 2 => "Letter",
        3 => "Tabloid",
        4 => "Ledger",
        5 => "Legal",
        7 => "Executive",
        8 => "A3",
        9 | 10 => "A4",
        11 => "A5",
        12 => "B4",
        13 => "B5",
        70 => "A6",
        88 => "B6",
        _ => return None,
    })
}

/// The page setup of every sheet the workbook lists, in the workbook's
/// order. A stream that is not BIFF8, or cut short, gives what could be
/// read before it stopped making sense.
pub fn page_setups(workbook: &[u8]) -> Vec<PageSetup> {
    sheet_starts(workbook).into_iter().map(|(name, start)| sheet_setup(workbook, name, start)).collect()
}

/// Each sheet the workbook's globals list, in the workbook's order: its
/// name and where its records start in the stream.
pub(crate) fn sheet_starts(workbook: &[u8]) -> Vec<(String, usize)> {
    let mut sheets: Vec<(String, usize)> = Vec::new();
    let mut at = 0;
    while let Some((kind, body, next)) = record(workbook, at) {
        if kind == BOUNDSHEET && sheets.len() < MAX_SHEETS {
            let start = body.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
            let name = body.get(6).and_then(|chars| string(body.get(7..)?, usize::from(*chars)));
            if let (Some(start), Some(name)) = (start, name) {
                sheets.push((name, start));
            }
        }
        if kind == EOF {
            break;
        }
        at = next;
    }
    sheets
}

fn sheet_setup(workbook: &[u8], name: String, start: usize) -> PageSetup {
    let mut setup = PageSetup { name, ..Default::default() };
    let mut fit_to_page = false;
    let mut fit = None;
    let mut depth = 0usize;
    let mut at = start;
    while let Some((kind, body, next)) = record(workbook, at) {
        at = next;
        match kind {
            BOF => depth += 1,
            // A chart embedded in the sheet has records of its own between
            // its BOF and EOF, a page setup among them: not the sheet's.
            EOF => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            _ if depth != 1 => {}
            SETUP => {
                let flags = u16_at(body, 10).unwrap_or(0);
                // fNoPls: the paper, the scale and the orientation were never set.
                if flags & 0x0004 == 0 {
                    setup.paper = u16_at(body, 0).and_then(paper);
                    setup.scale = u16_at(body, 2).filter(|scale| (10..=400).contains(scale));
                    // fNoOrient: the orientation alone was never set.
                    if flags & 0x0040 == 0 {
                        setup.landscape = Some(flags & 0x0002 == 0);
                    }
                }
                fit = u16_at(body, 6).zip(u16_at(body, 8));
                setup.over_then_down = Some(flags & 0x0001 != 0);
                setup.margins[4] = inches(f64_at(body, 16));
                setup.margins[5] = inches(f64_at(body, 24));
            }
            LEFT_MARGIN => setup.margins[0] = inches(f64_at(body, 0)),
            RIGHT_MARGIN => setup.margins[1] = inches(f64_at(body, 0)),
            TOP_MARGIN => setup.margins[2] = inches(f64_at(body, 0)),
            BOTTOM_MARGIN => setup.margins[3] = inches(f64_at(body, 0)),
            HEADER | FOOTER => {
                // An empty record is an empty header.
                let text = u16_at(body, 0).and_then(|chars| string(body.get(2..)?, usize::from(chars))).unwrap_or_default();
                if kind == HEADER { setup.header = Some(text) } else { setup.footer = Some(text) }
            }
            HCENTER => setup.center_h = u16_at(body, 0).map(|v| v != 0),
            VCENTER => setup.center_v = u16_at(body, 0).map(|v| v != 0),
            PRINT_GRID => setup.gridlines = u16_at(body, 0).map(|v| v != 0),
            PRINT_ROW_COL => setup.headings = u16_at(body, 0).map(|v| v != 0),
            WS_BOOL => fit_to_page = u16_at(body, 0).is_some_and(|flags| flags & 0x0100 != 0),
            H_BREAKS | V_BREAKS => {
                let count = usize::from(u16_at(body, 0).unwrap_or(0)).min(MAX_BREAKS);
                let breaks = (0..count).filter_map(|i| u16_at(body, 2 + i * 6)).map(u32::from).filter(|at| *at > 0);
                if kind == H_BREAKS { setup.row_breaks = breaks.collect() } else { setup.col_breaks = breaks.collect() }
            }
            _ => {}
        }
    }
    if fit_to_page {
        setup.fit_to = fit;
    }
    setup
}

/// Gives each sheet of `book` the page setup the `.xls` it was read from
/// holds for the sheet of that name. Returns how many sheets took one.
pub fn apply(book: &mut Workbook, setups: &[PageSetup]) -> usize {
    let mut applied = 0;
    for sheet in book.sheets.iter_mut() {
        let Some(setup) = setups.iter().find(|setup| setup.name == sheet.name) else { continue };
        // (a sheet is shared until it is written to)
        let print = &mut std::sync::Arc::make_mut(sheet).print;
        if let Some(paper) = setup.paper {
            print.paper = paper.to_string();
        }
        if let Some(landscape) = setup.landscape {
            print.orientation = if landscape { Orientation::Landscape } else { Orientation::Portrait };
        }
        if let Some(scale) = setup.scale {
            print.scale = scale;
        }
        if setup.fit_to.is_some() {
            print.fit_to = setup.fit_to;
        }
        for (slot, margin) in print.margins.iter_mut().zip(setup.margins) {
            if let Some(margin) = margin {
                *slot = margin;
            }
        }
        if let Some(header) = &setup.header {
            print.header = header.clone();
        }
        if let Some(footer) = &setup.footer {
            print.footer = footer.clone();
        }
        print.center_h = setup.center_h.unwrap_or(print.center_h);
        print.center_v = setup.center_v.unwrap_or(print.center_v);
        print.gridlines = setup.gridlines.unwrap_or(print.gridlines);
        print.headings = setup.headings.unwrap_or(print.headings);
        if let Some(over) = setup.over_then_down {
            print.page_order = if over { PageOrder::OverThenDown } else { PageOrder::DownThenOver };
        }
        if !setup.row_breaks.is_empty() {
            print.row_breaks = setup.row_breaks.clone();
        }
        if !setup.col_breaks.is_empty() {
            print.col_breaks = setup.col_breaks.clone();
        }
        applied += 1;
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = kind.to_le_bytes().to_vec();
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn setup_record(paper: u16, scale: u16, fit: (u16, u16), flags: u16) -> Vec<u8> {
        let mut body = Vec::new();
        for v in [paper, scale, 1, fit.0, fit.1, flags, 600, 600] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        body.extend_from_slice(&0.3f64.to_le_bytes());
        body.extend_from_slice(&0.4f64.to_le_bytes());
        body.extend_from_slice(&1u16.to_le_bytes());
        rec(SETUP, &body)
    }

    /// A workbook stream of two sheets: the globals with their two
    /// BOUNDSHEETs, then each sheet's records.
    fn stream(sheets: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let bof = rec(BOF, &[0, 6, 5, 0]);
        let bound = |name: &str, at: u32| {
            let mut body = at.to_le_bytes().to_vec();
            body.extend_from_slice(&[0, 0, name.len() as u8, 0]);
            body.extend_from_slice(name.as_bytes());
            rec(BOUNDSHEET, &body)
        };
        let globals_len: usize = bof.len() + sheets.iter().map(|(name, _)| bound(name, 0).len()).sum::<usize>() + 4;
        let mut starts = Vec::new();
        let mut at = globals_len;
        for (_, records) in sheets {
            starts.push(at as u32);
            at += bof.len() + records.len() + 4;
        }
        let mut out = bof.clone();
        for ((name, _), start) in sheets.iter().zip(&starts) {
            out.extend(bound(name, *start));
        }
        out.extend(rec(EOF, &[]));
        for (_, records) in sheets {
            out.extend(bof.clone());
            out.extend(records.clone());
            out.extend(rec(EOF, &[]));
        }
        out
    }

    #[test]
    fn a_sheets_page_setup_is_read() {
        let mut header = 5u16.to_le_bytes().to_vec();
        header.push(0);
        header.extend_from_slice(b"&CHi!");
        let breaks = {
            let mut body = 2u16.to_le_bytes().to_vec();
            for row in [10u16, 25] {
                body.extend_from_slice(&row.to_le_bytes());
                body.extend_from_slice(&[0, 0, 255, 0]);
            }
            body
        };
        let landscape_a4: Vec<u8> = [
            rec(HEADER, &header),
            rec(FOOTER, &[]),
            rec(HCENTER, &[1, 0]),
            rec(PRINT_GRID, &[1, 0]),
            rec(LEFT_MARGIN, &0.5f64.to_le_bytes()),
            rec(TOP_MARGIN, &1.25f64.to_le_bytes()),
            // A4, 80 %, landscape (fPortrait clear), over then down
            setup_record(9, 80, (1, 0), 0x0001),
            rec(H_BREAKS, &breaks),
        ]
        .concat();
        // fit to one page wide; paper and orientation never set (fNoPls)
        let fitted: Vec<u8> = [rec(WS_BOOL, &0x0100u16.to_le_bytes()), setup_record(1, 100, (1, 3), 0x0004 | 0x0002)].concat();
        let setups = page_setups(&stream(&[("Wide", landscape_a4), ("Fitted", fitted)]));
        assert_eq!(setups.len(), 2);
        let wide = &setups[0];
        assert_eq!((wide.name.as_str(), wide.paper, wide.landscape, wide.scale), ("Wide", Some("A4"), Some(true), Some(80)));
        assert_eq!(wide.fit_to, None, "fit values without the fit-to-page flag are not a fit");
        assert_eq!(wide.margins, [Some(0.5), None, Some(1.25), None, Some(0.3), Some(0.4)]);
        assert_eq!((wide.header.as_deref(), wide.footer.as_deref()), (Some("&CHi!"), Some("")));
        assert_eq!((wide.center_h, wide.gridlines, wide.over_then_down), (Some(true), Some(true), Some(true)));
        assert_eq!(wide.row_breaks, [10, 25]);
        let fitted = &setups[1];
        assert_eq!((fitted.paper, fitted.landscape, fitted.scale), (None, None, None), "never set: the defaults stand");
        assert_eq!(fitted.fit_to, Some((1, 3)));
    }

    #[test]
    fn a_chart_inside_a_sheet_does_not_set_the_sheets_page() {
        let chart: Vec<u8> = [rec(BOF, &[0, 6, 0x20, 0]), setup_record(5, 50, (1, 1), 0), rec(EOF, &[])].concat();
        let records: Vec<u8> = [setup_record(9, 100, (1, 1), 0x0002), chart].concat();
        let setups = page_setups(&stream(&[("Data", records)]));
        assert_eq!((setups[0].paper, setups[0].landscape, setups[0].scale), (Some("A4"), Some(false), Some(100)));
    }

    #[test]
    fn a_stream_cut_short_gives_what_was_read() {
        let whole = stream(&[("One", setup_record(9, 100, (1, 1), 0x0002))]);
        for cut in [0, 3, 20, whole.len() - 30, whole.len() - 1] {
            let _ = page_setups(&whole[..cut]);
        }
        assert!(page_setups(b"not a workbook stream").is_empty());
        // a sheet that starts past the end of the stream
        let mut lying = whole.clone();
        lying[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(page_setups(&lying)[0], PageSetup { name: "One".into(), ..Default::default() });
    }

    #[test]
    fn a_setup_goes_to_the_sheet_of_its_name() {
        let mut book = Workbook::new();
        let name = book.sheets[0].name.clone();
        let setups = [
            PageSetup { name: "Another".into(), paper: Some("Legal"), ..Default::default() },
            PageSetup { name, paper: Some("A4"), landscape: Some(true), scale: Some(70), header: Some("&CTitle".into()), row_breaks: vec![12], ..Default::default() },
        ];
        assert_eq!(apply(&mut book, &setups), 1);
        let print = &book.sheets[0].print;
        assert_eq!((print.paper.as_str(), print.orientation, print.scale), ("A4", Orientation::Landscape, 70));
        assert_eq!((print.header.as_str(), print.row_breaks.as_slice()), ("&CTitle", &[12u32][..]));
    }
}
