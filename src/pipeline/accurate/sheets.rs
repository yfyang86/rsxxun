//! Spreadsheets through gridcraft: its Excel 97-2003 reader and XLSX
//! writer, the default for `.xls` → `.xlsx` since Sprints/S05, and its print
//! layout for `pdf --accurate-mode`.
//!
//! A gridcraft import covers values, formulas, cell formatting, merged
//! cells, column widths, row heights, defined names and data validation.
//! What it leaves behind is put on its workbook here before it is written:
//! comments, pictures, hyperlinks, frozen panes, the autofilter and
//! conditional formats (`pipeline/xls_objects.rs`), and the page setup
//! (`pipeline/xls_page_setup.rs`). Charts are read by no layer and are named
//! in the file's note. gridcraft refuses Excel 5.0/95 (BIFF5) workbooks,
//! encrypted files and files with a damaged compound structure; without
//! `--accurate-mode` the bundled engines convert those (`to_xlsx.rs`).

use std::path::Path;

use anyhow::Context;

/// What a conversion did — surfaces in the per-file timing CSV.
#[derive(Debug, Clone, Default)]
pub struct XlsxReport {
    pub sheets: usize,
    /// Comments, pictures, links, conditional formats, autofilters and
    /// frozen panes carried into the workbook.
    pub objects: crate::pipeline::xls_objects::Grafted,
    /// What the reader found in this workbook that it could not carry.
    /// Shared formulas are expanded up to 262,144 per sheet; past that the
    /// cells keep their cached values, and only such a warning says so.
    pub warnings: Vec<String>,
}

impl std::fmt::Display for XlsxReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} sheets{}", self.sheets, self.objects.describe())?;
        let mut warnings = self.warnings.iter();
        if let Some(first) = warnings.next() {
            write!(f, ", warning: {first}")?;
            if let Some(second) = warnings.next() {
                write!(f, "; {second}")?;
            }
            if warnings.next().is_some() {
                write!(f, " (+{} more)", self.warnings.len() - 2)?;
            }
        }
        Ok(())
    }
}

/// The reader's warnings that are still true of the file written: the
/// overview every import carries is dropped, and so is each warning about
/// something that was carried here after the read.
fn warnings_left(warnings: Vec<String>, objects: &crate::pipeline::xls_objects::Grafted) -> Vec<String> {
    const IMPORT_NOTICE: &str = "Imported from an Excel 97-2003";
    warnings
        .into_iter()
        .filter(|w| !w.starts_with(IMPORT_NOTICE))
        .filter(|w| !(w.starts_with("Hyperlinks in .xls files are not imported") && objects.hyperlinks > 0))
        .filter(|w| !(w.starts_with("Some conditional formatting in .xls files was not imported") && objects.cond_formats > 0))
        .collect()
}

/// Read an Excel 97-2003 workbook with everything this crate carries: the
/// gridcraft import, then the objects and the page setup it leaves behind.
fn read_xls_whole(bytes: &[u8]) -> Result<(gridcraft_model::Workbook, crate::pipeline::xls_objects::Grafted, Vec<String>), gridcraft_xlsx::IoError> {
    let (mut book, report) = gridcraft_xlsx::read_xls(bytes)?;
    let stream = workbook_stream(bytes);
    let objects = crate::pipeline::xls_objects::graft(&mut book, bytes, stream.as_deref());
    if let Some(stream) = &stream {
        crate::pipeline::xls_page_setup::apply(&mut book, &crate::pipeline::xls_page_setup::page_setups(stream));
    }
    let warnings = warnings_left(report.warnings, &objects);
    Ok((book, objects, warnings))
}

/// Convert one legacy `.xls` — or an OpenDocument spreadsheet, by what its
/// bytes are — into `out` (.xlsx) through gridcraft.
pub fn xls_to_xlsx(input: &Path, out: &Path) -> anyhow::Result<XlsxReport> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    if matches!(gridcraft_xlsx::sniff(&bytes), gridcraft_xlsx::Format::Ods) {
        return ods_to_xlsx(input, &bytes, out);
    }
    let (book, objects, warnings) = read_xls_whole(&bytes).with_context(|| format!("reading {}", input.display()))?;
    let xlsx = gridcraft_xlsx::write_xlsx(&book).with_context(|| format!("writing {}", out.display()))?;
    super::super::write_out(out, &xlsx)?;
    Ok(XlsxReport { sheets: book.sheets.len(), objects, warnings })
}

