//! xls → xlsx.
//!
//! Hybrid engine, because no single pure-Rust crate is lossless on both
//! sides of this conversion (measured on real workbooks — see
//! `examples/xls_engines.rs`):
//!
//! | survives into the .xlsx      | rxls  | office_oxide |
//! |------------------------------|-------|--------------|
//! | cell styles (fonts/XFs)      | yes   | no           |
//! | column widths / row heights  | yes   | no           |
//! | formulas                     | yes   | no           |
//! | merged cells                 | (a)   | yes          |
//! | pictures                     | no    | yes          |
//!
//! (a) rxls keeps *read* merges apart from *authoring* merges on purpose
//! (so extraction never drops cells); promoting them is one loop.
//!
//! So: rxls carries the workbook (values, types, styles, geometry, formulas,
//! merges), and office_oxide's IR conversion is the fallback when rxls
//! cannot open or write a file (e.g. very old BIFF variants).

use std::path::Path;

use anyhow::Context;

/// What a conversion did — surfaces in the per-file timing CSV.
#[derive(Debug, Clone, Default)]
pub struct XlsxReport {
    pub engine: &'static str,
    pub sheets: usize,
    pub cells: usize,
    pub formulas: usize,
    pub merges: usize,
    pub images: usize,
    /// Pictures found but not placed (grouped shapes, missing anchor/slot).
    pub images_unplaced: usize,
    /// Pictures in a format OOXML cannot embed (EMF/WMF/…).
    pub images_unsupported: usize,
    /// Hyperlinks re-attached to their cells.
    pub hyperlinks: usize,
    pub fell_back_from_error: Option<String>,
    /// The writer's validator rejected the workbook and the package was
    /// recovered (forbidden control characters scrubbed from the XML).
    pub recovered: Option<String>,
}

/// Convert one legacy `.xls` into `out` (.xlsx).
pub fn xls_to_xlsx(input: &Path, out: &Path) -> anyhow::Result<XlsxReport> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    match rxls::Workbook::open(&bytes) {
        Ok(wb) => match rxls_engine(wb, &bytes, out) {
            Ok(report) => Ok(report),
            Err(e) => {
                // A workbook rxls reads but refuses to write (validator
                // rejection): office_oxide still produces a usable file.
                let mut report = oxide_engine(input, out)?;
                report.fell_back_from_error = Some(format!("{e:#}"));
                Ok(report)
            }
        },
        Err(e) => {
            let mut report = oxide_engine(input, out)
                .with_context(|| format!("rxls: {e}; office_oxide fallback also failed"))?;
            report.fell_back_from_error = Some(format!("rxls open: {e}"));
            Ok(report)
        }
    }
}

/// Value-bearing cells present in a written package: `<c>` elements that
/// carry `<v>` (shared, literal, numeric, boolean, error) or inline strings.
fn count_value_cells(bytes: &[u8]) -> anyhow::Result<usize> {
    let mut reader = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| anyhow::anyhow!("reopening written package: {e}"))?;
    let mut count = 0usize;
    for i in 0..reader.len() {
        use std::io::Read;
        let mut entry = reader.by_index(i).map_err(|e| anyhow::anyhow!("{e}"))?;
        let name = entry.name().unwrap_or_default().to_string();
        if !(name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")) {
            continue;
        }
        let mut xml = String::new();
        entry.read_to_string(&mut xml).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut in_cell = false;
        let mut has_value = false;
        for tag in xml.split('<').skip(1) {
            if let Some(rest) = tag.strip_prefix('c') {
                in_cell = rest.starts_with(' ') || rest.starts_with('>');
                has_value = false;
            } else if in_cell && (tag.starts_with("v>") || tag.starts_with("v ") || tag.starts_with("is>")) {
                has_value = true;
            } else if in_cell && tag.starts_with("/c") {
                count += has_value as usize;
                in_cell = false;
            }
        }
    }
    Ok(count)
}

