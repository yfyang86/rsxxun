//! Collision-safe naming for outputs and extracted media.
//!
//! Batch runs convert many files whose stems repeat (`report.doc` from ten
//! different directories). Every derived name therefore carries a short
//! content hash: deterministic across runs, unique across inputs.

use std::path::{Component, Path, PathBuf};

/// First 8 hex chars of the BLAKE3 hash of `bytes`.
pub fn hash8(bytes: &[u8]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(bytes);
    h.finalize().to_hex()[..8].to_string()
}

/// File-system-safe stem: keep alphanumerics, `-`, `_`, `.`; collapse the
/// rest; cap the length so paths stay readable and inside OS limits.
pub fn sanitize_stem(stem: &str) -> String {
    let mut out = String::with_capacity(stem.len().min(60));
    let mut last_sep = false;
    for c in stem.chars() {
        let keep = c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
        if keep {
            out.push(c);
            last_sep = false;
        } else if !last_sep && !out.is_empty() {
            out.push('_');
            last_sep = true;
        }
        if out.chars().count() >= 60 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c: char| c == '_' || c == '.').to_string();
    if trimmed.is_empty() { "doc".into() } else { trimmed }
}

/// Sub-folder name under the media root for one document's assets:
/// `{sanitized-stem}_{hash8}` — stable, collision-proof, idempotent.
pub fn media_subdir(stem: &str, hash8: &str) -> String {
    format!("{}_{}", sanitize_stem(stem), hash8)
}

/// Media file name: `img-001.png`, extension derived from the MIME type.
/// (A video or an audio clip keeps the `img-` prefix and its own extension.)
/// Unknown types keep their bytes under `.bin` (never re-encoded).
pub fn media_file_name(index: usize, media_type: &str) -> String {
    let ext = match media_type.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
        "image/gif" => "gif",
        "image/bmp" | "image/x-bmp" | "image/x-ms-bmp" => "bmp",
        "image/tiff" | "image/tif" | "image/x-tiff" => "tiff",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/x-emf" | "image/emf" => "emf",
        "image/x-wmf" | "image/wmf" | "application/x-msmetafile" => "wmf",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/x-msvideo" => "avi",
        "video/x-ms-wmv" => "wmv",
        "video/webm" => "webm",
        "video/mpeg" => "mpeg",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/midi" => "mid",
        _ => "bin",
    };
    format!("img-{index:03}.{ext}")
}

/// Relative path from the directory holding `from_file` to `target`, when
/// both are absolute. Falls back to the absolute `target` when they sit on
/// different roots (e.g. different volumes).
pub fn relative_to(from_file: &Path, target: &Path) -> PathBuf {
    let from_dir = from_file.parent().unwrap_or(Path::new("/"));
    let from: Vec<_> = from_dir.components().collect();
    let to: Vec<_> = target.components().collect();

    let mut common = 0;
    while common < from.len()
        && common < to.len()
        && from[common] == to[common]
        && matches!(from[common], Component::Normal(_) | Component::RootDir)
    {
        common += 1;
    }
    if common == 0 {
        return target.to_path_buf();
    }

    let mut parts = Vec::new();
    for _ in common..from.len() {
        parts.push("..".to_string());
    }
    for part in &to[common..] {
        if let Component::Normal(p) = part {
            parts.push(p.to_string_lossy().into_owned());
        }
    }
    parts.iter().collect::<PathBuf>()
}

/// Decide output file names for a whole batch up front so duplicates are
/// resolved deterministically: first come keeps the plain stem, later ones
/// with the same stem get `_{hash8}` appended.
pub fn assign_outputs<'a>(
    inputs: &'a [crate::discover::InputFile],
    out_dir: &Path,
    ext: &str,
) -> Vec<PathBuf> {
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    inputs
        .iter()
        .map(|f| {
            let stem = sanitize_stem(&f.stem);
            let name = if taken.insert(stem.clone()) {
                stem
            } else {
                // Different files sharing a stem: disambiguate by content
                // hash; identical copies (same hash) get a counter suffix.
                let base = format!("{stem}_{}", f.hash8);
                let mut name = base.clone();
                let mut n = 2u32;
                while !taken.insert(name.clone()) {
                    name = format!("{base}_{n}");
                    n += 1;
                }
                name
            };
            out_dir.join(format!("{name}.{ext}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash8_is_stable_and_short() {
        let h = hash8(b"hello");
        assert_eq!(h.len(), 8);
        assert_eq!(h, hash8(b"hello"));
        assert_ne!(h, hash8(b"world"));
    }

    #[test]
    fn sanitize_keeps_readability() {
        assert_eq!(sanitize_stem("Quarterly Report 2026!"), "Quarterly_Report_2026");
        assert_eq!(sanitize_stem("///"), "doc");
        let long = "x".repeat(300);
        assert!(sanitize_stem(&long).chars().count() <= 60);
    }

    #[test]
    fn media_names() {
        assert_eq!(media_file_name(1, "image/png"), "img-001.png");
        assert_eq!(media_file_name(12, "image/jpeg"), "img-012.jpg");
        assert_eq!(media_file_name(3, "application/octet-stream"), "img-003.bin");
        assert_eq!(media_subdir("My Doc", "abcd1234"), "My_Doc_abcd1234");
    }

    #[test]
    fn relpath_walks_up_and_down() {
        let md = Path::new("/data/out/docs/report.md");
        let media = Path::new("/data/out/media/r_abc/img-001.png");
        assert_eq!(
            relative_to(md, media),
            PathBuf::from("../media/r_abc/img-001.png")
        );
        let other = Path::new("/elsewhere/x.png");
        // Walking up past the common root is valid: three levels up from
        // /data/out/docs reaches /, then down into elsewhere.
        assert_eq!(relative_to(md, other), PathBuf::from("../../../elsewhere/x.png"));
    }
}
