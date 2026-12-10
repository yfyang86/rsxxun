//! In-process typst compiler: shared font store, per-document virtual world,
//! PDF export. No external processes, fonts loaded once for the whole batch.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use anyhow::{Context, anyhow};
use typst::diag::{FileError, FileResult};
use typst::foundations::Bytes;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::fonts::{FontStore, embedded as embedded_fonts, system as system_fonts};
use typst_layout::PagedDocument;

/// Text column width of the emitted A4 page setup, in CSS pixels at 96 dpi.
const TEXT_COLUMN_PX: u32 = 643;

pub struct TypstEnv {
    library: LazyHash<Library>,
    store: FontStore,
    book: LazyHash<FontBook>,
    font_count: usize,
}

impl TypstEnv {
    /// Process-wide engine: embedded typst fonts plus system fonts (for CJK
    /// coverage), loaded exactly once.
    pub fn shared() -> Arc<TypstEnv> {
        static ENV: LazyLock<Arc<TypstEnv>> =
            LazyLock::new(|| Arc::new(TypstEnv::new().expect("initializing typst engine")));
        ENV.clone()
    }

    fn new() -> anyhow::Result<Self> {
        let mut store = FontStore::new();
        let embedded: Vec<_> = embedded_fonts().collect();
        let system: Vec<_> = system_fonts().collect();
        let font_count = embedded.len() + system.len();
        store.extend(embedded);
        store.extend(system);
        let book = LazyHash::new((**store.book()).clone());
        Ok(Self { library: LazyHash::new(Library::default()), store, book, font_count })
    }

    /// Number of font faces visible to the compiler (diagnostics aid).
    pub fn font_count(&self) -> usize {
        self.font_count
    }

    /// Compile `source` with `files` as its virtual filesystem and export PDF.
    pub fn compile_to_pdf(
        &self,
        source: String,
        files: HashMap<String, Vec<u8>>,
    ) -> anyhow::Result<Vec<u8>> {
        let main =
            RootedPath::new(VirtualRoot::Project, VirtualPath::new("/main.typ").unwrap()).intern();
        let world = MemWorld {
            env: self,
            main,
            src: Source::new(main, source),
            files: files.into_iter().map(|(k, v)| (k, Bytes::new(v))).collect(),
        };
        let warned = typst::compile::<PagedDocument>(&world);
        let doc = warned.output.map_err(|errors| {
            anyhow!("typst compile failed: {}", diagnostics(&errors, &world))
        })?;
        for w in &warned.warnings {
            log::debug!("typst warning: {}", w.message);
        }
        let options = xxun_typst_pdf::PdfOptions::default();
        xxun_typst_pdf::pdf(&doc, &options)
            .map_err(|errors| anyhow!("pdf export failed: {}", diagnostics(&errors, &world)))
    }
}

fn diagnostics(errors: &[typst::diag::SourceDiagnostic], world: &MemWorld) -> String {
    use typst::WorldExt;
    errors
        .iter()
        .take(5)
        .map(|d| {
            let location = world
                .range(d.span)
                .and_then(|r| world.src.lines().byte_to_line(r.start))
                .map(|l| format!("line {}", l + 1))
                .unwrap_or_else(|| "unknown location".into());
            format!("[{location}] {}", d.message)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

struct MemWorld<'a> {
    env: &'a TypstEnv,
    main: FileId,
    src: Source,
    files: HashMap<String, Bytes>,
}

impl World for MemWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &self.env.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.env.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.src.clone())
        } else {
            Err(FileError::NotFound(std::path::PathBuf::from("/main.typ")))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let vpath = id.vpath().get_with_slash().to_string();
        match self.files.get(&vpath) {
            Some(b) => Ok(b.clone()),
            None => Err(FileError::NotFound(vpath.into())),
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.env.store.font(index)
    }

    fn today(&self, _offset: Option<typst::foundations::Duration>) -> Option<typst::foundations::Datetime> {
        None
    }
}

