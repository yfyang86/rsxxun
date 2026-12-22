//! Decks in accurate mode: deckcraft's PowerPoint 97-2003 reader, OOXML
//! writer and slide renderer.
//!
//! On a dense diagram deck, compared with the file PowerPoint saves from the
//! same source, text boxes land within 0.002 in of PowerPoint's positions
//! and no text is lost. Over 117 decks of the Apache POI corpus, read back
//! with python-pptx (a reader that shares no code with the converter):
//! 212,258 characters of slide text against 203,578 for the default engine,
//! which merges text boxes into placeholders and drops table text; speaker
//! notes equal. Pictures are written byte for byte.
//!
//! What does not carry: header/footer text a master defines but the deck
//! does not display (the default engine appends it as a trailing "Slide
//! Master" slide), and text boxes arrive as fixed-size shapes, so
//! PowerPoint will not grow them with their text.
//!
//! PDF pages are rendered pictures under a layer of selectable text, CJK
//! included, so the file is larger than a typeset PDF and grows with the
//! square of `--pdf-dpi`. Hidden slides are skipped; speaker notes are
//! never rendered.

use std::path::Path;

use anyhow::Context;

use deckcraft_model::Presentation;

use crate::cli::RunConfig;

/// What a pptx conversion did — surfaces in the per-file timing CSV.
#[derive(Debug, Clone, Default)]
pub struct PptxReport {
    pub slides: usize,
    pub images: usize,
    /// Slides the file lists but whose objects could not be read.
    pub unreadable_slides: usize,
    pub objects: DeckObjects,
    /// What the reader says it did not carry: of an OpenDocument
    /// presentation, what was left at the content level (Sprints/S51).
    pub notices: Vec<String>,
}

impl std::fmt::Display for PptxReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} slides, {} images{}", self.slides, self.images, self.objects)?;
        if self.unreadable_slides > 0 {
            write!(f, ", {} unreadable slide(s)", self.unreadable_slides)?;
        }
        for n in &self.notices {
            write!(f, "; {n}")?;
        }
        Ok(())
    }
}

/// What a deck holds beside its slides' text and pictures, for its note.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeckObjects {
    /// Runs of text and shapes that carry a link.
    pub links: usize,
    /// Charts and embedded sheets whose data the file holds: the `.pptx`
    /// keeps the picture of each, `md --ir-mode` its numbers.
    pub embedded: usize,
}

impl std::fmt::Display for DeckObjects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.links > 0 {
            write!(f, ", {} link(s)", self.links)?;
        }
        if self.embedded > 0 {
            write!(f, ", {} chart(s) or sheet(s) kept as pictures (their data: md --ir-mode)", self.embedded)?;
        }
        Ok(())
    }
}

/// The linked runs and shapes of a deck.
pub(crate) fn count_links(pres: &Presentation) -> usize {
    fn within(shapes: &[deckcraft_model::Shape]) -> usize {
        shapes
            .iter()
            .map(|shape| {
                usize::from(shape.click.is_some())
                    + shape.text.iter().flat_map(|text| &text.paragraphs).flat_map(|p| &p.runs).filter(|run| run.props.link.is_some()).count()
                    + match &shape.kind {
                        deckcraft_model::ShapeKind::Group { children, .. } => within(children),
                        deckcraft_model::ShapeKind::Table(table) => {
                            table.rows.iter().flat_map(|row| &row.cells).flat_map(|cell| &cell.text.paragraphs).flat_map(|p| &p.runs).filter(|run| run.props.link.is_some()).count()
                        }
                        _ => 0,
                    }
            })
            .sum()
    }
    pres.slides.iter().map(|slide| within(&slide.shapes)).sum()
}

/// Read a legacy deck with deckcraft. Returns the slides the file lists
/// but whose objects could not be read, and what the deck holds beside
/// its slides.
pub(crate) fn read_legacy(input: &Path) -> anyhow::Result<(Presentation, Vec<String>, DeckObjects)> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let (pres, unreadable, embedded) = xxun_ppt::import_with_objects(&bytes)
        .with_context(|| format!("reading {}", input.display()))?;
    let objects = DeckObjects { links: count_links(&pres), embedded: embedded.len() };
    Ok((pres, unreadable, objects))
}

/// Write a deck as `.pptx`.
pub(crate) fn write_pptx(pres: &Presentation, out: &Path) -> anyhow::Result<()> {
    let pptx = deckcraft_pptx::export(pres).with_context(|| format!("writing {}", out.display()))?;
    super::super::write_out(out, &pptx)
}

/// Convert one legacy `.ppt` into `out` (.pptx) through deckcraft. This is
/// accurate mode; the default `pptx` target uses the same reader for every
/// deck deckcraft can read (`pipeline::to_pptx`).
pub fn ppt_to_pptx(input: &Path, out: &Path, cfg: &RunConfig) -> anyhow::Result<PptxReport> {
    let (pres, unreadable, objects, notices) = read_deck_any(input)?;
    reject_unreadable(&unreadable, cfg)?;
    write_pptx(&pres, out)?;
    Ok(PptxReport {
        slides: pres.slides.len(),
        images: count_pictures(&pres),
        unreadable_slides: unreadable.len(),
        objects,
        notices,
    })
}

