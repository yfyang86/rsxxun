//! Input discovery: positional paths, `--input-file` manifests, recursive
//! directory walks, de-duplication, and per-file content hashes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

/// One discovered input, with the identity used for output naming.
#[derive(Debug, Clone)]
pub struct InputFile {
    /// Canonicalized path.
    pub path: PathBuf,
    /// File stem (no extension).
    pub stem: String,
    /// First 8 hex chars of the BLAKE3 hash of the file's bytes.
    pub hash8: String,
    /// File size in bytes.
    pub size: u64,
}

/// Gather inputs from positional args plus the manifest, if any.
///
/// Directories are walked recursively (symlinks not followed) collecting
/// files whose extension names a convertible Office format (doc, docx, xls,
/// ppt, pps, pot), case-insensitively. Paths are
/// canonicalized and de-duplicated; the result is sorted so runs are
/// deterministic regardless of manifest order.
pub fn discover(inputs: &[PathBuf], manifest: Option<&Path>) -> anyhow::Result<Vec<InputFile>> {
    discover_with(inputs, manifest, &[])
}

/// [`discover`], where directory walks also take the files whose extension
/// is in `more` — what one target alone converts (`xlsx` for `md --ir-mode`).
pub fn discover_with(inputs: &[PathBuf], manifest: Option<&Path>, more: &[&str]) -> anyhow::Result<Vec<InputFile>> {
    let mut found: Vec<PathBuf> = Vec::new();
    let more: Vec<String> = more.iter().map(|ext| ext.to_ascii_lowercase()).collect();
    for p in inputs {
        expand(p, &more, &mut found)?;
    }
    if let Some(manifest_path) = manifest {
        let base = manifest_path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let text = std::fs::read_to_string(manifest_path)
            .with_context(|| format!("reading manifest {}", manifest_path.display()))?;
        for (n, line) in text.lines().enumerate() {
            // Full-line comments and ` # inline` comments (space-hash) are
            // ignored; a '#' glued to a path character stays part of it.
            let line = match line.find(" #") {
                Some(i) => line[..i].trim(),
                None => line.trim(),
            };
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let p = Path::new(line);
            let resolved = if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
            expand(&resolved, &more, &mut found)
                .with_context(|| format!("manifest line {}: {}", n + 1, line))?;
        }
    }

    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut files = Vec::new();
    for p in found {
        let canonical = p.canonicalize().unwrap_or(p);
        if !seen.insert(canonical.clone()) {
            continue;
        }
        let meta = match std::fs::metadata(&canonical) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }
        let stem = canonical
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "doc".into());
        let bytes = std::fs::read(&canonical)
            .with_context(|| format!("hashing {}", canonical.display()))?;
        files.push(InputFile {
            hash8: crate::naming::hash8(&bytes),
            stem,
            size: meta.len(),
            path: canonical,
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Add `path` to `out`: a file as-is, a directory via recursive walk.
fn expand(path: &Path, more: &[String], out: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("stating {}", path.display()))?;
    if meta.is_file() {
        out.push(path.to_path_buf());
    } else if meta.is_dir() {
        walk(path, more, out)?;
    } else {
        bail!("{} is neither a file nor a directory", path.display());
    }
    Ok(())
}

fn walk(dir: &Path, more: &[String], out: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("reading directory {}", dir.display()))?;
    let mut subdirs = Vec::new();
    for entry in entries {
        let entry =
            entry.with_context(|| format!("reading directory entry in {}", dir.display()))?;
        let ft = entry.file_type().context("file type")?;
        if ft.is_symlink() {
            continue; // untrusted traversal: never follow links
        }
        let path = entry.path();
        if ft.is_dir() {
            subdirs.push(path);
        } else if ft.is_file() && (has_office_ext(&path) || ext_of(&path).is_some_and(|ext| more.contains(&ext))) {
            out.push(path);
        }
    }
    subdirs.sort();
    for d in subdirs {
        walk(&d, more, out)?;
    }
    Ok(())
}

/// Directory walks collect every format some target can convert.
pub fn has_office_ext(path: &Path) -> bool {
    ext_of(path).is_some_and(|e| {
        matches!(e.as_str(), "doc" | "docx" | "rtf" | "xls" | "ppt" | "pptx" | "pps" | "pot")
    })
}

/// Lower-cased extension without the dot.
pub fn ext_of(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_with_comments_and_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(docs.join("sub")).unwrap();
        std::fs::write(docs.join("a.docx"), b"placeholder-a").unwrap();
        std::fs::write(docs.join("sub").join("b.DOC"), b"placeholder-b").unwrap();
        std::fs::write(docs.join("ignore.txt"), b"nope").unwrap();
        let manifest = tmp.path().join("list.txt");
        std::fs::write(
            &manifest,
            "# comment\n\ndocs\n./docs/a.docx # duplicate via dir\n",
        )
        .unwrap();

        let files = discover(&[], Some(&manifest)).unwrap();
        let names: Vec<String> =
            files.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["a.docx", "b.DOC"]);
        assert_eq!(files[0].hash8, crate::naming::hash8(b"placeholder-a"));
    }

    #[test]
    fn dedupes_and_skips_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("x.docx");
        std::fs::write(&f, b"123").unwrap();
        let files = discover(&[f.clone(), f.clone()], None).unwrap();
        assert_eq!(files.len(), 1);
    }
}
