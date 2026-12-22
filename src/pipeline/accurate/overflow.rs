//! A text longer than its column, on the printed page.
//!
//! Excel lets a text that is not wrapped run over the empty cells to its
//! right, and prints it up to the paper's edge; what is past the edge is
//! cut. The print engine lays each page over the columns that hold
//! something — the used range, or the print area — and clips a cell's text
//! at the edge of that block (`cmd/print/draw.rs`: `draw_block` clips to the
//! block, and the `limits` it hands the text are the block's). A text in
//! the sheet's last column was cut at the column's edge, with the paper
//! empty to its right.
//!
//! Here the last column band of each row of pages is widened, before the
//! pages are drawn, with the columns right of it — they hold nothing — as
//! far as the paper goes, and the engine draws such a text up to the
//! paper's edge itself. A cell whose text is past the edge is counted for
//! the note.
//!
//! Not widened: a sheet that prints its gridlines or its column letters
//! (they would be drawn over the empty columns), is centred on the page
//! (the centring is the block's), has a print area (Excel cuts a text at
//! its edge), or is laid out right to left. There a text stays cut at the
//! sheet's last column, and is counted too.

use gridcraft_core::{CellRef, MAX_COLS, RangeRef, Value};
use gridcraft_engine::cmd::print::SheetLayout;
use gridcraft_model::{HAlign, Sheet, Workbook};
use gridcraft_pdf::Font;
use std::collections::HashMap;

/// Sheet pixels are 96 to the inch; a PDF point is 72.
const PX_TO_PT: f32 = 0.75;
/// The padding of a cell on each side, as the print path draws it.
const PAD_PX: f32 = 2.0;
/// Past this many row-spans of merged cells on one sheet a merged cell
/// does not widen the page: a pathological sheet must not cost the batch.
const MERGE_ROWS_BUDGET: usize = 2_000_000;

/// What [`widen`] did, for the note and the tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Overflow {
    /// Column bands widened to the paper's edge.
    pub bands_widened: usize,
    /// Cells whose text is past the edge of its page: cut there, as Excel
    /// prints it.
    pub cut_at_the_page: usize,
    /// Cells cut at the sheet's last column on a sheet that was not
    /// widened.
    pub cut_at_the_column: usize,
}

/// Give the text of the last column of each sheet the room the paper has.
pub fn widen(book: &mut Workbook, laid_out: &mut [SheetLayout]) -> Overflow {
    let mut done = Overflow::default();
    for lay in laid_out.iter_mut() {
        let Some(sheet) = book.sheet(lay.sheet) else {
            continue;
        };
        if lay.col_bands.is_empty() {
            continue;
        }
        let plan = plan(sheet, book, lay);
        if plan.widen {
            let sheet = std::sync::Arc::make_mut(&mut book.sheets[lay.sheet]);
            if widen_band(sheet, lay) {
                done.bands_widened += 1;
            }
        }
        done.cut_at_the_page += plan.cut_at_the_page;
        done.cut_at_the_column += plan.cut_at_the_column;
    }
    done
}

#[derive(Default)]
struct Plan {
    widen: bool,
    cut_at_the_page: usize,
    cut_at_the_column: usize,
}

/// Whether the paper's room past the sheet's last column can be used.
fn plain(sheet: &Sheet, lay: &SheetLayout) -> bool {
    !sheet.right_to_left
        && sheet.print.print_area.is_none()
        && !lay.settings.gridlines
        && !lay.settings.headings
        && !lay.settings.center_h
}