fn rxls_engine(mut wb: rxls::Workbook, bytes: &[u8], out: &Path) -> anyhow::Result<XlsxReport> {
    sanitize_properties(&mut wb.properties);

    let mut report = XlsxReport { engine: "rxls", ..Default::default() };
    report.sheets = wb.sheets.len();
    for sheet in &mut wb.sheets {
        for (_, _, cell) in sheet.cells() {
            report.cells += 1;
            if matches!(cell, rxls::Cell::Formula { .. }) {
                report.formulas += 1;
            }
        }
        report.images += sheet.images().len();
        // Merges are injected into the package after writing (see
        // `inject_merges`): promoting them through `Sheet::merge` makes the
        // writer drop every cell a range covers — and its validator rejects
        // the workbook outright when such cells exist.
        report.merges += sheet.merged_ranges().len();
        report.hyperlinks += sheet.hyperlinks().len();
    }
    place_pictures(&mut wb, bytes, &mut report);
    let (bytes, recovered) = write_package(&wb)?;
    // Post-write guard: the writer can silently drop cells (one adversarial
    // POI workbook lost 97% of its values this way). Count the value-bearing
    // cells actually in the package and refuse the output when a large share
    // is missing — the office_oxide fallback keeps values.
    let written = count_value_cells(&bytes)?;
    if written * 5 < report.cells {
        anyhow::bail!(
            "rxls wrote {written} of {} cell values; refusing a silently lossy package",
            report.cells
        );
    }
    report.recovered = recovered;
    let bytes = inject_merges_and_hyperlinks(bytes, &wb.sheets)?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, &bytes).with_context(|| format!("writing {}", out.display()))?;
    Ok(report)
}

fn oxide_engine(input: &Path, out: &Path) -> anyhow::Result<XlsxReport> {
    let mut report = XlsxReport { engine: "office_oxide", ..Default::default() };
    let doc = super::to_docx::open_bundled(input, None)
        .with_context(|| format!("opening {}", input.display()))?;
    if let Some(xls) = doc.as_xls() {
        report.sheets = xls.sheets.len();
        report.images = xls.images().len();
        report.cells = xls
            .sheets
            .iter()
            .map(|s| s.rows.iter().map(|row| row.iter().filter(|c| !matches!(c, office_oxide::xls::CellValue::Empty)).count()).sum::<usize>())
            .sum();
    }
    // A fallback that reads no cells would write an empty workbook that
    // still looks converted — refuse instead of losing the data silently.
    if report.sheets > 0 && report.cells == 0 {
        anyhow::bail!(
            "no cell content could be read by either engine \
             (the legacy file uses a record layout both readers reject)"
        );
    }
    doc.save_as(out).with_context(|| format!("writing {}", out.display()))?;
    Ok(report)
}

/// Recover picture positions from the Workbook stream and anchor the
/// pictures on their sheets.
fn place_pictures(wb: &mut rxls::Workbook, bytes: &[u8], report: &mut XlsxReport) {
    let Ok(mut cfb) = office_oxide::cfb::CfbReader::new(std::io::Cursor::new(bytes)) else {
        return;
    };
    let stream = if cfb.has_stream("Workbook") {
        cfb.open_stream("Workbook")
    } else {
        cfb.open_stream("Book")
    };
    let Ok(stream) = stream else { return };
    let found = super::xls_pictures::pictures(&stream);
    let placed = found.placed.len();
    for pic in found.placed {
        let Some(sheet) = wb.sheets.get_mut(pic.sheet) else {
            report.images_unplaced += 1;
            continue;
        };
        sheet.add_image(rxls::Image {
            data: pic.data,
            format: if pic.format == office_oxide::xls::ImageFormat::Png {
                rxls::ImageFmt::Png
            } else {
                rxls::ImageFmt::Jpeg
            },
            from: (pic.row_top as u32, pic.col_left),
            to: Some((pic.row_bottom as u32, pic.col_right)),
        });
    }
    report.images += placed;
    report.images_unplaced += found.unplaced;
    report.images_unsupported += found.unsupported;
}