/// An OpenDocument spreadsheet into `out` (.xlsx), through the engine's
/// data-only reader: its sheets, typed values and merged cells are read; a
/// formula is written as the result the file stores (Sprints/S49).
fn ods_to_xlsx(input: &Path, bytes: &[u8], out: &Path) -> anyhow::Result<XlsxReport> {
    let (book, read) = crate::pipeline::to_md::read_workbook(bytes).with_context(|| format!("reading {}", input.display()))?;
    let xlsx = gridcraft_xlsx::write_xlsx(&book).with_context(|| format!("writing {}", out.display()))?;
    super::super::write_out(out, &xlsx)?;
    let mut warnings = vec![ODS_NOT_CARRIED.to_string()];
    warnings.extend(read.warnings);
    Ok(XlsxReport { sheets: book.sheets.len(), objects: Default::default(), warnings })
}

/// What the engine leaves out of an OpenDocument spreadsheet.
const ODS_NOT_CARRIED: &str = "An OpenDocument spreadsheet is read for its data: fonts, fills, borders, pictures and charts are left out, a number format is kept only for a date, a time, a percentage or a currency, and a formula is written as the result the file stores";

/// What a workbook → PDF conversion did.
#[derive(Debug, Clone, Default)]
pub struct WorkbookPdfReport {
    pub pages: usize,
    /// Sheets with a page of their own: the visible ones that hold something.
    pub sheets: usize,
    /// Sheets left out: hidden, or with nothing to print.
    pub sheets_not_printed: usize,
    /// The export stops at this many pages; a workbook that needs more is cut.
    pub cut_at_page_limit: bool,
    /// What the reader found in this workbook that it could not carry.
    pub warnings: Vec<String>,
    pub missing_arabic_font: bool,
    /// Characters outside Windows-1252 drawn without a glyph in the file:
    /// no font of this machine has them (`accurate::fonts`). They are set
    /// in a font the PDF only names, and show where the reader has it;
    /// their text is in the file either way. Every other such character —
    /// CJK, Cyrillic, Greek — is drawn with a glyph the file embeds.
    pub chars_without_glyph: usize,
    /// The families those embedded glyphs come from, when the workbook
    /// needed none of them left empty and some were drawn.
    pub glyph_fonts: Vec<String>,
    /// The faces the Latin text is measured and drawn in, and the fonts of
    /// the workbook for which the machine has none (`accurate::fonts`).
    pub text_fonts: super::fonts::TextFonts,
    /// Rows the file gave no height, fitted to their text; rows capped at
    /// Excel's tallest; cells showing the start of a text taller than they
    /// are (`accurate::rows`).
    pub rows: super::rows::RowsFitted,
    /// Pages widened to the paper's edge for a text past the sheet's last
    /// column, and the cells whose text is cut where the page ends
    /// (`accurate::overflow`).
    pub overflow: super::overflow::Overflow,
    /// Formula cells that had no stored result, calculated before the
    /// sheet was laid out, and those that could not be
    /// (`pipeline::formula_results`).
    pub formulas: crate::pipeline::formula_results::Calculated,
}

