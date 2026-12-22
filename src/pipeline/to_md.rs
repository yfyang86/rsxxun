//! Documents → GitHub-Flavored Markdown + media extraction.
//!
//! Media lands under `<media-root>/<stem>_<hash8>/img-NNN.ext` — original
//! bytes, never re-encoded — and the markdown links to it relatively.
//!
//! Two paths. The default one renders anydoc's model. `--ir-mode` goes
//! through the common IR ([`to_markdown_via_ir`]): docx through wordcraft, a
//! workbook through gridcraft — written sheet by sheet, never held whole — a
//! deck through deckcraft, with each slide's picture, everything else through
//! anydoc; the IR is written as JSON beside the Markdown.

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::cli::RunConfig;
use crate::ir;
use crate::naming;

/// Convert one document into `out` (.md), extracting assets under
/// `media_root`. Returns the number of media files written.
pub fn to_markdown_with_media(
    input: &Path,
    out: &Path,
    media_root: &Path,
    format: &str,
) -> anyhow::Result<usize> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let doc = super::to_docx::parse_model(input, &bytes, format)?;

    let used = crate::render::gfm::collect_assets(&doc);
    let subdir = naming::media_subdir(
        &input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        &naming::hash8(&bytes),
    );
    let doc_media_dir = media_root.join(&subdir);

    // File name per asset (first-use order), link relative to the md file.
    let mut links: HashMap<_, String> = HashMap::new();
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (i, id) in used.iter().enumerate() {
        let Some(asset) = doc.assets.get(id.0) else { continue };
        let name = naming::media_file_name(i + 1, &asset.media_type);
        let path = doc_media_dir.join(&name);
        let rel = naming::relative_to(out, &path);
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        links.insert(*id, rel_str);
        writes.push((path, asset.bytes.clone()));
    }
    let markdown = crate::render::gfm::render(&doc, &links);

    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    for (path, data) in &writes {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(path, data).with_context(|| format!("writing {}", path.display()))?;
    }
    std::fs::write(out, markdown).with_context(|| format!("writing {}", out.display()))?;
    Ok(writes.len())
}

/// What the IR path produced — surfaces in the per-file timing CSV.
#[derive(Debug, Clone, Default)]
pub struct IrReport {
    /// The reader that produced the IR: "wordcraft", "gridcraft" or "anydoc".
    pub engine: &'static str,
    pub blocks: usize,
    pub media: usize,
    /// Features the reader could not carry.
    pub losses: usize,
    /// A workbook: what it held, and how writing it row by row went.
    pub workbook: Option<(ir::sheets::WorkbookStats, Box<crate::tasks::Report>)>,
    /// A deck: how many slides.
    pub slides: usize,
    /// Formula cells that had no stored result and were calculated before
    /// the IR was made (`pipeline::formula_results`).
    pub calculated: usize,
}

impl IrReport {
    pub fn stream(&self) -> Option<&crate::tasks::Report> {
        self.workbook.as_ref().map(|(_, stream)| &**stream)
    }
}

impl std::fmt::Display for IrReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ir: {} engine, ", self.engine)?;
        if let Some((stats, stream)) = &self.workbook {
            write!(f, "{} sheet(s), {} row(s), {} cell(s)", stats.sheets, crate::tasks::thousands(stats.rows), crate::tasks::thousands(stats.cells))?;
            if stats.formulas > 0 {
                write!(f, ", {} formula(s)", crate::tasks::thousands(stats.formulas))?;
            }
            write!(f, "; {stream}")?;
        } else {
            if self.slides > 0 {
                write!(f, "{} slide(s), ", self.slides)?;
            }
            write!(f, "{} blocks", self.blocks)?;
        }
        write!(f, ", {} media", self.media)?;
        if self.calculated > 0 {
            write!(f, ", {} formula result(s) calculated: the file stores none", self.calculated)?;
        }
        if self.losses > 0 {
            write!(f, ", {} feature(s) not carried", self.losses)?;
        }
        Ok(())
    }
}