/// Write the workbook, tolerating the one validator rejection a reader
/// cannot avoid: text carried over from the legacy file (data-validation
/// prompts, hyperlink tooltips, …) may hold control characters that XML
/// forbids and that no public API can edit away. The package is then
/// written unchecked and the characters scrubbed from the XML parts.
fn write_package(wb: &rxls::Workbook) -> anyhow::Result<(Vec<u8>, Option<String>)> {
    match wb.to_xlsx_checked() {
        Ok(bytes) => Ok((bytes, None)),
        Err(e) if e.to_string().contains("XML-forbidden") => {
            let raw = wb.to_xlsx();
            let (clean, removed) = scrub_xml_controls(raw)?;
            Ok((
                clean,
                Some(format!(
                    "recovered: {} forbidden character(s) scrubbed ({e})",
                    removed
                )),
            ))
        }
        Err(e) => Err(anyhow::anyhow!("{e}")),
    }
}

/// Remove XML-forbidden control characters (and the non-characters
/// U+FFFE/U+FFFF) from every XML part of a package. Returns the rebuilt
/// package and how many characters were removed.
fn scrub_xml_controls(bytes: Vec<u8>) -> anyhow::Result<(Vec<u8>, usize)> {
    let mut reader = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice()))
        .map_err(|e| anyhow::anyhow!("reopening written package: {e}"))?;
    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    let mut writer = zip::ZipWriter::new(&mut cursor);
    let opts: zip::write::FileOptions<'_, '_, ()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut removed = 0usize;
    for i in 0..reader.len() {
        use std::io::Read;
        let mut entry = reader.by_index(i).map_err(|e| anyhow::anyhow!("{e}"))?;
        let name = entry.name().unwrap_or_default().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| anyhow::anyhow!("{e}"))?;
        if name.ends_with(".xml") || name.ends_with(".rels") {
            if std::str::from_utf8(&data).is_ok() {
                let before = data.len();
                data.retain(|b| !is_forbidden(*b));
                // Multi-byte encodings of U+FFFE/U+FFFF: EF BF BE / EF BF BF.
                let text = unsafe { std::str::from_utf8_unchecked(&data) };
                let cleaned: Vec<u8> = text.replace(['\u{FFFE}', '\u{FFFF}'], "").into_bytes();
                removed += before.saturating_sub(cleaned.len());
                data = cleaned;
            }
        }
        writer.start_file(name, opts).map_err(|e| anyhow::anyhow!("{e}"))?;
        std::io::Write::write_all(&mut writer, &data).map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    writer.finish().map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok((out, removed))
}

/// XML 1.0 allows only tab, newline and carriage return below 0x20; no
/// byte of a UTF-8 multi-byte sequence falls in that range, so a byte-wise
/// test is exact for well-formed UTF-8.
fn is_forbidden(b: u8) -> bool {
    matches!(b, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F)
}

/// Worksheet elements that must follow `<mergeCells>` in schema order
/// (ECMA-376 CT_Worksheet). The block is inserted before the first one
/// present, else right before `</worksheet>`.
const AFTER_MERGE_CELLS: &[&str] = &[
    "<phoneticPr", "<conditionalFormatting", "<dataValidations", "<hyperlinks", "<printOptions",
    "<pageMargins", "<pageSetup", "<headerFooter", "<rowBreaks", "<colBreaks",
    "<customProperties", "<cellWatches", "<ignoredErrors", "<smartTags", "<drawing",
    "<legacyDrawing", "<picture", "<oleObjects", "<controls", "<webPublishItems",
    "<tableParts", "<extLst",
];

fn col_letter(mut c: u16) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (c % 26) as u8) as char);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s
}

