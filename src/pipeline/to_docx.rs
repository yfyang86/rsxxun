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

    let doc = open_bundled(input, Some(&options))
        .with_context(|| format!("opening {}", input.display()))?;
    doc.save_as(out)
        .with_context(|| format!("writing {}", out.display()))?;
    Ok(())
}

/// Open a file with the bundled engine. The engine picks its reader by the
/// file's extension: an Office 97-2003 file under a name it does not know —
/// a `.wps`, an `.et`, a `.dps`, or any name that lies — is handed to it as
/// what its bytes are (`discover::format_of`), so that what it salvages of
/// a `.doc` it salvages of the same bytes under another name.
pub(crate) fn open_bundled(input: &Path, options: Option<&office_oxide::options::ParseOptions>) -> anyhow::Result<Document> {
    let named = crate::discover::ext_of(input).unwrap_or_default();
    let format = match crate::discover::format_of(input).as_deref() {
        Ok("doc") => Some(office_oxide::DocumentFormat::Doc),
        Ok("xls") => Some(office_oxide::DocumentFormat::Xls),
        Ok("ppt") => Some(office_oxide::DocumentFormat::Ppt),
        _ => None,
    };
    match format {
        Some(format) if !["doc", "xls", "ppt", "pps", "pot"].contains(&named.as_str()) => {
            let reader = std::io::BufReader::new(std::fs::File::open(input)?);
            Ok(match options {
                Some(options) => Document::from_reader_with(reader, format, options)?,
                None => Document::from_reader(reader, format)?,
            })
        }
        _ => Ok(match options {
            Some(options) => Document::open_with(input, options)?,
            None => Document::open(input)?,
        }),
    }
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