/// Where a file is written before it is put in its place: `x.md` as
/// `x.md.part`. A conversion that fails leaves nothing behind.
fn staged(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

/// Converts one document into `out` (.md) through the common IR, and
/// writes the IR as JSON beside it (`<stem>.json`: `{"source": …, "ir": …}`).
/// Returns what the IR holds. `--ir-mode`.
pub fn to_markdown_via_ir(
    input: &Path,
    out: &Path,
    media_root: &Path,
    cfg: &RunConfig,
    format: &str,
) -> anyhow::Result<IrReport> {
    use crate::ir;

    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    // A workbook is not held whole: it has its own writer.
    if is_workbook(&format) {
        return to_workbook_via_ir(input, &bytes, out, media_root, cfg, format);
    }
    let target = Target { input, bytes: &bytes, out, media_root, cfg };
    let source = |engine: &'static str| ir::Source {
        name: input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        format: format.to_string(),
        engine: engine.into(),
        mode: "ir".into(),
    };
    // A deck goes through deckcraft: each slide with its picture, its shapes
    // in reading order and its notes. A deck it cannot read goes through
    // anydoc, as everything else does (a strict run fails instead).
    let mut refused: Option<String> = None;
    if is_deck(&format) {
        match super::accurate::deck::read_deck_data(&bytes) {
            Ok((pres, unreadable, notices, charts)) => {
                return to_deck_via_ir(&target, &source("deckcraft"), pres, unreadable, notices, charts);
            }
            Err(reason) if cfg.strict => return Err(reason),
            Err(reason) => {
                log::warn!("deckcraft could not read {}: {reason:#}; reading it with anydoc", input.display());
                refused = Some(format!("{reason:#}"));
            }
        }
    }
    // Word goes through wordcraft, which keeps the most — a `.doc` by the
    // reader `docx` and `pdf` of it use (Sprints/S29) — everything else
    // through anydoc. A document wordcraft cannot read falls back to
    // anydoc; a strict run fails it instead.
    let read = (|| -> anyhow::Result<(ir::Converted, &'static str)> {
        if (format == "doc" && bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1")) || (format == "rtf" && super::accurate::word::is_rtf(&bytes)) {
            match super::accurate::word::read_word(input, &bytes) {
                Ok(doc) => return Ok((ir::from_wordcraft::from_wordcraft(doc, source("wordcraft")), "wordcraft")),
                Err(reason) if cfg.strict => return Err(reason),
                Err(reason) => {
                    log::warn!("wordcraft could not read {}: {reason:#}; reading it with anydoc", input.display());
                    refused = Some(format!("{reason:#}"));
                }
            }
        }
        if format == "docx" {
            match wordcraft_docx::read(&bytes) {
                Ok(doc) => return Ok((ir::from_wordcraft::from_wordcraft(doc, source("wordcraft")), "wordcraft")),
                Err(reason) => {
                    log::warn!("wordcraft could not read {}: {reason}; reading it with anydoc", input.display());
                    refused = Some(format!("{reason}"));
                }
            }
        }
        Ok((ir::from_anydoc::from_anydoc(super::to_docx::parse_model(input, &bytes, format)?, source("anydoc")), "anydoc"))
    })();
    let (converted, engine) = read.map_err(|error: anyhow::Error| match &refused {
        // When anydoc cannot read it either, the first reader's reason is not lost.
        Some(why) => anyhow::anyhow!("the storytold reader could not read it: {why}; anydoc could not either: {error:#}"),
        None => error,
    })?;
    write_converted(&target, converted, engine, 0)
}

/// The decks read into deckcraft's model: PowerPoint 97-2003, PowerPoint
/// 2007 and up, and an OpenDocument presentation (`xxun-odp`).
pub(crate) fn is_deck(format: &str) -> bool {
    matches!(format, "ppt" | "pps" | "pot" | "pptx" | "ppsx" | "potx" | "pptm" | "ppsm" | "potm" | "odp")
}