/// Add to each worksheet of a freshly written .xlsx package the structures
/// rxls keeps apart from its authoring model when *reading* a workbook:
/// `<mergeCells>` and `<hyperlinks>` (with their relationships). Injecting
/// them after writing keeps every covered cell intact — promoting merges
/// through `Sheet::merge` makes the writer drop the cells a range covers,
/// and read hyperlinks have no authoring counterpart.
fn inject_merges_and_hyperlinks(bytes: Vec<u8>, sheets: &[rxls::Sheet]) -> anyhow::Result<Vec<u8>> {
    if !sheets.iter().any(|s| !s.merged_ranges().is_empty() || !s.hyperlinks().is_empty()) {
        return Ok(bytes);
    }
    // The package is small relative to the workbook it was built from:
    // rewrite it in memory so sheet parts and relationship parts can be
    // edited in any order.
    let mut reader = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice()))
        .map_err(|e| anyhow::anyhow!("reopening written package: {e}"))?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(reader.len());
    for i in 0..reader.len() {
        use std::io::Read;
        let mut entry = reader.by_index(i).map_err(|e| anyhow::anyhow!("{e}"))?;
        let name = entry.name().unwrap_or_default().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| anyhow::anyhow!("{e}"))?;
        entries.push((name, data));
    }
    // Hyperlink relationships to add, by sheet index.
    let mut rels_needed: Vec<Vec<(String, String)>> = vec![Vec::new(); sheets.len()];
    for (name, data) in entries.iter_mut() {
        let Some(idx) = sheet_index(name, "xl/worksheets/sheet", ".xml") else { continue };
        let Some(sheet) = sheets.get(idx) else { continue };
        let mut xml = String::from_utf8_lossy(data).into_owned();
        let ranges = sheet.merged_ranges();
        if !ranges.is_empty() {
            xml = insert_before(&xml, &merge_block(ranges), AFTER_MERGE_CELLS);
        }
        let links = sheet.hyperlinks();
        if !links.is_empty() {
            // CT_Hyperlinks is a bare container (no count attribute).
            let mut block = String::from("<hyperlinks>");
            for (n, (row, col, url)) in links.iter().enumerate() {
                let id = format!("rIdLink{}", n + 1);
                block.push_str(&format!(
                    "<hyperlink ref=\"{}{}\" r:id=\"{id}\"/>",
                    col_letter(*col),
                    row + 1
                ));
                rels_needed[idx].push((id, xml_escape(url)));
            }
            block.push_str("</hyperlinks>");
            xml = insert_before(&xml, &block, AFTER_HYPERLINKS);
        }
        *data = xml.into_bytes();
    }
    // Relationship parts: extend the sheet's existing part or add one.
    for (idx, links) in rels_needed.iter().enumerate() {
        if links.is_empty() {
            continue;
        }
        let extra: String = links
            .iter()
            .map(|(id, url)| {
                format!(
                    "<Relationship Id=\"{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{url}\" TargetMode=\"External\"/>"
                )
            })
            .collect();
        let rels_name = format!("xl/worksheets/_rels/sheet{}.xml.rels", idx + 1);
        match entries.iter_mut().find(|(n, _)| *n == rels_name) {
            Some((_, data)) => {
                let xml = String::from_utf8_lossy(data).into_owned();
                let merged = xml.replace("</Relationships>", &format!("{extra}</Relationships>"));
                *data = merged.into_bytes();
            }
            None => entries.push((
                rels_name,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{extra}</Relationships>"
                )
                .into_bytes(),
            )),
        }
    }

    let mut rebuilt = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut rebuilt);
    let mut writer = zip::ZipWriter::new(&mut cursor);
    let opts: zip::write::FileOptions<'_, '_, ()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in &entries {
        writer.start_file(name.clone(), opts).map_err(|e| anyhow::anyhow!("{e}"))?;
        std::io::Write::write_all(&mut writer, data).map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    writer.finish().map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(rebuilt)
}

/// Index of the workbook part named `<prefix>N<suffix>` (N is 1-based).
fn sheet_index(name: &str, prefix: &str, suffix: &str) -> Option<usize> {
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
}