impl std::fmt::Display for WorkbookPdfReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} pages, {} sheet(s)", self.pages, self.sheets)?;
        if self.sheets_not_printed > 0 {
            write!(f, ", {} hidden or empty sheet(s) not printed", self.sheets_not_printed)?;
        }
        if self.cut_at_page_limit {
            write!(f, ", cut at {} pages: the workbook has more", gridcraft_engine::cmd::print::MAX_PAGES)?;
        }
        if self.rows.fitted > 0 {
            write!(f, ", {} row(s) fitted to their text", self.rows.fitted)?;
        }
        if self.formulas.results > 0 {
            write!(f, ", {} formula result(s) calculated: the file stores none", self.formulas.results)?;
        }
        if self.formulas.not_calculated > 0 {
            write!(f, ", {} formula(s) with no stored result not calculated (an array, a circle, or past what the calculator is given)", self.formulas.not_calculated)?;
        }
        if self.overflow.cut_at_the_page > 0 {
            write!(f, ", {} cell(s) with text longer than the page: cut at the page's edge, as Excel prints it", self.overflow.cut_at_the_page)?;
        }
        if self.overflow.cut_at_the_column > 0 {
            write!(f, ", {} cell(s) with text longer than the sheet's last column: cut there (the sheet prints its gridlines or headings, is centred, or has a print area)", self.overflow.cut_at_the_column)?;
        }
        if !self.text_fonts.not_found.is_empty() {
            write!(f, ", font not found: {} (measured and drawn in a standard PDF font: numbers may not fit their columns)", self.text_fonts.not_found.join(", "))?;
        }
        if self.chars_without_glyph > 0 {
            let fonts = if self.glyph_fonts.is_empty() { "this machine has no font for them".to_string() } else { format!("not in {}", self.glyph_fonts.join(", ")) };
            write!(f, ", {} character(s) with no glyph in the file ({fonts}): they show where the reader of the PDF has a font for them", self.chars_without_glyph)?;
        }
        if self.missing_arabic_font {
            write!(f, ", some Arabic text not drawn: no Arabic font found")?;
        }
        if let Some(first) = self.warnings.first() {
            write!(f, ", warning: {first}")?;
            if self.warnings.len() > 1 {
                write!(f, " (+{} more)", self.warnings.len() - 1)?;
            }
        }
        Ok(())
    }
}

/// A column's width is a count of digits of the workbook's default font
/// (ECMA-376 §18.3.1.13), and the readers turn it into pixels with the
/// digit of Calibri 11, seven pixels, whatever the font. A workbook set in
/// a font whose digit is eight pixels — Times New Roman 12, the 12-point
/// Song and Ming fonts of Chinese workbooks — then has every column an
/// eighth too narrow, and its numbers print as `####`. For the printed
/// page the widths are put back in the workbook's own digits. (Not for the
/// `.xlsx`: the file stores the count, not the pixels.)
fn columns_in_the_workbooks_digits(book: &mut gridcraft_model::Workbook, digit_px: Option<u32>) {
    /// The digit the readers assume.
    const ASSUMED: f32 = 7.0;
    let Some(digit) = digit_px.filter(|px| (4..=40).contains(px) && *px != ASSUMED as u32) else { return };
    let scale = digit as f32 / ASSUMED;
    for sheet in book.sheets.iter_mut() {
        let sheet = std::sync::Arc::make_mut(sheet);
        // five pixels of a column are its padding, in every font
        let rescale = |px: f32| if px > 5.0 { (px - 5.0) * scale + 5.0 } else { px };
        sheet.default_col_width = rescale(sheet.default_col_width);
        for info in sheet.cols.values_mut() {
            info.size = info.size.map(rescale);
        }
    }
}

/// The Workbook stream of an Excel 97-2003 file, when the bytes are one.
fn workbook_stream(bytes: &[u8]) -> Option<Vec<u8>> {
    if !matches!(gridcraft_xlsx::sniff(bytes), gridcraft_xlsx::Format::Xls) {
        return None;
    }
    let mut cfb = office_oxide::cfb::CfbReader::new(std::io::Cursor::new(bytes)).ok()?;
    let name = if cfb.has_stream("Workbook") { "Workbook" } else { "Book" };
    cfb.open_stream(name).ok()
}

