//! Row heights for the printed page (Sprints/S22).
//!
//! A workbook written by a program states no row heights: the application
//! fits each row to its tallest font and its wrapped text when it opens the
//! file. The print engine draws a row without a height at the sheet's
//! default, so such a workbook's wrapped cells show one line of several.
//! Here the rows are fitted before the page is laid out:
//!
//! - a row with no height in the file is as tall as its content needs,
//! - a row with a height keeps it, and no row is taller than Excel's
//!   409.5 pt,
//! - a wrapped cell whose text is taller than its cell shows its first
//!   lines, as Excel prints it, whatever its vertical alignment.
//!
//! The lines are counted as the engine's print path breaks them
//! (`cmd/print/text.rs`: words at spaces, an over-long word cut where it
//! stops fitting), in the faces the page is drawn in — so this runs after
//! the text faces are set and the columns have their widths.

use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::{Sheet, Style, StyleId, StyleTable, VAlign, Workbook};
use gridcraft_pdf::Font;
use std::collections::HashMap;

/// Excel's tallest row: 409.5 pt, 546 pixels at 96 dpi.
const MAX_ROW_PX: f32 = 546.0;
/// The padding of a cell on each side, as the print path draws it.
const PAD_PX: f32 = 2.0;
/// Past this many row-spans of merged cells on one sheet the rows keep the
/// heights they have: a pathological sheet must not cost the batch.
const MERGE_ROWS_BUDGET: usize = 2_000_000;

/// What [`fit`] did, for the note and the tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowsFitted {
    /// Rows with no height in the file that were made taller.
    pub fitted: usize,
    /// Rows the file states taller than 409.5 pt, brought to it.
    pub capped: usize,
    /// Wrapped cells taller than their cell, set to show their first lines.
    pub from_the_top: usize,
}

/// Fit the rows of every sheet of `book` for printing.
pub fn fit(book: &mut Workbook) -> RowsFitted {
    let mut done = RowsFitted::default();
    let default_font = book.styles.get(StyleId::DEFAULT).font.size.clamp(1.0, 409.0);
    for si in 0..book.sheets.len() {
        let (heights, tops, capped) = {
            let sheet = &book.sheets[si];
            plan(sheet, &book.styles, book, default_font)
        };
        if heights.is_empty() && tops.is_empty() && capped.is_empty() {
            continue;
        }
        let mut top_styles: HashMap<StyleId, StyleId> = HashMap::new();
        for (_, style) in &tops {
            if !top_styles.contains_key(style) {
                let mut top: Style = book.styles.get(*style).clone();
                top.align.v = VAlign::Top;
                let id = book.styles.intern(top);
                top_styles.insert(*style, id);
            }
        }
        let sheet = std::sync::Arc::make_mut(&mut book.sheets[si]);
        done.fitted += heights.len();
        done.capped += capped.len();
        done.from_the_top += tops.len();
        for (row, px) in heights {
            sheet.rows.entry(row).or_default().size = Some(px);
        }
        for row in capped {
            sheet.rows.entry(row).or_default().size = Some(MAX_ROW_PX);
        }
        for (cell, style) in tops {
            if let Some(top) = top_styles.get(&style) {
                sheet.set_style(cell, *top);
            }
        }
    }
    done
}