/// Where a conversion reads and writes: its file, its bytes, its output, the
/// media folder and the run's settings.
struct Target<'a> {
    input: &'a Path,
    bytes: &'a [u8],
    out: &'a Path,
    media_root: &'a Path,
    cfg: &'a RunConfig,
}

/// Converts a deck that deckcraft read into `out` (.md) through the common
/// IR, with the IR as JSON beside it. Each slide carries its picture, as
/// deckcraft draws it, at `--dpi` (none at 0).
fn to_deck_via_ir(
    at: &Target,
    source: &ir::Source,
    pres: deckcraft_model::Presentation,
    unreadable: Vec<String>,
    notices: Vec<String>,
    charts: std::collections::HashMap<deckcraft_model::ShapeId, ir::Chart>,
) -> anyhow::Result<IrReport> {
    let RunConfig { strict, dpi, .. } = *at.cfg;
    if strict && !unreadable.is_empty() {
        anyhow::bail!("{} unreadable slide(s): {}", unreadable.len(), unreadable.join("; "));
    }
    let name = source.name.clone();
    // Pixels per point: a slide is measured in points, 72 to the inch.
    let scale = f64::from(dpi) / 72.0;
    let picture = |index: usize| -> Option<Vec<u8>> {
        if dpi == 0 {
            return None;
        }
        let started = std::time::Instant::now();
        super::accurate::fonts::preload_symbol();
        let options = deckcraft_render::RenderOpts { scale, ..Default::default() };
        let image = deckcraft_render::render_slide(&pres, index, &options);
        log::trace!("{name}: slide {} rendered in {:?}, {} x {} pixels", index + 1, started.elapsed(), image.width, image.height);
        (image.width > 0 && image.height > 0).then(|| image.to_png_at(f64::from(dpi)))
    };
    let slides = pres.slides.len();
    let converted = ir::from_deckcraft::from_deckcraft(&pres, &unreadable, &notices, &picture, &charts, source.clone());
    write_converted(at, converted, "deckcraft", slides)
}

/// Writes a bundle: the media files under <media-root>/<stem>_<hash8>/ and
/// linked relative to the Markdown, the IR beside it, and the Markdown last:
/// its being there says the file is done.
fn write_converted(at: &Target, converted: ir::Converted, engine: &'static str, slides: usize) -> anyhow::Result<IrReport> {
    let Target { input, bytes, out, media_root, cfg } = *at;
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let subdir = naming::media_subdir(&stem, &naming::hash8(bytes));
    let doc_media_dir = media_root.join(&subdir);
    let mut links = HashMap::new();
    let mut writes = Vec::new();
    for (resource, bytes) in converted.bundle.ir.resources.iter().zip(&converted.media) {
        let name = if resource.name.starts_with("slide-") { resource.name.clone() } else { naming::media_file_name(resource.id as usize + 1, &resource.media_type) };
        let path = doc_media_dir.join(&name);
        let rel = naming::relative_to(out, &path).to_string_lossy().replace('\\', "/");
        links.insert(resource.id, rel);
        writes.push((path, bytes.clone()));
    }
    let markdown = crate::render::markdown::render(
        &converted.bundle,
        &links,
        &crate::render::markdown::MarkdownOptions { comments: cfg.comments },
    );
    let report = IrReport { engine, blocks: count_blocks(&converted.bundle), media: writes.len(), losses: converted.bundle.ir.losses.len(), workbook: None, slides, calculated: 0 };
    let json = out.with_extension("json");
    let json_part = staged(&json);
    // Staged: a file whose Markdown was not written has no IR beside it.
    std::fs::write(&json_part, serde_json::to_vec_pretty(&converted.bundle)?)
        .with_context(|| format!("writing {}", json_part.display()))?;
    let written = write_media(&writes).and_then(|()| {
        std::fs::write(out, markdown).with_context(|| format!("writing {}", out.display()))
    });
    match written {
        Ok(()) => std::fs::rename(&json_part, &json).with_context(|| format!("renaming to {}", json.display())),
        Err(error) => {
            let _ = std::fs::remove_file(&json_part);
            Err(error)
        }
    }?;
    Ok(report)
}