/// Convert one workbook into `out` (.pdf) as the application's Print
/// would: every visible sheet on its own paper and orientation, cells with
/// their widths, fills, borders and number formats, pages broken where the
/// page setup breaks them, headers and footers — gridcraft's print layout
/// and PDF writer. Hidden sheets and sheets with nothing on them have no
/// page. The workbook is read by what its bytes are (`.xls`, `.xlsx`,
/// `.xlsb`, `.ods`), not by its name.
pub fn workbook_to_pdf(input: &Path, out: &Path) -> anyhow::Result<WorkbookPdfReport> {
    use gridcraft_engine::cmd::print::{MAX_PAGES, PrintOptions, layouts, render_pdf};
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    // An Excel 97-2003 workbook comes with its pictures and its page setup,
    // which gridcraft's reader of that format leaves behind (`read_xls_whole`).
    let (mut book, warnings) = if matches!(gridcraft_xlsx::sniff(&bytes), gridcraft_xlsx::Format::Xls) {
        let (book, _, warnings) = read_xls_whole(&bytes).with_context(|| format!("reading {}", input.display()))?;
        (book, warnings)
    } else {
        let (book, report) = crate::pipeline::to_md::read_workbook(&bytes).with_context(|| format!("reading {}", input.display()))?;
        (book, report.warnings)
    };
    // The results of the formulas the file stores none for: a blank cell
    // on the page is not what the application shows (`formula_results`).
    let formulas = crate::pipeline::formula_results::calculate(&mut book);
    // The faces for what the standard fonts lack, before anything is
    // measured: a cell is as wide as the glyphs that will be drawn in it.
    let glyph_fonts = super::fonts::fallback_families();
    let _ = gridcraft_pdf::take_unembedded_chars();
    // And the faces of its Latin text, with the metrics of the workbook's
    // own fonts: for this thread, until the pages are drawn.
    let text_fonts = super::fonts::set_text_fonts(&book);
    struct StandardFontsAgain;
    impl Drop for StandardFontsAgain {
        fn drop(&mut self) {
            gridcraft_pdf::set_text_faces(None);
        }
    }
    let _standard_fonts_again = StandardFontsAgain;
    log::debug!("{}: text fonts {:?}", input.display(), text_fonts);
    columns_in_the_workbooks_digits(&mut book, text_fonts.digit_px);
    // Rows the file gives no height are fitted to their text, in the
    // faces and at the widths just set (Sprints/S22).
    let rows = super::rows::fit(&mut book);
    log::debug!("{}: rows {:?}", input.display(), rows);
    let mut laid_out = layouts(&book, &PrintOptions { all_sheets: true, ..Default::default() });
    let pages: usize = laid_out.iter().map(|sheet| sheet.pages.len()).sum();
    if pages == 0 {
        anyhow::bail!("{}: the workbook has nothing to print: no visible sheet holds a cell or a picture", input.display());
    }
    // A text past the sheet's last column gets the paper's room, as Excel
    // prints it; what is past the edge is counted (Sprints/S48).
    let overflow = super::overflow::widen(&mut book, &mut laid_out);
    let name = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let pdf = render_pdf(&book, &laid_out, &name, &name).map_err(|e| anyhow::anyhow!("rendering {}: {e}", input.display()))?;
    super::super::write_out(out, &pdf.bytes)?;
    Ok(WorkbookPdfReport {
        pages: pdf.pages,
        sheets: laid_out.len(),
        sheets_not_printed: book.sheets.len().saturating_sub(laid_out.len()),
        cut_at_page_limit: pages >= MAX_PAGES,
        warnings: warnings.into_iter().filter(|w| !w.starts_with("Imported from an Excel 97-2003")).collect(),
        missing_arabic_font: pdf.missing_arabic_font,
        chars_without_glyph: gridcraft_pdf::take_unembedded_chars(),
        glyph_fonts: glyph_fonts.to_vec(),
        text_fonts,
        rows,
        overflow,
        formulas,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column of 13 digits is 96 pixels in Calibri's digit and 109 in a
    /// font whose digit is 8 pixels; the 5 pixels of padding do not grow.
    #[test]
    fn columns_are_counted_in_the_workbooks_own_digit() {
        let mut book = gridcraft_model::Workbook::new();
        let sheet = std::sync::Arc::make_mut(&mut book.sheets[0]);
        sheet.default_col_width = 64.0;
        sheet.cols.insert(1, gridcraft_model::LineInfo { size: Some(96.0), ..Default::default() });
        columns_in_the_workbooks_digits(&mut book, Some(8));
        assert!(book.sheets[0].cols[&1].size.is_some_and(|px| (px - 109.0).abs() < 0.01));
        assert!((book.sheets[0].default_col_width - (59.0 * 8.0 / 7.0 + 5.0)).abs() < 0.01);

        // Calibri's own digit, no digit, or a nonsense one: nothing moves.
        for digit in [Some(7), None, Some(0), Some(400)] {
            let mut same = gridcraft_model::Workbook::new();
            let before = same.sheets[0].default_col_width;
            columns_in_the_workbooks_digits(&mut same, digit);
            assert_eq!(same.sheets[0].default_col_width, before, "{digit:?}");
        }
    }
}