/// The rows to make taller, the cells to anchor at the top and the rows to
/// cap, for one sheet.
#[allow(clippy::type_complexity)]
fn plan(sheet: &Sheet, styles: &StyleTable, book: &Workbook, default_font: f32) -> (Vec<(u32, f32)>, Vec<(CellRef, StyleId)>, Vec<u32>) {
    let default_px = sheet.default_row_height;
    let capped: Vec<u32> = sheet.rows.iter().filter(|(_, info)| !info.hidden && info.size.is_some_and(|px| px > MAX_ROW_PX)).map(|(row, _)| *row).collect();
    if default_px <= 0.0 {
        return (Vec::new(), Vec::new(), capped);
    }
    // The merged cells of each row: (first column, last column, the merge).
    let mut merged_rows: HashMap<u32, Vec<RangeRef>> = HashMap::new();
    let mut spans = 0usize;
    for merge in &sheet.merges {
        spans += (merge.end.row - merge.start.row) as usize + 1;
        if spans > MERGE_ROWS_BUDGET {
            return (Vec::new(), Vec::new(), capped);
        }
        for row in merge.start.row..=merge.end.row {
            merged_rows.entry(row).or_default().push(*merge);
        }
    }
    let merge_of = |cell: CellRef| merged_rows.get(&cell.row).and_then(|merges| merges.iter().find(|m| m.contains(cell)).copied());
    let row_px = |row: u32| match sheet.rows.get(&row) {
        Some(info) if info.hidden => 0.0,
        Some(info) => info.size.unwrap_or(default_px).min(MAX_ROW_PX),
        None => default_px,
    };

    // What each row without a height needs, and the wrapped cells with the
    // height their text takes.
    let mut need: HashMap<u32, f32> = HashMap::new();
    let mut wrapped: Vec<(CellRef, StyleId, f32, Option<RangeRef>)> = Vec::new();
    for (cell, stored) in sheet.cells.iter() {
        let style = styles.get(stored.style);
        let size = style.font.size.clamp(1.0, 409.0);
        let wraps = style.align.wrap && style.align.rotation == 0;
        if !wraps && size <= default_font {
            continue;
        }
        let info = sheet.rows.get(&cell.row);
        if info.is_some_and(|info| info.hidden) {
            continue;
        }
        let merge = merge_of(cell);
        if merge.is_some_and(|m| m.start != cell) {
            continue;
        }
        let stated = info.is_some_and(|info| info.size.is_some());
        let mut lines = 1usize;
        if wraps {
            let value = sheet.value(cell);
            if value.is_empty() {
                if size <= default_font {
                    continue;
                }
            } else {
                let text = gridcraft_engine::display::value_text_as(book, &value, style.num_fmt.as_str());
                let (c0, c1) = merge.map_or((cell.col, cell.col), |m| (m.start.col, m.end.col));
                let width_px: f32 = (c0..=c1).map(|col| sheet.col_width(col)).sum();
                let avail_pt = ((width_px - 2.0 * PAD_PX - style.align.indent as f32 * 9.0).max(0.0) * 0.75).max(size);
                let font = Font::styled(Font::family_for(&style.font.name), style.font.bold, style.font.italic);
                lines = line_count(&text, avail_pt, size, |c| font.char_width(c));
                // What the print path needs to draw them: its line pitch
                // and its padding, in pixels.
                let drawn_px = (lines as f32 * size * 1.2) / 0.75 + 2.0 * PAD_PX;
                wrapped.push((cell, stored.style, drawn_px, merge));
            }
        }
        // A merged cell fits no row, as in Excel.
        if stated || merge.is_some() {
            continue;
        }
        let line_px = one_line_px(size, default_font, default_px);
        let px = (lines as f32 * line_px).max(if lines > 1 { (lines as f32 * size * 1.2) / 0.75 + 2.0 * PAD_PX } else { 0.0 });
        let entry = need.entry(cell.row).or_insert(default_px);
        *entry = entry.max(px.min(MAX_ROW_PX));
    }
    let heights: Vec<(u32, f32)> = need.into_iter().filter(|(_, px)| *px > default_px + 0.5).map(|(row, px)| (row, px.ceil())).collect();
    let fitted: HashMap<u32, f32> = heights.iter().copied().collect();
    let height_of = |row: u32| fitted.get(&row).copied().unwrap_or_else(|| row_px(row));

    // A text taller than its cell: its first lines show.
    let tops = wrapped
        .into_iter()
        .filter(|(_, style, _, _)| styles.get(*style).align.v != VAlign::Top)
        .filter(|(cell, _, drawn_px, merge)| {
            let (r0, r1) = merge.map_or((cell.row, cell.row), |m| (m.start.row, m.end.row));
            let cell_px: f32 = (r0..=r1).map(height_of).sum();
            *drawn_px > cell_px + 0.5
        })
        .map(|(cell, style, _, _)| (cell, style))
        .collect();
    let mut heights = heights;
    heights.sort_unstable_by_key(|(row, _)| *row);
    (heights, tops, capped)
}

/// The height in pixels Excel gives a row for one line of text of `size`
/// points: 15 pt for Calibri 11, 18.75 for 14, 26.25 for 20 — a line and a
/// quarter of the size, and 1.25 pt — in proportion to the sheet's default
/// height for its default font, which is that rule for the workbook's own
/// font (14.25 pt for the 12-point Song of a Chinese workbook).
fn one_line_px(size: f32, default_font: f32, default_px: f32) -> f32 {
    if size <= default_font {
        return default_px;
    }
    (default_px * (1.25 * size + 1.25) / (1.25 * default_font + 1.25)).round()
}