/// What the cells farthest right of each page need: whether the last
/// column band must be widened, and which of them are cut.
fn plan(sheet: &Sheet, book: &Workbook, lay: &SheetLayout) -> Plan {
    let mut plan = Plan::default();
    let k = PX_TO_PT * lay.scale;
    let last = lay.col_bands.len() - 1;
    if !(k > 0.0) || sheet.show_formulas {
        return plan;
    }
    let plain = plain(sheet, lay);
    let slack = if plain {
        room_on_the_paper(sheet, lay)
    } else {
        0.0
    };
    // The merged cells of each row: (the merge).
    let mut merged_rows: HashMap<u32, Vec<RangeRef>> = HashMap::new();
    let mut spans = 0usize;
    for merge in &sheet.merges {
        spans += (merge.end.row - merge.start.row) as usize + 1;
        if spans > MERGE_ROWS_BUDGET {
            break;
        }
        for row in merge.start.row..=merge.end.row {
            merged_rows.entry(row).or_default().push(*merge);
        }
    }
    for (ri, ci) in &lay.pages {
        let (Some(rows), Some(cols)) = (
            lay.row_bands.get(*ri).copied(),
            lay.col_bands.get(*ci).copied(),
        ) else {
            continue;
        };
        // This page ends where the sheet ends.
        let at_the_end = *ci == last;
        let block = RangeRef::new(CellRef::new(rows.0, cols.0), CellRef::new(rows.1, cols.1));
        // The cell farthest right that holds something, row by row: the
        // only one of its row whose text can reach the page's edge.
        let mut rightmost: Vec<Option<CellRef>> = vec![None; (rows.1 - rows.0 + 1) as usize];
        for (cell, _) in sheet.cells.iter_range(block) {
            if !sheet.value(cell).is_empty() {
                let slot = &mut rightmost[(cell.row - rows.0) as usize];
                if slot.is_none_or(|c| c.col <= cell.col) {
                    *slot = Some(cell);
                }
            }
        }
        for cell in rightmost.into_iter().flatten() {
            if let Some(merge) = merged_rows
                .get(&cell.row)
                .and_then(|merges| merges.iter().find(|m| m.contains(cell)))
            {
                // A merged cell is drawn over its whole merge when the
                // merge is on the page; past the sheet's last column it was cut.
                plan.widen |= at_the_end && plain && merge.start == cell && merge.end.col > cols.1;
                continue;
            }
            let Some(stored) = sheet.cell(cell) else {
                continue;
            };
            let style = book.styles.get(stored.style);
            // As the print path decides it can overflow at all (`draw_text`).
            if style.align.wrap
                || style.align.shrink
                || style.align.rotation != 0
                || !matches!(
                    style.align.h,
                    HAlign::General | HAlign::Left | HAlign::Justify | HAlign::Fill
                )
            {
                continue;
            }
            let Value::Text(text) = sheet.value(cell) else {
                continue;
            };
            let text = text.replace(['\n', '\r'], " ");
            if text.is_empty() {
                continue;
            }
            let size = style.font.size.clamp(1.0, 409.0) * lay.scale;
            let font = Font::styled(
                Font::family_for(&style.font.name),
                style.font.bold,
                style.font.italic,
            );
            let needs = gridcraft_pdf::text_width(font, size, &text)
                + (2.0 * PAD_PX + style.align.indent as f32 * 9.0) * k;
            let before: f32 = (cols.0..cell.col).map(|col| sheet.col_width(col)).sum();
            let to_the_band = ((cols.0..=cols.1)
                .map(|col| sheet.col_width(col))
                .sum::<f32>()
                - before)
                * k;
            let on_the_page = to_the_band + if at_the_end { slack * k } else { 0.0 };
            if needs <= on_the_page + 0.01 {
                // It fits on the page; the band is widened when it uses the room past it.
                plan.widen |= at_the_end && plain && needs > to_the_band + 0.01;
            } else if at_the_end && plain {
                plan.widen = true;
                plan.cut_at_the_page += 1;
            } else if at_the_end {
                plan.cut_at_the_column += 1;
            } else {
                // A page break in the middle of the sheet cuts it too.
                plan.cut_at_the_page += 1;
            }
        }
    }
    plan
}

/// The room on the paper right of the sheet's last column band, in sheet
/// pixels.
fn room_on_the_paper(sheet: &Sheet, lay: &SheetLayout) -> f32 {
    let (start, end) = lay.col_bands[lay.col_bands.len() - 1];
    let k = PX_TO_PT * lay.scale;
    let paper = (lay.page_w - lay.margins[0] - lay.margins[1]).max(36.0);
    let titles = match lay.title_cols {
        Some((a, b)) if a < start => (a..=b.min(start - 1))
            .map(|col| sheet.col_width(col))
            .sum::<f32>(),
        _ => 0.0,
    };
    let band = (start..=end).map(|col| sheet.col_width(col)).sum::<f32>();
    (paper / k - lay.heading_w - titles - band).max(0.0)
}