/// The formats gridcraft reads that a workbook is written from.
pub(crate) fn is_workbook(format: &str) -> bool {
    matches!(format, "xls" | "xlsx" | "xlsm" | "xltx" | "xltm" | "xlsb" | "ods")
}

/// Reads a workbook with gridcraft, by what the bytes are. A file that is
/// no workbook is refused with what it is: over the 360 workbooks of the
/// POI corpus, 46 are not (damaged compound files, fuzzer cases), and a
/// zip error told nothing.
pub(crate) fn read_workbook(bytes: &[u8]) -> Result<(gridcraft_model::Workbook, gridcraft_xlsx::ReadReport), gridcraft_xlsx::IoError> {
    use gridcraft_xlsx::{Format, IoError};
    match gridcraft_xlsx::sniff(bytes) {
        Format::Xls => gridcraft_xlsx::read_xls(bytes),
        Format::Xlsb => gridcraft_xlsx::read_xlsb(bytes),
        Format::Ods => gridcraft_xlsx::read_ods(bytes).map(|(book, report)| blank_results_of_ods(book, report)),
        Format::Xlsx => gridcraft_xlsx::read_xlsx(bytes),
        Format::Encrypted => Err(IoError::Format("the workbook is password-protected".into())),
        Format::Csv => Err(IoError::Format("a text file, not a workbook: CSV is not read here".into())),
        // A compound file, or nothing the sniffer names, can still be a
        // zip package wrapped in one (`drawings.xls` of the POI corpus is):
        // the OOXML reader opens that. Only when it cannot is the file
        // refused, with what it is.
        Format::LegacyBinary | Format::Unknown => gridcraft_xlsx::read_xlsx(bytes).map_err(|_| {
            IoError::Format(
                match gridcraft_xlsx::sniff(bytes) {
                    Format::LegacyBinary => "a compound file with no Excel workbook stream that can be read, and no package inside: PowerPoint 95 or older, damaged, or another kind of Office file",
                    _ => "not a workbook: neither an OOXML package, an ODS file nor an Excel 97-2003 workbook",
                }
                .into(),
            )
        }),
    }
}

/// What the engine's reader writes in a formula cell of an OpenDocument
/// spreadsheet that stores neither a value nor a text.
const ODS_NO_RESULT: &str = "[Unavailable ODS formula result]";

/// LibreOffice stores a formula whose result is an empty text —
/// `=IF(A1>9;"big";"")` — as a formula with no value at all, and the
/// engine's reader marks such a cell with a line of its own. The
/// application shows a blank cell there: so does this, and the note counts
/// them (a formula whose result was never stored reads the same way).
fn blank_results_of_ods(mut book: gridcraft_model::Workbook, mut report: gridcraft_xlsx::ReadReport) -> (gridcraft_model::Workbook, gridcraft_xlsx::ReadReport) {
    let mut blank = 0usize;
    for sheet in &mut book.sheets {
        let marked: Vec<gridcraft_core::CellRef> = sheet.cells.iter().filter(|(_, cell)| matches!(&cell.value, gridcraft_core::Value::Text(text) if &**text == ODS_NO_RESULT)).map(|(at, _)| at).collect();
        if marked.is_empty() {
            continue;
        }
        let sheet = std::sync::Arc::make_mut(sheet);
        for at in marked {
            if let Some(cell) = sheet.cells.get_mut(at) {
                cell.value = gridcraft_core::Value::Empty;
                blank += 1;
            }
        }
    }
    if blank > 0 {
        for warning in &mut report.warnings {
            if let Some(at) = warning.find(" A formula without either") {
                warning.truncate(at);
            }
        }
        report.warnings.push(format!("{blank} formula(s) with an empty text as their result, or none stored (the file does not tell them apart): left blank"));
    }
    (book, report)
}

