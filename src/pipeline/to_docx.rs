//! doc → docx via office_oxide's native Word 97 reader and OOXML writer.

use std::path::Path;

use anyhow::{Context, bail};
use office_oxide::Document;

use crate::cli::RunConfig;

/// Convert one legacy `.doc` into `out` (.docx). Bounded by the worker's
/// share of the global memory budget; pictures stay deflated until used.
pub fn doc_to_docx(input: &Path, out: &Path, cfg: &RunConfig) -> anyhow::Result<()> {
    let mut options = office_oxide::options::ParseOptions::default();
    options.lazy_pictures = true;
    if cfg.strict {
        options.on_incomplete = office_oxide::options::OnIncomplete::Error;
        options.limits = office_oxide::limits::Limits::strict();
    }
    options.limits.memory_bytes = cfg.mem_limit_bytes();

    let doc = Document::open_with(input, &options)
        .with_context(|| format!("opening {}", input.display()))?;
    doc.save_as(out)
        .with_context(|| format!("writing {}", out.display()))?;
    Ok(())
}

/// Parse a document's bytes into the anydoc model. `format` is what the
/// file is, as [`crate::discover::format_of`] names it: its bytes where
/// its name lies, and its name where that knows nothing more
/// (Sprints/S48). anydoc's own detection opened every package to tell a
/// truthful name what it is.
pub fn parse_model(input: &Path, bytes: &[u8], format: &str) -> anyhow::Result<anydoc::model::Document> {
    let format = match format {
        "doc" => Some(anydoc::Format::Doc),
        "docx" => Some(anydoc::Format::Docx),
        "rtf" => Some(anydoc::Format::Rtf),
        "pdf" => Some(anydoc::Format::Pdf),
        "ppt" => Some(anydoc::Format::Ppt),
        "pptx" => Some(anydoc::Format::Pptx),
        "xls" | "xlsx" => Some(anydoc::Format::Excel),
        "odt" => Some(anydoc::Format::Odt),
        "ods" => Some(anydoc::Format::Ods),
        "odp" => Some(anydoc::Format::Odp),
        _ => None,
    }
    .or_else(|| anydoc::Format::from_path(input));
    anydoc::to_document(bytes, format)
        .with_context(|| format!("parsing {}", input.display()))
}

/// Reject inputs whose extension is not in `accepted` for this target
/// (they are reported as skipped, not failed).
pub fn ensure_input_ext(input: &Path, accepted: &[&str]) -> anyhow::Result<()> {
    let ext = crate::discover::ext_of(input).unwrap_or_default();
    if !accepted.contains(&ext.as_str()) {
        bail!("{} is not a {} file; this target converts from {}", input.display(), accepted[0], accepted.iter().map(|a| format!(".{a}")).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}