/// End the sheet's last column band where the paper ends: the empty
/// columns right of it as far as they fit, and a last one as wide as what
/// is left.
fn widen_band(sheet: &mut Sheet, lay: &mut SheetLayout) -> bool {
    let (_, end) = lay.col_bands[lay.col_bands.len() - 1];
    let mut room = room_on_the_paper(sheet, lay);
    if room < 1.0 || end + 1 >= MAX_COLS {
        return false;
    }
    // Columns that hold a cell end with the band; a merged cell that spans
    // past it keeps the width of its last column.
    let last_with_cells = sheet.cells.used_range().map_or(end, |used| used.end.col);
    let merged_past: Vec<RangeRef> = sheet
        .merges
        .iter()
        .filter(|m| m.end.col > end)
        .copied()
        .collect();
    let mut col = end + 1;
    let mut new_end = end;
    while col < MAX_COLS && col > last_with_cells && room >= 1.0 {
        let width = sheet.col_width(col);
        if width <= room + 0.01 {
            new_end = col;
            room -= width;
            col += 1;
        } else {
            if width > 0.0 && !merged_past.iter().any(|m| m.contains(CellRef::new(0, col))) {
                sheet.cols.entry(col).or_default().size = Some(room);
                new_end = col;
            }
            break;
        }
    }
    lay.col_bands.last_mut().expect("a last band").1 = new_end;
    new_end > end
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_engine::cmd::print::{PrintOptions, layouts};
    use gridcraft_model::StyleId;

    fn laid(book: &Workbook) -> Vec<SheetLayout> {
        layouts(
            book,
            &PrintOptions {
                all_sheets: true,
                ..Default::default()
            },
        )
    }

    fn with(cells: &[(&str, &str)]) -> Workbook {
        let mut book = Workbook::new();
        for (at, text) in cells {
            std::sync::Arc::make_mut(&mut book.sheets[0])
                .set_value(CellRef::parse(at).unwrap(), Value::Text((*text).into()));
        }
        book
    }

    /// The band of a page, in points, and the paper's room.
    fn band_pt(book: &Workbook, lay: &SheetLayout) -> (f32, f32) {
        let sheet = &book.sheets[0];
        let (a, b) = lay.col_bands[0];
        let k = PX_TO_PT * lay.scale;
        (
            (a..=b).map(|col| sheet.col_width(col)).sum::<f32>() * k,
            (lay.page_w - lay.margins[0] - lay.margins[1]).max(36.0),
        )
    }

    /// Forty words in the sheet's only column: past the paper's edge. The
    /// band grows to the edge of the paper, and the cell is counted.
    #[test]
    fn a_text_past_the_last_column_gets_the_papers_room() {
        let mut book = with(&[("A1", "short"), ("A2", &"word ".repeat(80))]);
        let mut lays = laid(&book);
        assert_eq!(lays[0].col_bands, vec![(0, 0)], "the sheet is one column");
        let done = widen(&mut book, &mut lays);
        assert_eq!(
            done,
            Overflow {
                bands_widened: 1,
                cut_at_the_page: 1,
                cut_at_the_column: 0
            }
        );
        let (band, paper) = band_pt(&book, &lays[0]);
        assert!(
            (band - paper).abs() < 0.01,
            "the band ends at the paper's edge: {band} of {paper}"
        );
        assert_eq!(lays[0].pages.len(), 1, "no page is added");
        // The last column added is as wide as what was left of the paper.
        let sheet = &book.sheets[0];
        let last = lays[0].col_bands[0].1;
        assert!(
            sheet
                .cols
                .get(&last)
                .is_some_and(|info| info.size.is_some()),
            "a column cut to the room"
        );
        assert!(
            sheet
                .cols
                .get(&(last - 1))
                .is_none_or(|info| info.size.is_none()),
            "the ones before it keep their width"
        );
    }

    /// A text the paper holds is printed whole: the band grows, nothing is cut.
    #[test]
    fn a_text_the_paper_holds_is_not_cut() {
        let mut book = with(&[("A1", &"word ".repeat(8))]);
        let mut lays = laid(&book);
        let done = widen(&mut book, &mut lays);
        assert_eq!(
            done,
            Overflow {
                bands_widened: 1,
                cut_at_the_page: 0,
                cut_at_the_column: 0
            }
        );
        assert!(lays[0].col_bands[0].1 > 0);
    }

    /// A cell to the right ends the text, on the page as in the sheet:
    /// nothing is widened and nothing is counted.
    #[test]
    fn a_cell_to_the_right_ends_the_text() {
        let mut book = with(&[("A1", &"word ".repeat(80)), ("B1", "next")]);
        let mut lays = laid(&book);
        let done = widen(&mut book, &mut lays);
        assert_eq!(done, Overflow::default());
        assert_eq!(lays[0].col_bands, vec![(0, 1)], "unchanged");
    }

    /// A sheet that prints its gridlines keeps its page: the lines would be
    /// drawn over the empty columns. The text stays cut at the column, and is counted.
    #[test]
    fn a_sheet_that_prints_its_gridlines_is_left_as_it_is() {
        let mut book = with(&[("A1", &"word ".repeat(80))]);
        std::sync::Arc::make_mut(&mut book.sheets[0])
            .print
            .gridlines = true;
        let mut lays = laid(&book);
        let done = widen(&mut book, &mut lays);
        assert_eq!(
            done,
            Overflow {
                bands_widened: 0,
                cut_at_the_page: 0,
                cut_at_the_column: 1
            }
        );
        assert_eq!(lays[0].col_bands, vec![(0, 0)]);
        assert!(book.sheets[0].cols.is_empty());
    }

    /// A print area is what Excel prints: a text is cut at its edge.
    #[test]
    fn a_print_area_is_not_widened() {
        let mut book = with(&[("A1", &"word ".repeat(80))]);
        std::sync::Arc::make_mut(&mut book.sheets[0])
            .print
            .print_area = Some(RangeRef::parse("A1:A1").unwrap());
        let mut lays = laid(&book);
        let done = widen(&mut book, &mut lays);
        assert_eq!(
            done,
            Overflow {
                bands_widened: 0,
                cut_at_the_page: 0,
                cut_at_the_column: 1
            }
        );
    }

    /// A merged title over empty columns: the sheet's used range is its
    /// first cell, and the merge was cut there. The page grows to hold it.
    #[test]
    fn a_merged_cell_past_the_used_range_widens_the_page() {
        let mut book = with(&[("A1", "A title over five columns")]);
        {
            let sheet = std::sync::Arc::make_mut(&mut book.sheets[0]);
            sheet.merges.push(RangeRef::parse("A1:E1").unwrap());
        }
        let mut lays = laid(&book);
        let done = widen(&mut book, &mut lays);
        assert_eq!(
            done,
            Overflow {
                bands_widened: 1,
                cut_at_the_page: 0,
                cut_at_the_column: 0
            }
        );
        assert!(
            lays[0].col_bands[0].1 >= 4,
            "the merge is on the page: {:?}",
            lays[0].col_bands
        );
        assert!(
            (4..=6).all(|col| book.sheets[0]
                .cols
                .get(&col)
                .is_none_or(|info| info.size.is_none())),
            "the merge's columns keep their width"
        );
    }

    /// A wrapped text stays in its column, and is not counted.
    #[test]
    fn a_wrapped_text_stays_in_its_column() {
        let mut book = with(&[("A1", &"word ".repeat(80))]);
        let mut style = book.styles.get(StyleId::DEFAULT).clone();
        style.align.wrap = true;
        let id = book.styles.intern(style);
        std::sync::Arc::make_mut(&mut book.sheets[0]).set_style(CellRef::parse("A1").unwrap(), id);
        let mut lays = laid(&book);
        let done = widen(&mut book, &mut lays);
        assert_eq!(done, Overflow::default());
    }
}