/// Below this many rows a pool costs more than it gives: the writer
/// renders inline.
const SMALL_WORKBOOK: u64 = 20_000;

/// Converts a workbook into `out` (.md) through gridcraft and the common
/// IR: written sheet by sheet through a task pool, with the IR as JSON
/// beside it. Nothing is held whole but what the reader read. A workbook
/// that cannot be written — over its budget, stopped — fails with its
/// reason and leaves nothing behind.
fn to_workbook_via_ir(input: &Path, bytes: &[u8], out: &Path, media_root: &Path, cfg: &RunConfig, format: &str) -> anyhow::Result<IrReport> {
    use crate::ir::sheets::SheetSource;
    use crate::render::sheets::{Frame, Outputs, rows_of_work, write_workbook};
    use crate::tasks::{Config as PoolConfig, Pool};

    // The conversion began here: what it took in all is measured from now,
    // and the model's memory from before it was read.
    let begun = std::time::Instant::now();
    let before = crate::tasks::resident_memory();
    let (mut workbook, read) = read_workbook(bytes).with_context(|| format!("reading {}", input.display()))?;
    let name = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // The results of the formulas the file stores none for: the IR shows
    // a cell's value, and a blank is not what the application shows.
    let calculated = super::formula_results::calculate(&mut workbook);
    let mut warnings = read.warnings.clone();
    if calculated.not_calculated > 0 {
        warnings.push(format!("{} formula(s) with no stored result could not be calculated (an array, a circle, or past what the calculator is given)", calculated.not_calculated));
    }
    let mut media = ir::MediaTable::default();
    // The first pass: what each sheet holds, before a row is written.
    let mut source = ir::from_gridcraft::from_gridcraft(&workbook, &warnings, format == "xls", &mut media);
    let rows = rows_of_work(&source);
    let sheets = source.sheets().len();
    // The source keeps the sheets; the rest of what was read can go.
    drop(workbook);
    // The run's threads, and the budget's share for one file.
    let pool = Pool::start(PoolConfig {
        name: name.clone(),
        threads: if rows < SMALL_WORKBOOK { 0 } else { cfg.nthread },
        memory_limit: cfg.mem_limit_bytes_for(cfg.nthread),
        total_rows: rows,
        begun: Some(begun),
        memory_before: before,
    });
    pool.model_loaded().map_err(|cancel| anyhow::anyhow!("{cancel}"))?;
    log::debug!("{name}: {sheets} sheet(s), {} row(s) to write", crate::tasks::thousands(rows));

    /// What the staged writing comes to: the workbook's numbers, and the pictures to write.
    type Staged = (ir::sheets::WorkbookStats, Vec<(PathBuf, Vec<u8>)>);

    let (md_part, json, json_part) = (staged(out), out.with_extension("json"), staged(&out.with_extension("json")));
    let written = (|| -> anyhow::Result<Staged> {
        let mut md = BufWriter::new(std::fs::File::create(&md_part).with_context(|| format!("creating {}", md_part.display()))?);
        let mut json = BufWriter::new(std::fs::File::create(&json_part).with_context(|| format!("creating {}", json_part.display()))?);
        // Pictures under <media-root>/<stem>_<hash8>/, linked relative to the md.
        let subdir = naming::media_subdir(&input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), &naming::hash8(bytes));
        let (mut links, mut writes) = (HashMap::new(), Vec::new());
        for (resource, bytes) in source.resources().iter().zip(&media.bytes) {
            let path = media_root.join(&subdir).join(naming::media_file_name(resource.id as usize + 1, &resource.media_type));
            links.insert(resource.id, naming::relative_to(out, &path).to_string_lossy().replace('\\', "/"));
            writes.push((path, bytes.clone()));
        }
        let (styles, resources) = (source.styles(), source.resources().to_vec());
        let said = ir::Source { name: name.clone(), format: format.to_string(), engine: "gridcraft".into(), mode: "ir".into() };
        let frame = Frame { source: &said, resources: &resources, styles: &styles };
        let stats = write_workbook(&mut source, &frame, &links, &pool, Outputs { markdown: &mut md, json: Some(&mut json) })?;
        md.flush()?;
        json.flush()?;
        Ok((stats, writes))
    })();
    let (stats, writes) = match written {
        Ok(written) => written,
        Err(error) => {
            let stream = pool.finish(Err(format!("{error:#}")));
            let _ = std::fs::remove_file(&md_part);
            let _ = std::fs::remove_file(&json_part);
            log::error!("{name}: not written, {stream}");
            return Err(error);
        }
    };
    let stream = pool.finish(Ok(()));
    // In its place: the IR, the pictures, then the Markdown, whose being
    // there says the file is done.
    std::fs::rename(&json_part, &json).with_context(|| format!("renaming to {}", json.display()))?;
    write_media(&writes)?;
    std::fs::rename(&md_part, out).with_context(|| format!("renaming to {}", out.display()))?;
    Ok(IrReport { engine: "gridcraft", blocks: stats.cells as usize, media: writes.len(), losses: source.losses().len(), workbook: Some((stats, Box::new(stream))), slides: 0, calculated: calculated.results })
}