/// Compile an anydoc model into PDF bytes.
pub fn model_to_pdf(doc: &anydoc::model::Document, env: &TypstEnv) -> anyhow::Result<Vec<u8>> {
    // Asset file names in first-use order, shared with the GFM media scheme.
    let used = crate::render::gfm::collect_assets(doc);
    let names: HashMap<_, _> = used
        .iter()
        .enumerate()
        .map(|(i, id)| {
            // Name by the bytes' real format when it can be sniffed: the
            // extension decides which typst decoder runs, so a payload
            // mislabelled as PNG must not keep a .png name.
            let media_type = doc
                .assets
                .get(id.0)
                .map(|a| {
                    crate::imgsize::typst_format(&a.bytes).unwrap_or(a.media_type.as_str())
                })
                .unwrap_or("application/octet-stream");
            (*id, crate::naming::media_file_name(i + 1, media_type))
        })
        .collect();

    let rendered = crate::render::typst_gen::render(doc, &names, false);
    let fallback_used = std::cell::Cell::new(false);
    let pdf = compile_sized(doc, env, rendered).or_else(|first_err| {
        // A translation of exotic LaTeX may not compile. Retry once with
        // math kept verbatim before giving up on the document.
        fallback_used.set(true);
        let fallback = crate::render::typst_gen::render(doc, &names, true);
        compile_sized(doc, env, fallback).map_err(|_| first_err)
    });
    if fallback_used.get() {
        log::warn!("math fallback: recompiled with verbatim math");
    }
    pdf.context("compiling document to pdf")
}

/// Compile one rendering: assemble the virtual FS and widen oversized
/// images so nothing overflows the page.
fn compile_sized(
    doc: &anydoc::model::Document,
    env: &TypstEnv,
    rendered: crate::render::typst_gen::TypstDoc,
) -> anyhow::Result<Vec<u8>> {
    let mut files = HashMap::new();
    for (vpath, id) in &rendered.assets {
        let Some(asset) = doc.assets.get(id.0) else { continue };
        if typst_supported(asset) {
            files.insert(vpath.clone(), asset.bytes.clone());
        }
    }
    let mut source = rendered.source;
    // Formats typst cannot decode keep their `#image` reference out of the
    // compile entirely: swap in a visible note instead of a missing file.
    for (vpath, id) in &rendered.assets {
        let Some(asset) = doc.assets.get(id.0) else { continue };
        if !typst_supported(asset) {
            let plain = format!("#image(\"{vpath}\")");
            let note = format!(
                "#box(stroke: 0.5pt + luma(180), inset: 4pt)[#text(size: 9pt, fill: luma(100))[image not embedded: {vpath}]]"
            );
            source = source.replace(&plain, &note);
        }
    }
    for (vpath, id) in &rendered.assets {
        let Some(asset) = doc.assets.get(id.0) else { continue };
        let wide = crate::imgsize::probe(&asset.bytes).is_some_and(|(w, _)| w > TEXT_COLUMN_PX);
        if wide {
            let plain = format!("#image(\"{vpath}\")");
            let fitted = format!("#image(\"{vpath}\", width: 100%)");
            source = source.replace(&plain, &fitted);
        }
    }
    env.compile_to_pdf(source, files)
}

/// Whether typst can decode this asset's bytes (everything else is skipped
/// rather than failing the document; the md target still keeps the file).
///
/// Decided by the bytes, never by the claimed media type: legacy readers
/// mislabel payloads (Mac PICT chunks arrive as "image/png"), and a
/// mismatch would abort the whole compile.
fn typst_supported(asset: &anydoc::model::Asset) -> bool {
    crate::imgsize::typst_format(&asset.bytes).is_some()
        || (asset.media_type == "image/svg+xml" && asset.bytes.windows(5).any(|w| w == b"<svg"))
}
