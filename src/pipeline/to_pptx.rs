//! ppt → pptx through deckcraft's PowerPoint 97-2003 reader, with
//! office_oxide's lenient reader for the decks deckcraft refuses.
//!
//! deckcraft is the faster of the two (147 decks of the Apache POI corpus in
//! 0.17 s against 0.22 s) and the one that keeps the deck: shapes keep their
//! positions, groups stay groups, a table is a table (the reader's copy under
//! `crates/xxun-ppt` builds it from the group of rectangles and lines a
//! `.ppt` stores it as), gradients and pattern fills carry
//! over, pictures are written byte for byte. Over 117 POI decks read back with
//! python-pptx (a reader that shares no code with the converter): 212,258
//! characters of slide text against 203,578 for office_oxide, which merges
//! text boxes into placeholders and drops table text; speaker notes equal.
//!
//! Not carried: header/footer text a master defines but the deck does not
//! display (office_oxide appended it as a trailing "Slide Master" slide), and
//! text boxes arrive as fixed-size shapes, so PowerPoint will not grow them
//! with their text.
//!
//! deckcraft refuses 25 of the 147 POI decks: fuzzer-corrupted compound
//! files, two PowerPoint 95-era files, password-protected ones. Outside a
//! strict run those go to office_oxide's lenient reader, which keeps the
//! content but not the layout; the note says `salvaged`. A strict run fails
//! them instead, and takes an unreadable slide as an error.

use std::path::Path;

use anyhow::Context;

use crate::cli::RunConfig;
use crate::pipeline::accurate::deck;

/// What a conversion did — surfaces in the per-file timing CSV.
#[derive(Debug, Clone, Default)]
pub struct PptxReport {
    pub slides: usize,
    pub images: usize,
    /// Slides the file lists but whose objects could not be read.
    pub warnings: usize,
    pub has_macros: bool,
    /// Written by the lenient reader because deckcraft refused the file.
    pub salvaged: bool,
    pub objects: deck::DeckObjects,
    /// The reader's notices (an OpenDocument presentation: what was left
    /// at the content level).
    pub notices: Vec<String>,
}

/// Convert one legacy `.ppt` into `out` (.pptx).
pub fn ppt_to_pptx(input: &Path, out: &Path, cfg: &RunConfig) -> anyhow::Result<PptxReport> {
    // An OpenDocument presentation has no bundled engine: it is read here
    // in both modes (Sprints/S51), and its note says what was left out.
    if let Ok(bytes) = std::fs::read(input)
        && xxun_odp::sniff(&bytes)
    {
        let (pres, notices) = xxun_odp::import(&bytes).with_context(|| format!("reading {}", input.display()))?;
        deck::write_pptx(&pres, out)?;
        return Ok(PptxReport { slides: pres.slides.len(), images: deck::count_pictures(&pres), notices, ..Default::default() });
    }
    match deck::read_legacy(input) {
        Ok((pres, unreadable, objects)) => {
            if cfg.strict && !unreadable.is_empty() {
                anyhow::bail!("{} unreadable slide(s): {}", unreadable.len(), unreadable.join("; "));
            }
            deck::write_pptx(&pres, out)?;
            Ok(PptxReport {
                slides: pres.slides.len(),
                images: deck::count_pictures(&pres),
                warnings: unreadable.len(),
                has_macros: has_macros(input, cfg),
                salvaged: false,
                objects,
                notices: Vec::new(),
            })
        }
        // A strict run does not salvage: a deck the engine cannot read is an error.
        Err(reason) if cfg.strict => Err(reason),
        Err(reason) => {
            let mut report = salvage(input, out)
                .with_context(|| format!("deck engine refused the file: {reason}"))?;
            report.salvaged = true;
            Ok(report)
        }
    }
}

/// office_oxide's lenient reader: it keeps the content (text, tables,
/// pictures, notes) but not the layout.
fn salvage(input: &Path, out: &Path) -> anyhow::Result<PptxReport> {
    let mut options = office_oxide::options::ParseOptions::default();
    options.lazy_pictures = true;

    let doc = super::to_docx::open_bundled(input, Some(&options))
        .with_context(|| format!("opening {}", input.display()))?;
    let report = doc
        .as_ppt()
        .map(|ppt| PptxReport {
            slides: ppt.slides.len(),
            images: ppt.images().len(),
            warnings: ppt.warnings().len(),
            has_macros: ppt.has_macros(),
            salvaged: false,
            objects: deck::DeckObjects::default(),
            notices: Vec::new(),
        })
        .unwrap_or_default();
    doc.save_as(out).with_context(|| format!("writing {}", out.display()))?;
    Ok(report)
}

/// Macro presence keeps the signal of the reader that has one (office_oxide
/// reads the `VBAInfoAtom`); deckcraft does not report it, and a deck's
/// macros are dropped either way.
fn has_macros(input: &Path, cfg: &RunConfig) -> bool {
    let mut options = office_oxide::options::ParseOptions::default();
    options.lazy_pictures = true;
    options.limits.memory_bytes = cfg.mem_limit_bytes();
    super::to_docx::open_bundled(input, Some(&options))
        .ok()
        .and_then(|doc| doc.as_ppt().map(|ppt| ppt.has_macros()))
        .unwrap_or(false)
}

impl std::fmt::Display for PptxReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} slides, {} images{}", self.slides, self.images, self.objects)?;
        if self.warnings > 0 {
            write!(f, ", {} unreadable slide(s)", self.warnings)?;
        }
        if self.has_macros {
            write!(f, ", macros dropped")?;
        }
        if self.salvaged {
            write!(f, ", salvaged: layout not kept")?;
        }
        for n in &self.notices {
            write!(f, "; {n}")?;
        }
        Ok(())
    }
}