/// [`read_legacy`], and first an OpenDocument presentation, by its bytes
/// (Sprints/S51): there is no bundled engine for it, so both modes read it
/// here. Returns the reader's notices with it.
pub(crate) fn read_deck_any(input: &Path) -> anyhow::Result<(Presentation, Vec<String>, DeckObjects, Vec<String>)> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    if xxun_odp::sniff(&bytes) {
        let (pres, notices) = xxun_odp::import(&bytes).with_context(|| format!("reading {}", input.display()))?;
        let objects = DeckObjects::default();
        return Ok((pres, Vec::new(), objects, notices));
    }
    let (pres, unreadable, embedded) = xxun_ppt::import_with_objects(&bytes).with_context(|| format!("reading {}", input.display()))?;
    let objects = DeckObjects { links: count_links(&pres), embedded: embedded.len() };
    Ok((pres, unreadable, objects, Vec::new()))
}

/// What a deck → PDF conversion did.
#[derive(Debug, Clone, Default)]
pub struct DeckPdfReport {
    /// Pages written: every slide that is not hidden.
    pub slides: usize,
    pub hidden_slides: usize,
    /// Slides the file lists but whose objects could not be read.
    pub unreadable_slides: usize,
    /// The reader's notices (an OpenDocument presentation: what was left
    /// at the content level).
    pub notices: Vec<String>,
}

impl std::fmt::Display for DeckPdfReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} slides", self.slides)?;
        if self.hidden_slides > 0 {
            write!(f, ", {} hidden", self.hidden_slides)?;
        }
        if self.unreadable_slides > 0 {
            write!(f, ", {} unreadable", self.unreadable_slides)?;
        }
        for n in &self.notices {
            write!(f, "; {n}")?;
        }
        Ok(())
    }
}

/// Convert one legacy or modern deck into `out` (.pdf), one page per
/// visible slide.
pub fn deck_to_pdf(input: &Path, out: &Path, cfg: &RunConfig) -> anyhow::Result<DeckPdfReport> {
    // (the operators of an equation's preview: `fonts::preload_symbol`)
    if let Some(family) = super::fonts::preload_symbol() {
        log::debug!("Symbol is drawn in {family}");
    }
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let (pres, unreadable, notices) = read_deck_report(&bytes)
        .with_context(|| format!("reading {}", input.display()))?;
    reject_unreadable(&unreadable, cfg)?;
    let options = xxun_deck_pdf::PdfOptions { dpi: cfg.pdf_dpi, ..Default::default() };
    let pdf = xxun_deck_pdf::export(&pres, &options)
        .with_context(|| format!("rendering {}", input.display()))?;
    super::super::write_out(out, &pdf)?;
    Ok(DeckPdfReport {
        slides: pres.slides.iter().filter(|slide| !slide.hidden).count(),
        hidden_slides: pres.slides.iter().filter(|slide| slide.hidden).count(),
        unreadable_slides: unreadable.len(),
        notices,
    })
}

/// [`read_deck`], also returning the reader's notices: what the OOXML
/// reader repaired, and what the legacy reader does not read at all.
pub(crate) fn read_deck_report(bytes: &[u8]) -> anyhow::Result<(Presentation, Vec<String>, Vec<String>)> {
    // Only what is not carried at all is said in the note of a deck; what
    // the OOXML reader repaired goes to the Markdown's.
    read_deck_data(bytes).map(|(pres, unreadable, notices, _)| (pres, unreadable, notices.into_iter().filter(|n| n.starts_with(ODP_NOTICE)).collect()))
}

/// How the notice of an OpenDocument presentation begins.
pub(crate) const ODP_NOTICE: &str = "Imported from an OpenDocument presentation";