/// `<mergeCells>` for `ranges` (0-based inclusive rectangles).
fn merge_block(ranges: &[(u32, u16, u32, u16)]) -> String {
    let mut block = format!("<mergeCells count=\"{}\">", ranges.len());
    for (r0, c0, r1, c1) in ranges {
        block.push_str(&format!(
            "<mergeCell ref=\"{}{}:{}{}\"/>",
            col_letter(*c0),
            r0 + 1,
            col_letter(*c1),
            r1 + 1
        ));
    }
    block.push_str("</mergeCells>");
    block
}

/// Worksheet elements that must follow `<hyperlinks>` in schema order.
const AFTER_HYPERLINKS: &[&str] = &[
    "<printOptions", "<pageMargins", "<pageSetup", "<headerFooter", "<rowBreaks", "<colBreaks",
    "<customProperties", "<cellWatches", "<ignoredErrors", "<smartTags", "<drawing",
    "<legacyDrawing", "<picture", "<oleObjects", "<controls", "<webPublishItems",
    "<tableParts", "<extLst",
];

/// Insert `block` before the first element of `tags` present in `xml`, else
/// before `</worksheet>`.
fn insert_before(xml: &str, block: &str, tags: &[&str]) -> String {
    let pos = tags
        .iter()
        .filter_map(|tag| xml.find(tag))
        .min()
        .or_else(|| xml.rfind("</worksheet>"))
        .unwrap_or(xml.len());
    format!("{}{}{}", &xml[..pos], block, &xml[pos..])
}

/// Escape a string for an XML attribute value.
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn sanitize_properties(props: &mut rxls::DocProperties) {
    fn clean(s: &mut Option<String>) {
        if let Some(v) = s {
            if v.chars().any(|c| (c.is_control() && !matches!(c, '\n' | '\r' | '\t')) || c == '\u{FFFE}' || c == '\u{FFFF}') {
                *v = v
                    .chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
                    .filter(|c| *c != '\u{FFFE}' && *c != '\u{FFFF}')
                    .collect();
            }
            if v.trim().is_empty() {
                *s = None;
            }
        }
    }
    clean(&mut props.title);
    clean(&mut props.subject);
    clean(&mut props.creator);
    clean(&mut props.keywords);
    clean(&mut props.description);
    clean(&mut props.last_modified_by);
    clean(&mut props.company);
    clean(&mut props.created);
}

