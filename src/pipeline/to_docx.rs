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

/// Parse `.doc`/`.docx` bytes into the anydoc model.
pub fn parse_model(input: &Path, bytes: &[u8]) -> anyhow::Result<anydoc::model::Document> {
    let format = anydoc::Format::from_path(input);
    anydoc::to_document(bytes, format)
        .with_context(|| format!("parsing {}", input.display()))
}

/// Reject inputs whose extension is not in `accepted` for this target
/// (they are reported as skipped, not failed).
pub fn ensure_input_ext(input: &Path, accepted: &[&str], what: &str) -> anyhow::Result<()> {
    let ext = crate::discover::ext_of(input).unwrap_or_default();
    if !accepted.contains(&ext.as_str()) {
        bail!("{} is not a {} file; this target converts legacy {} only", input.display(), accepted[0], what);
    }
    Ok(())
}