/// The table of numbers an embedded object holds, as a chart of the IR:
/// the first row names the categories, the first cell of each later row a
/// series. A Microsoft Graph datasheet is read by the deck reader; an
/// embedded Excel workbook by gridcraft, its first sheet that holds a cell.
fn embedded_chart(object: &xxun_ppt::Embedded) -> Option<crate::ir::Chart> {
    use crate::ir::CellValue;
    use xxun_ppt::DataCell;
    /// Rows and columns of an embedded sheet carried into the Markdown.
    const MAX_ROWS: usize = 500;
    const MAX_COLS: usize = 64;
    let rows: Vec<Vec<CellValue>> = if let Some(workbook) = &object.workbook {
        let (book, _) = gridcraft_xlsx::read_xls(workbook).ok()?;
        let sheet = book.sheets.iter().find(|sheet| sheet.cells.iter().next().is_some())?;
        let mut rows: Vec<Vec<CellValue>> = Vec::new();
        for (at, cell) in sheet.cells.iter() {
            let (row, col) = (at.row as usize, at.col as usize);
            if row >= MAX_ROWS || col >= MAX_COLS {
                continue;
            }
            if rows.len() <= row {
                rows.resize_with(row + 1, Vec::new);
            }
            if rows[row].len() <= col {
                rows[row].resize(col + 1, CellValue::Empty);
            }
            rows[row][col] = match &cell.value {
                gridcraft_core::Value::Number(n) => CellValue::Number(*n),
                gridcraft_core::Value::Text(text) => CellValue::Text(text.to_string()),
                gridcraft_core::Value::Bool(b) => CellValue::Bool(*b),
                gridcraft_core::Value::Empty => CellValue::Empty,
                gridcraft_core::Value::Error(error) => CellValue::Error(error.as_str().to_string()),
                other => CellValue::Text(other.display()),
            };
        }
        rows
    } else {
        object
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| match cell {
                        DataCell::Empty => CellValue::Empty,
                        DataCell::Number(n) => CellValue::Number(*n),
                        DataCell::Text(text) => CellValue::Text(text.clone()),
                    })
                    .collect()
            })
            .collect()
    };
    let text = |cell: Option<&CellValue>| match cell {
        Some(CellValue::Text(text)) => text.clone(),
        Some(CellValue::Number(n)) => format!("{n}"),
        _ => String::new(),
    };
    let mut rows = rows.into_iter().filter(|row| row.iter().any(|cell| !matches!(cell, CellValue::Empty)));
    let head = rows.next()?;
    let width = head.len().max(1);
    let categories: Vec<String> = (1..width).map(|col| text(head.get(col))).collect();
    let mut series: Vec<crate::ir::Series> = rows
        .map(|row| crate::ir::Series { name: text(row.first()), points: (1..row.len().max(width)).map(|col| row.get(col).cloned().unwrap_or(CellValue::Empty)).collect() })
        .collect();
    // A sheet of one row is its own only series.
    if series.is_empty() {
        series.push(crate::ir::Series { name: text(head.first()), points: head.iter().skip(1).cloned().collect() });
    }
    let kind = match (&object.workbook, object.chart) {
        (Some(_), _) => "Embedded sheet".to_string(),
        (None, Some(kind)) => kind.to_string(),
        (None, None) => "Chart".to_string(),
    };
    Some(crate::ir::Chart { kind, title: None, categories, series })
}

/// [`read_deck_report`], and the data of the charts and sheets embedded
/// in a legacy deck, by the shape that shows each.
pub(crate) fn read_deck_data(bytes: &[u8]) -> anyhow::Result<(Presentation, Vec<String>, Vec<String>, std::collections::HashMap<deckcraft_model::ShapeId, crate::ir::Chart>)> {
    // An OpenDocument presentation: by its bytes, before the zip reader of
    // OOXML takes it for a damaged package (Sprints/S51).
    if xxun_odp::sniff(bytes) {
        let (pres, notices) = xxun_odp::import(bytes)?;
        return Ok((pres, Vec::new(), notices, std::collections::HashMap::new()));
    }
    if xxun_ppt::sniff(bytes) {
        let (pres, unreadable, embedded) = xxun_ppt::import_with_objects(bytes)?;
        let charts: std::collections::HashMap<_, _> = embedded.iter().filter_map(|object| Some((object.shape, embedded_chart(object)?))).collect();
        let mut notices = vec!["Imported from a PowerPoint 97-2003 deck: comments, animations and slide transitions are not read from it.".to_string()];
        if embedded.len() > charts.len() {
            notices.push(format!("{} embedded sheet(s) or chart(s) whose data could not be read: the picture of each is kept.", embedded.len() - charts.len()));
        }
        return Ok((pres, unreadable, notices, charts));
    }
    if deckcraft_pptx::is_encrypted(bytes) {
        anyhow::bail!("the presentation is password-protected");
    }
    // A compound file with no presentation the legacy reader opens: older
    // than PowerPoint 97, or damaged. Said so, not as a zip error: 24 of the
    // 115 decks of the POI corpus are such files.
    if bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        anyhow::bail!("a compound file with no PowerPoint 97-2003 presentation in it that the reader opens: PowerPoint 95 or older, or damaged");
    }
    let (pres, unreadable, notices) = deckcraft_pptx::import_report(bytes)?;
    Ok((pres, unreadable, notices, std::collections::HashMap::new()))
}

/// A strict run takes an unreadable slide as an error; otherwise it is only
/// reported.
fn reject_unreadable(unreadable: &[String], cfg: &RunConfig) -> anyhow::Result<()> {
    if cfg.strict && !unreadable.is_empty() {
        anyhow::bail!("{} unreadable slide(s): {}", unreadable.len(), unreadable.join("; "));
    }
    Ok(())
}

/// Pictures on the slides: picture shapes, the ones inside groups, and
/// shapes filled with a picture.
pub(crate) fn count_pictures(pres: &Presentation) -> usize {
    fn within(shapes: &[deckcraft_model::Shape]) -> usize {
        shapes
            .iter()
            .map(|shape| match &shape.kind {
                deckcraft_model::ShapeKind::Picture { .. } => 1,
                deckcraft_model::ShapeKind::Group { children, .. } => within(children),
                _ => usize::from(matches!(shape.fill, Some(deckcraft_model::Fill::Picture(..)))),
            })
            .sum()
    }
    pres.slides.iter().map(|slide| within(&slide.shapes)).sum()
}