/// The lines `text` takes at `width` points when set at `size`: each line
/// break starts one, words fold at spaces, and a word wider than the line
/// is cut where it stops fitting — the engine's `wrap_lines`.
/// `char_width` is in thousandths of the size.
fn line_count(text: &str, width: f32, size: f32, char_width: impl Fn(char) -> u16) -> usize {
    /// More lines than any row shows.
    const ENOUGH: usize = 2000;
    let units_of = |s: &str| -> u64 { s.chars().map(|c| u64::from(char_width(c))).sum() };
    let fits = |units: u64| units as f32 * size / 1000.0 <= width;
    let space = units_of(" ");
    let mut lines = 0usize;
    for para in text.split('\n') {
        let para = para.trim_end_matches('\r');
        let mut line_units = 0u64;
        let mut line_chars = 0usize;
        for word in para.split(' ') {
            let word_units = units_of(word);
            if line_chars == 0 {
                line_units = word_units;
                line_chars = word.chars().count();
            } else if fits(line_units + space + word_units) {
                line_units += space + word_units;
                line_chars += 1 + word.chars().count();
            } else {
                lines += 1;
                line_units = word_units;
                line_chars = word.chars().count();
            }
            if !fits(line_units) && line_chars > 1 {
                // The line is one word too long for it (a line that held
                // more would have been broken before the word).
                let (mut units, mut held) = (0u64, 0usize);
                for c in word.chars() {
                    let w = u64::from(char_width(c));
                    if held > 0 && !fits(units + w) {
                        lines += 1;
                        units = 0;
                        held = 0;
                        if lines > ENOUGH {
                            return lines;
                        }
                    }
                    units += w;
                    held += 1;
                }
                line_units = units;
                line_chars = held;
            }
        }
        lines += 1;
        if lines > ENOUGH {
            return lines;
        }
    }
    lines.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_core::Value;
    use gridcraft_model::LineInfo;

    /// Every character half the size wide: ten characters of 10 pt are 50 pt.
    fn half(_: char) -> u16 {
        500
    }

    #[test]
    fn lines_fold_at_spaces_and_breaks() {
        // 10 pt, 5 pt a character, 50 pt wide: ten characters a line.
        assert_eq!(line_count("abcd efgh", 50.0, 10.0, half), 1);
        assert_eq!(line_count("abcd efgh ijkl", 50.0, 10.0, half), 2);
        assert_eq!(line_count("ab\ncd\nef", 50.0, 10.0, half), 3);
        assert_eq!(line_count("", 50.0, 10.0, half), 1);
        // A word of 25 characters is cut into three lines; CJK text, which
        // has no spaces, is such a word.
        assert_eq!(line_count(&"x".repeat(25), 50.0, 10.0, half), 3);
        assert_eq!(line_count(&"字".repeat(25), 50.0, 10.0, half), 3);
        // After a short word, the long one starts its own line.
        assert_eq!(line_count(&format!("ab {}", "x".repeat(25)), 50.0, 10.0, half), 4);
    }

    #[test]
    fn one_line_follows_the_font() {
        // Calibri 11 at 20 px (15 pt): 14 pt is 25 px (18.75 pt), 20 pt is
        // 35 px (26.25 pt).
        assert_eq!(one_line_px(11.0, 11.0, 20.0), 20.0);
        assert_eq!(one_line_px(8.0, 11.0, 20.0), 20.0);
        assert_eq!(one_line_px(14.0, 11.0, 20.0), 25.0);
        assert_eq!(one_line_px(20.0, 11.0, 20.0), 35.0);
    }

    fn book_with(cells: &[(&str, &str, bool, f32)]) -> Workbook {
        let mut book = Workbook::new();
        for (at, text, wrap, size) in cells {
            let mut style = book.styles.get(StyleId::DEFAULT).clone();
            style.align.wrap = *wrap;
            style.font.size = *size;
            let id = book.styles.intern(style);
            let sheet = std::sync::Arc::make_mut(&mut book.sheets[0]);
            let cell = CellRef::parse(at).unwrap();
            sheet.set_value(cell, Value::Text((*text).into()));
            sheet.set_style(cell, id);
        }
        book
    }

    /// Ten words: about ten lines in a column of the default width.
    fn long() -> String {
        "word ".repeat(10).trim_end().to_string()
    }

    #[test]
    fn a_row_without_a_height_is_fitted_and_one_with_a_height_is_not() {
        let text = long();
        let mut book = book_with(&[("A1", "plain", false, 11.0), ("A2", &text, true, 11.0), ("A3", &text, true, 11.0), ("A4", "big", false, 20.0)]);
        let default_px = book.sheets[0].default_row_height;
        std::sync::Arc::make_mut(&mut book.sheets[0]).rows.insert(2, LineInfo { size: Some(40.0), custom: true, ..Default::default() });
        let done = fit(&mut book);
        let sheet = &book.sheets[0];
        assert!(!sheet.rows.contains_key(&0), "a plain row keeps the default");
        let fitted = sheet.rows[&1].size.unwrap();
        assert!(fitted > 4.0 * default_px && fitted < MAX_ROW_PX, "ten words in a default column are several lines: {fitted}");
        assert_eq!(sheet.rows[&2].size, Some(40.0), "a stated height stays");
        assert!(sheet.rows[&3].size.unwrap() > default_px * 1.5, "a larger font makes a taller row");
        assert_eq!(done.fitted, 2);
        // The stated row is too short for its text: the first lines show.
        assert_eq!(done.from_the_top, 1);
        assert_eq!(book.styles.get(sheet.style_id(CellRef::parse("A3").unwrap())).align.v, VAlign::Top);
        assert_eq!(book.styles.get(sheet.style_id(CellRef::parse("A2").unwrap())).align.v, VAlign::Bottom, "a fitted row holds its text");
    }

    #[test]
    fn no_row_is_taller_than_excels_and_a_merged_cell_fits_nothing() {
        let text = "word ".repeat(2000);
        let mut book = book_with(&[("A1", &text, true, 11.0), ("A2", "x", false, 11.0), ("A3", &long(), true, 11.0)]);
        {
            let sheet = std::sync::Arc::make_mut(&mut book.sheets[0]);
            sheet.rows.insert(1, LineInfo { size: Some(900.0), ..Default::default() });
            sheet.merges.push(RangeRef::parse("A3:B3").unwrap());
        }
        let done = fit(&mut book);
        let sheet = &book.sheets[0];
        assert_eq!(sheet.rows[&0].size, Some(MAX_ROW_PX), "fitted up to 409.5 pt");
        assert_eq!(sheet.rows[&1].size, Some(MAX_ROW_PX), "a stated height past it is capped");
        assert!(!sheet.rows.contains_key(&2), "the merged cell's row stays at the default");
        assert_eq!((done.fitted, done.capped), (1, 1));
        // Both overflowing texts start at the top of their cells.
        assert_eq!(done.from_the_top, 2);
    }

    /// An `.xls` says of each row whether its height was set by hand. Excel
    /// keeps that height and fits every other row again, whatever height the
    /// file states (`problems/set02/outputs/rows.md`). The reader carries the
    /// bit as `custom`; a size is not the same thing, since a writer that
    /// fitted the rows itself states a height for each.
    #[test]
    fn a_row_fitted_by_the_writer_is_told_from_one_set_by_hand() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/xls-rows/rows-fit.xls")).unwrap();
        let (book, _) = gridcraft_xlsx::read_xls(&bytes).unwrap();
        let rows = &book.sheets[0].rows;
        let stated = |row: u32| rows.get(&row).is_some_and(|info| info.size.is_some());
        let custom = |row: u32| rows.get(&row).is_some_and(|info| info.custom);
        // Rows 9 to 12 of the sheet: the three fixed at 30 pt, and the merged one.
        assert!((8..12).all(custom), "rows 9 to 12 are set by hand");
        // Rows 3 to 8 and 13: a height LibreOffice fitted, which Excel does not keep.
        assert!([2, 3, 4, 5, 6, 7, 12].iter().all(|row| stated(*row) && !custom(*row)), "a fitted row states a height and is not set by hand");
        // Rows 1, 2 and 14 are at the default height and not recorded.
        assert!([0, 1, 13].iter().all(|row| !stated(*row)));
    }

    /// Line breaks as Excel counts them (`problems/set02/outputs/experiment/experiment.md`):
    /// without wrap a cell is one line whatever it holds; with wrap each line
    /// is one, so is a blank line between two, and so is a break that starts
    /// or ends the text. One word a line, so that nothing turns on how wide
    /// the column is.
    #[test]
    fn line_breaks_without_wrap_are_one_line_and_with_wrap_each_is_one() {
        let mut book = book_with(&[
            ("A1", "alpha\nbeta\ngamma", false, 11.0),
            ("A2", "alpha\nbeta\ngamma", true, 11.0),
            ("A3", "alpha\n\nbeta", true, 11.0),
            ("A4", "alpha\n", true, 11.0),
            ("A5", "\nalpha", true, 11.0),
            ("A6", "alpha", true, 11.0),
        ]);
        let default_px = book.sheets[0].default_row_height;
        fit(&mut book);
        let sheet = &book.sheets[0];
        assert!(!sheet.rows.contains_key(&0), "three lines without wrap are one");
        assert!(!sheet.rows.contains_key(&5), "one line is the default");
        assert_eq!(sheet.rows[&1].size, Some((3.0 * default_px).ceil()));
        assert_eq!(sheet.rows[&2].size, Some((3.0 * default_px).ceil()), "the blank line is a line");
        assert_eq!(sheet.rows[&3].size, Some((2.0 * default_px).ceil()), "a break at the end is a line");
        assert_eq!(sheet.rows[&4].size, Some((2.0 * default_px).ceil()), "a break at the start is a line");
    }

    /// Excel gives no row less than the standard height: one line of a font
    /// smaller than the standard leaves the row as it is.
    #[test]
    fn a_smaller_font_does_not_make_a_shorter_row() {
        let mut book = book_with(&[("A1", "small", false, 8.0), ("A2", "alpha\nbeta", false, 8.0)]);
        let done = fit(&mut book);
        assert_eq!(done, RowsFitted::default());
        assert!(book.sheets[0].rows.is_empty());
    }
}

