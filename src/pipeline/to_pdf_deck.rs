//! Deck (`.ppt`/`.pptx`) → PDF: office_oxide IR → per-slide Typst pages.
//!
//! Content-level conversion, same fidelity envelope as the docx PDF path:
//! every visible slide's text, tables, pictures and slide background
//! survive; masters, animations, transitions and exact shape geometry are
//! approximated. Speaker notes stay private (never rendered into the
//! audience-visible PDF); hidden slides are skipped.

use std::path::Path;

use anyhow::Context;

use crate::cli::RunConfig;
use crate::pipeline::to_pdf::TypstEnv;
use crate::render::typst_slides;

#[derive(Debug, Clone, Default)]
pub struct DeckPdfReport {
    pub slides: usize,
    pub hidden_slides: usize,
    pub images: usize,
    pub tables: usize,
    pub text_boxes: usize,
}

impl std::fmt::Display for DeckPdfReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} slides", self.slides)?;
        if self.hidden_slides > 0 {
            write!(f, ", {} hidden", self.hidden_slides)?;
        }
        write!(f, ", {} images, {} tables", self.images, self.tables)?;
        if self.text_boxes > 0 {
            write!(f, ", {} text boxes", self.text_boxes)?;
        }
        Ok(())
    }
}

/// Convert one legacy/modern deck into `out` (.pdf), reusing the in-process
/// typst engine (`TypstEnv`) that the doc/docx pdf path already uses.
pub fn deck_to_pdf(
    input: &Path,
    out: &Path,
    cfg: &RunConfig,
    env: &TypstEnv,
) -> anyhow::Result<DeckPdfReport> {
    // Same admission policy as the pptx path: strict-mode rejection and
    // memory bounded by the worker's budget share. Pictures load eagerly:
    // to_ir materializes every picture anyway, and with lazy mode the
    // per-slide resolution table is never populated, so pictures would
    // surface with no bytes at all.
    let mut options = office_oxide::options::ParseOptions::default();
    options.lazy_pictures = false;
    if cfg.strict {
        options.on_incomplete = office_oxide::options::OnIncomplete::Error;
        options.limits = office_oxide::limits::Limits::strict();
    }
    options.limits.memory_bytes = cfg.mem_limit_bytes();

    let doc = office_oxide::Document::open_with(input, &options)
        .with_context(|| format!("opening {}", input.display()))?;
    let ir = doc.to_ir();

    let (source, image_files, stats) = typst_slides::deck_to_typst(&ir);
    let files: std::collections::HashMap<String, Vec<u8>> = image_files.into_iter().collect();
    let pdf = match env.compile_to_pdf(source.clone(), files) {
        Ok(pdf) => pdf,
        Err(e) => {
            // Leave the generated source next to the output for diagnosis.
            let dump = out.with_extension("typ");
            let _ = std::fs::write(&dump, &source);
            return Err(e.context(format!(
                "compiling {} deck slides (typst source: {})",
                stats.slides,
                dump.display()
            )));
        }
    };
    super::write_out(out, &pdf)?;
    Ok(DeckPdfReport {
        slides: stats.slides,
        hidden_slides: stats.hidden_slides,
        images: stats.images_embedded,
        tables: stats.tables,
        text_boxes: stats.text_boxes,
    })
}
