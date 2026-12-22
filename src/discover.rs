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

/// Directory walks collect every format some target can convert. A file
/// WPS Office named its own way (`.wps`, `.et`, `.dps`) is taken too: what
/// it is, its bytes say when it is converted (Sprints/S49).
pub fn has_office_ext(path: &Path) -> bool {
    ext_of(path).is_some_and(|e| {
        matches!(e.as_str(), "doc" | "docx" | "rtf" | "xls" | "ppt" | "pptx" | "pps" | "pot" | "wps" | "et" | "dps" | "odt" | "ods" | "odp")
    })
}

/// Lower-cased extension without the dot.
pub fn ext_of(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

/// The signature of every Office 97-2003 file: a compound file.
const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// The formats this crate reads, as `format_of` names them.
pub const FORMATS: &[&str] = &["doc", "docx", "rtf", "xls", "xlsx", "ppt", "pptx", "pdf", "odt", "ods", "odp"];

/// The format a file is read as, written as its extension would be (lower
/// case, no dot): the one its bytes name where they name one of
/// `FORMATS`, else the one its extension names. A name that lies is common
/// in the wild — a `.docx` saved as `.doc`, a `.pptx` as `.ppt`, an RTF as
/// a `.doc` — and a reader that goes by the name fails the file or strips
/// it. What a container holds is read from the container itself: the
/// streams of a compound file's root storage, the content types of a
/// package (anydoc's detection). A package whose name is that of a package
/// is not opened further, a compound file is opened for its directory
/// only, and a truthful name costs one kilobyte of reading.
pub fn format_of(path: &Path) -> anyhow::Result<String> {
    use anydoc::Format;
    const LEGACY: &[&str] = &["doc", "xls", "ppt", "pps", "pot"];
    const PACKAGE: &[&str] = &["docx", "docm", "dotx", "xlsm", "xlsx", "xlsb", "xltm", "xltx", "pptx", "ppsx", "pptm", "potx", "odt", "ods", "odp", "epub"];
    let named = ext_of(path).unwrap_or_default();
    // A kilobyte is all anydoc's detection needs of a file that is neither
    // a compound file nor a package: an RTF opens the file, and a PDF
    // names itself in its first kilobyte.
    use std::io::Read;
    let mut head = vec![0u8; 1024];
    let mut file = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let n = file.read(&mut head).with_context(|| format!("reading {}", path.display()))?;
    head.truncate(n);
    let by_name = |found: Option<Format>, bytes: &[u8]| match found {
        Some(Format::Doc) => "doc".into(),
        Some(Format::Docx) => "docx".into(),
        Some(Format::Ppt) => "ppt".into(),
        Some(Format::Pptx) => "pptx".into(),
        Some(Format::Rtf) => "rtf".into(),
        Some(Format::Pdf) => "pdf".into(),
        // OpenDocument (Sprints/S49): a template of a kind reads as the kind.
        Some(Format::Odt) => "odt".into(),
        Some(Format::Ods) => "ods".into(),
        Some(Format::Odp) => "odp".into(),
        // The workbooks are one family to the routes; which of the two this
        // target converts from, the bytes say, as its reader tells them.
        Some(Format::Excel) => {
            if matches!(gridcraft_xlsx::sniff(bytes), gridcraft_xlsx::Format::Xls) { "xls" } else { "xlsx" }.into()
        }
        _ => named.clone(),
    };
    if head.starts_with(&OLE_MAGIC) {
        // The directory of a compound file, from the file.
        return Ok(match root_storage_streams(&mut file) {
            Some(format) => format.into(),
            None if LEGACY.contains(&named.as_str()) => named,
            None => by_name(Format::from_bytes(&std::fs::read(path).with_context(|| format!("reading {}", path.display()))?), &head),
        });
    }
    if head.starts_with(b"PK\x03\x04") {
        if PACKAGE.contains(&named.as_str()) {
            return Ok(named);
        }
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        return Ok(by_name(Format::from_bytes(&bytes), &bytes));
    }
    Ok(by_name(Format::from_bytes(&head), &head))
}

/// The Office format the streams of a compound file's root storage name,
/// as anydoc's own detection reads them ([MS-DOC] `WordDocument`, [MS-PPT]
/// `PowerPoint Document`, [MS-XLS] `Workbook` or `Book`; a producer may
/// write them in any case): the first of them in the directory's order. A
/// stream of a storage inside the root (an embedded object's `Workbook`)
/// says nothing about the file. `None`: the file could not be opened as a
/// compound file, or its root holds no such stream.
///
/// Read through the crate anydoc reads compound files with (`cfb`), from
/// the first megabyte of the file, which holds the table of sectors and
/// the directory of most files: one read, where opening the file itself
/// seeks and reads for every sector. A file that keeps them further in —
/// some writers put the directory last — is opened from the disk. What the
/// crate opens from a prefix it has checked whole: nothing it read lay
/// beyond the prefix, so the answer is the file's.
fn root_storage_streams(file: &mut std::fs::File) -> Option<&'static str> {
    use std::io::{Read, Seek, SeekFrom};
    let mut prefix = vec![0u8; 1 << 20];
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut n = 0;
    while n < prefix.len() {
        let read = file.read(&mut prefix[n..]).ok()?;
        if read == 0 {
            break;
        }
        n += read;
    }
    prefix.truncate(n);
    match cfb::OpenOptions::new().open_with(std::io::Cursor::new(prefix)) {
        Ok(ole) => streams_of_root(&ole),
        Err(_) => streams_of_root(&cfb::OpenOptions::new().open_with(std::io::BufReader::new(file)).ok()?),
    }
}

fn streams_of_root<F: std::io::Read + std::io::Seek>(ole: &cfb::CompoundFile<F>) -> Option<&'static str> {
    for entry in ole.read_root_storage() {
        let name = entry.name();
        if name.eq_ignore_ascii_case("WordDocument") {
            return Some("doc");
        }
        if name.eq_ignore_ascii_case("PowerPoint Document") {
            return Some("ppt");
        }
        if name.eq_ignore_ascii_case("Workbook") || name.eq_ignore_ascii_case("Book") {
            return Some("xls");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A compound file is told by the streams of its root storage, as
    /// anydoc tells it.
    #[test]
    fn a_compound_file_is_told_by_its_streams() {
        let tmp = tempfile::tempdir().unwrap();
        let compound = |name: &str, streams: &[&str]| -> std::path::PathBuf {
            let path = tmp.path().join(name);
            let mut ole = cfb::create(&path).unwrap();
            for stream in streams {
                ole.create_storage_all(std::path::Path::new(stream).parent().unwrap()).unwrap();
                std::io::Write::write_all(&mut ole.create_stream(stream).unwrap(), &[0u8; 8]).unwrap();
            }
            ole.flush().unwrap();
            path
        };
        assert_eq!(format_of(&compound("deck.doc", &["PowerPoint Document", "Current User"])).unwrap(), "ppt", "a deck named .doc");
        assert_eq!(format_of(&compound("book.ppt", &["WORKBOOK", "Book"])).unwrap(), "xls", "in any case");
        assert_eq!(
            format_of(&compound("letter.doc", &["WordDocument", "1Table", "ObjectPool/\u{1}Ole", "ObjectPool/Workbook"])).unwrap(),
            "doc",
            "an embedded object's Workbook is not the file's"
        );
        assert_eq!(format_of(&compound("letter.doc", &["ObjectPool/Workbook"])).unwrap(), "doc", "no Office stream at the root: the name");
        assert_eq!(format_of(&compound("thing.bin", &["Pictures"])).unwrap(), "bin");
    }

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