impl std::fmt::Display for XlsxReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} engine: {} sheets, {} cells, {} formulas, {} merges, {} images",
            self.engine, self.sheets, self.cells, self.formulas, self.merges, self.images
        )?;
        if self.hyperlinks > 0 {
            write!(f, ", {} hyperlinks", self.hyperlinks)?;
        }
        if self.images_unplaced > 0 {
            write!(f, ", {} unplaced", self.images_unplaced)?;
        }
        if self.images_unsupported > 0 {
            write!(f, ", {} unsupported format", self.images_unsupported)?;
        }
        if let Some(why) = &self.fell_back_from_error {
            write!(f, " (fallback: {why})")?;
        }
        if let Some(why) = &self.recovered {
            write!(f, " [{why}]")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_letters() {
        assert_eq!(col_letter(0), "A");
        assert_eq!(col_letter(25), "Z");
        assert_eq!(col_letter(26), "AA");
        assert_eq!(col_letter(51), "AZ");
        assert_eq!(col_letter(52), "BA");
        assert_eq!(col_letter(701), "ZZ");
        assert_eq!(col_letter(702), "AAA");
    }

    #[test]
    fn merge_block_goes_before_elements_that_follow_it() {
        let ranges = [(0u32, 0u16, 1u32, 2u16), (4, 1, 4, 3)];
        let xml = "<worksheet><sheetData/><pageMargins/></worksheet>";
        let out = insert_before(xml, &merge_block(&ranges), AFTER_MERGE_CELLS);
        assert_eq!(
            out,
            r#"<worksheet><sheetData/><mergeCells count="2"><mergeCell ref="A1:C2"/><mergeCell ref="B5:D5"/></mergeCells><pageMargins/></worksheet>"#
        );
    }

    #[test]
    fn merge_block_falls_back_to_end_of_worksheet() {
        let out = insert_before("<worksheet><sheetData/></worksheet>", &merge_block(&[(0, 0, 0, 0)]), AFTER_MERGE_CELLS);
        assert!(out.contains(r#"<mergeCells count="1"><mergeCell ref="A1:A1"/>"#));
        assert!(out.ends_with("</mergeCells></worksheet>"));
    }

    #[test]
    fn elements_between_sheetdata_and_merges_stay_before_it() {
        // autoFilter precedes mergeCells in schema order.
        let out = insert_before(
            "<worksheet><sheetData/><autoFilter ref=\"A1:B2\"/><hyperlinks/></worksheet>",
            &merge_block(&[(0, 0, 1, 1)]),
            AFTER_MERGE_CELLS,
        );
        let filter = out.find("<autoFilter").unwrap();
        let merges = out.find("<mergeCells").unwrap();
        let links = out.find("<hyperlinks").unwrap();
        assert!(filter < merges && merges < links, "{out}");
    }

    #[test]
    fn forbidden_control_bytes() {
        assert!(is_forbidden(0x00));
        assert!(is_forbidden(0x1F));
        assert!(!is_forbidden(b'\t'));
        assert!(!is_forbidden(b'\n'));
        assert!(!is_forbidden(b'\r'));
        assert!(!is_forbidden(b' '));
        assert!(!is_forbidden(0xC3)); // UTF-8 lead byte
    }

    #[test]
    fn value_cells_are_counted_from_the_package() {
        let mut cursor = std::io::Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut cursor);
        let opts: zip::write::FileOptions<'_, '_, ()> = Default::default();
        w.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
        use std::io::Write;
        w.write_all(
            br#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="B1" s="3"/><c r="C1"><v>2</v></c><c r="D1" t="inlineStr"><is><t>x</t></is></c></row></sheetData></worksheet>"#,
        )
        .unwrap();
        w.start_file("xl/theme/theme1.xml", opts).unwrap();
        w.write_all(b"<theme/>").unwrap();
        w.finish().unwrap();
        assert_eq!(count_value_cells(&cursor.into_inner()).unwrap(), 3);
    }

    #[test]
    fn properties_lose_nul_padding() {
        let mut props = rxls::DocProperties::new();
        props.creator = Some("Yang\u{0}\u{0}\u{0}".into());
        props.title = Some(" \u{0} ".into());
        sanitize_properties(&mut props);
        assert_eq!(props.creator.as_deref(), Some("Yang"));
        assert_eq!(props.title, None);
    }

    #[test]
    fn scrub_removes_forbidden_bytes_from_xml_parts_only() {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut cursor);
        let opts: zip::write::FileOptions<'_, '_, ()> = Default::default();
        w.start_file("xl/a.xml", opts).unwrap();
        w.write_all(b"<t>a\0b</t>").unwrap();
        w.start_file("xl/media/blob.bin", opts).unwrap();
        w.write_all(&[0u8, 1, 0x1F]).unwrap();
        w.finish().unwrap();
        let (clean, removed) = scrub_xml_controls(cursor.into_inner()).unwrap();
        assert_eq!(removed, 1);
        let mut r = zip::ZipArchive::new(std::io::Cursor::new(clean.as_slice())).unwrap();
        use std::io::Read;
        let mut xml = String::new();
        r.by_name("xl/a.xml").unwrap().read_to_string(&mut xml).unwrap();
        assert_eq!(xml, "<t>ab</t>");
        let mut bin = Vec::new();
        r.by_name("xl/media/blob.bin").unwrap().read_to_end(&mut bin).unwrap();
        assert_eq!(bin, vec![0u8, 1, 0x1F], "binary parts are untouched");
    }
}