fn write_media(writes: &[(PathBuf, Vec<u8>)]) -> anyhow::Result<()> {
    for (path, data) in writes {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(path, data).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Blocks of the IR's main flow, lists and quotes included.
fn count_blocks(bundle: &crate::ir::Bundle) -> usize {
    use crate::ir::{Block, BlockKind, Kind};
    fn walk(blocks: &[Block]) -> usize {
        blocks.iter().map(|b| 1 + match &b.kind {
            BlockKind::List(list) => list.items.iter().map(|item| walk(&item.blocks)).sum::<usize>(),
            BlockKind::Table(table) => table.rows.iter().map(|row| row.cells.iter().map(|c| walk(&c.blocks)).sum::<usize>()).sum::<usize>(),
            BlockKind::Quote { children } | BlockKind::Group { children } | BlockKind::Canvas { children } => walk(children),
            BlockKind::Figure(figure) => walk(&figure.caption),
            BlockKind::Field(field) => walk(&field.result),
            _ => 0,
        }).sum()
    }
    match &bundle.ir.kind {
        Kind::Text(text) => walk(&text.body),
        Kind::Flow(blocks) => walk(blocks),
        Kind::Sheets(sheets) => sheets.sheets.iter().map(|s| walk(&s.drawings)).sum(),
        Kind::Slides(slides) => {
            slides.slides.iter().map(|s| walk(&s.blocks) + walk(&s.notes)).sum::<usize>() + slides.backdrops.iter().map(|b| walk(&b.blocks)).sum::<usize>()
        }
    }
}

#[cfg(test)]
mod ods_tests {
    use super::*;
    use gridcraft_core::{CellRef, Value};

    /// The engine's mark for a formula with no stored value is a blank
    /// cell, counted in the note; any other text is left as it is.
    #[test]
    fn a_formula_of_an_ods_with_no_stored_value_is_blank() {
        let mut book = gridcraft_model::Workbook::new();
        {
            let sheet = std::sync::Arc::make_mut(&mut book.sheets[0]);
            sheet.set_value(CellRef::new(0, 0), Value::Text(ODS_NO_RESULT.into()));
            sheet.set_value(CellRef::new(0, 1), Value::Text("kept".into()));
        }
        let mut report = gridcraft_xlsx::ReadReport::default();
        report.warnings.push("Kept as text. A formula without either is marked [Unavailable ODS formula result].".into());
        let (book, report) = blank_results_of_ods(book, report);
        assert!(book.sheets[0].value(CellRef::new(0, 0)).is_empty());
        assert_eq!(book.sheets[0].value(CellRef::new(0, 1)), Value::Text("kept".into()));
        assert_eq!(report.warnings[0], "Kept as text.");
        assert!(report.warnings[1].starts_with("1 formula(s) with an empty text as their result"), "{:?}", report.warnings);
    }
}
