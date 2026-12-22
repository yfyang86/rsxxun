//! Word documents in accurate mode: wordcraft's Word 97-2003 reader and
//! DOCX writer.
//!
//! The default engine rebuilds text and tables and loses the page: it
//! writes no section properties, so size and orientation are gone, and
//! positioned text boxes flow inline. wordcraft rebuilds the page: sections
//! keep their geometry, text boxes keep their anchors, footnotes and headers
//! stay in their stories, and fields survive that the default engine
//! flattens to plain text. Over the legacy `.doc` files of the Apache POI
//! corpus it reads 149 of 159; the rest are refused with a reason
//! (password-protected, Word 6/95, corrupt).
//!
//! A gap of its reader seen on real documents: the tables of Word 6/95
//! files come apart. (Wide tables, merged cells, cell borders, tables in
//! cells and the list a style names are read by the reader's copy under
//! `crates/xxun-docbin`.) One defect is repaired here
//! because its pattern is regular; see [`rebuild_flattened_toc`].

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use wordcraft_doc::{Block, Blocks, Document, InlineObject, Paragraph, Run};

use crate::cli::RunConfig;

/// What a conversion did — surfaces in the per-file timing CSV.
#[derive(Debug, Clone, Default)]
pub struct WordReport {
    pub tables: usize,
    pub pictures: usize,
    pub sections: usize,
    /// Comments carried: their text, their author, their place.
    pub comments: usize,
    /// Table-of-contents entries rebuilt from a flattened field.
    pub toc_entries_rebuilt: usize,
    /// (tables the two engines read differently, tables read), when the
    /// default engine could read the file at all.
    pub tables_in_doubt: Option<(usize, usize)>,
}

impl std::fmt::Display for WordReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} tables, {} pictures, {} section(s)", self.tables, self.pictures, self.sections)?;
        if self.comments > 0 {
            write!(f, ", {} comment(s)", self.comments)?;
        }
        if self.toc_entries_rebuilt > 0 {
            write!(f, ", {} TOC entries rebuilt", self.toc_entries_rebuilt)?;
        }
        if let Some((differing, _)) = self.tables_in_doubt {
            if differing > 0 {
                write!(f, ", {differing} table(s) differ from the default engine's reading")?;
            }
        }
        Ok(())
    }
}

/// Convert one legacy `.doc` into `out` (.docx) through wordcraft.
pub fn doc_to_docx(input: &Path, out: &Path, cfg: &RunConfig) -> anyhow::Result<WordReport> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let mut doc =
        read_doc(input, &bytes)?;
    let toc = rebuild_flattened_toc(&mut doc, true);
    let sections = 1 + doc.body.iter().filter_map(|b| b.as_para().and_then(|p| p.section.as_ref())).count();
    let tables = doc.body.iter().filter(|block| block.as_table().is_some()).count();
    let pictures = doc.media.len();
    let tables_in_doubt = tables_in_doubt(input, cfg, &doc.body);
    let docx = wordcraft_docx::write(&doc).with_context(|| format!("writing {}", out.display()))?;
    super::super::write_out(out, &docx)?;
    Ok(WordReport { tables, pictures, sections, comments: doc.comments.len(), toc_entries_rebuilt: toc, tables_in_doubt })
}

/// What a document → PDF conversion did.
#[derive(Debug, Clone, Default)]
pub struct WordPdfReport {
    pub pages: usize,
    pub tables: usize,
    pub pictures: usize,
    pub sections: usize,
    /// The fonts the document asks for that the machine does not have, each
    /// with the family drawn in its place. Lines break where the fonts make
    /// them: a page set in another font is not the page Word shows.
    pub fonts_not_found: Vec<(String, String)>,
}

impl std::fmt::Display for WordPdfReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} pages, {} tables, {} pictures, {} section(s)", self.pages, self.tables, self.pictures, self.sections)?;
        if !self.fonts_not_found.is_empty() {
            write!(f, ", fonts not found: ")?;
            for (i, (asked, drawn)) in self.fonts_not_found.iter().take(4).enumerate() {
                write!(f, "{}{asked} (drawn in {drawn})", if i > 0 { "; " } else { "" })?;
            }
            if self.fonts_not_found.len() > 4 {
                write!(f, " (+{} more)", self.fonts_not_found.len() - 4)?;
            }
        }
        Ok(())
    }
}

/// The fonts a layout asked for and did not find, one line a font: the
/// first face drawn in its place.
fn fonts_not_found(layout: &wordcraft_layout::DocLayout) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (asked, face) in layout.substituted_fonts() {
        if !out.iter().any(|(name, _)| *name == asked) {
            out.push((asked, face.family.clone()));
        }
    }
    out
}

/// The family the layout engine draws `asked` in when the machine lacks
/// it: its substitute for the font, not a face it falls back to for the
/// characters that substitute has no glyph for. `None` when the font is
/// installed.
fn latin_stand_in(asked: &str) -> Option<String> {
    let resolved = wordcraft_fonts::word::resolve(asked, false, false);
    resolved.substituted.then(|| resolved.face.family.clone())
}

/// The code page asked for with `--codepage`, for the run (0: none).
static CODE_PAGE_ASKED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

thread_local! {
    /// What the last Word file read on this thread had decided for it: the
    /// sentence a conversion's note ends with.
    static CODE_PAGE_NOTE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Sets the code page that text a file does not label is read in, for
/// every Word file of this run (`--codepage`).
pub(crate) fn set_code_page(asked: Option<u16>) {
    CODE_PAGE_ASKED.store(u32::from(asked.unwrap_or(0)), std::sync::atomic::Ordering::Relaxed);
}

/// What was decided for the unlabelled text of the Word file this thread
/// read last, once: `code page 936 (Simplified Chinese (GBK)) as asked,
/// for 412 bytes the file does not label`. `None` for a file that labels
/// all of its text, which is nearly every file.
pub(crate) fn take_code_page_note() -> Option<String> {
    CODE_PAGE_NOTE.with(|note| note.borrow_mut().take())
}

fn code_page_note(decision: xxun_docbin::CodePageDecision) -> String {
    let name = crate::cli::code_page_name(decision.code_page);
    let page = if name.is_empty() { decision.code_page.to_string() } else { format!("{} ({name})", decision.code_page) };
    let how = match decision.source {
        xxun_docbin::CodePageSource::Hint => "as asked",
        xxun_docbin::CodePageSource::Guessed => "guessed",
    };
    let say = match decision.source {
        xxun_docbin::CodePageSource::Hint => "",
        xxun_docbin::CodePageSource::Guessed => "; --codepage to say otherwise",
    };
    format!("code page {page} {how}, for {} bytes the file does not label{say}", decision.bytes)
}

/// Whether a file is Rich Text Format, by how it begins.
pub(crate) fn is_rtf(bytes: &[u8]) -> bool {
    bytes.trim_ascii_start().starts_with(br"{\rtf")
}

/// Whether a file is an OpenDocument Text package: a ZIP whose `mimetype`
/// says so. The package's own name for what it holds, where a reader that
/// went by the file's name found nothing (Sprints/S50).
pub(crate) fn is_odt(bytes: &[u8]) -> bool {
    use std::io::Read;
    const TEXT: &[u8] = b"application/vnd.oasis.opendocument.text";
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return false };
    let Ok(mut entry) = zip.by_name("mimetype") else { return false };
    let mut said = Vec::new();
    entry.read_to_end(&mut said).is_ok() && said == TEXT
}

/// Read a Word 97-2003 (or 6.0/95) document, with the run's code page for
/// text it does not label. The reader takes the hint from its thread and
/// leaves its decision there: wordcraft, between the two, has no argument
/// for either.
fn read_doc(input: &Path, bytes: &[u8]) -> anyhow::Result<Document> {
    if is_odt(bytes) {
        // The same step the RTF reader takes: storytold's ODT reader fills
        // the shared model, wordcraft's bridge makes its document of it.
        if craft_odf::text::is_encrypted(bytes) {
            anyhow::bail!("reading {}: the OpenDocument document is password-protected", input.display());
        }
        let shared = craft_odf::text::import(bytes).map_err(|error| anyhow::anyhow!("reading {}: {error}", input.display()))?;
        return wordcraft_docx::from_shared_model(shared).map_err(|error| anyhow::anyhow!("reading {}: {error}", input.display()));
    }
    if is_rtf(bytes) {
        // xxun's reader, then wordcraft's own step from the shared model to
        // its document: what its RTF importer does, with the reader xxun owns.
        let shared = xxun_rtf::doc::import(bytes).map_err(|error| anyhow::anyhow!("reading {}: {error}", input.display()))?;
        return wordcraft_docx::from_shared_model(shared).map_err(|error| anyhow::anyhow!("reading {}: {error}", input.display()));
    }
    let asked = CODE_PAGE_ASKED.load(std::sync::atomic::Ordering::Relaxed);
    xxun_docbin::set_code_page_hint(u16::try_from(asked).ok().filter(|page| *page != 0));
    let _ = xxun_docbin::take_code_page_decision();
    // (xxun's reader, then wordcraft's step from the shared model: what
    // `wordcraft_docbin::read` does, with the reader xxun owns)
    let read = xxun_docbin::read_with_password(bytes, None)
        .map_err(anyhow::Error::from)
        .and_then(|shared| wordcraft_docbin::from_shared_model(shared).map_err(anyhow::Error::from))
        .with_context(|| format!("reading {}", input.display()));
    xxun_docbin::set_code_page_hint(None);
    let decision = xxun_docbin::take_code_page_decision().map(code_page_note);
    CODE_PAGE_NOTE.with(|note| *note.borrow_mut() = decision);
    read
}

/// Read a Word document by its content: a compound file is Word 97-2003,
/// an OpenDocument package is read by its own reader, anything else is a
/// DOCX package.
pub(crate) fn read_word(input: &Path, bytes: &[u8]) -> anyhow::Result<Document> {
    let mut doc = if bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") || is_rtf(bytes) || is_odt(bytes) {
        read_doc(input, bytes)?
    } else {
        wordcraft_docx::read(bytes).with_context(|| format!("reading {}", input.display()))?
    };
    rebuild_flattened_toc(&mut doc, false);
    give_table_rules_a_width(&mut doc);
    Ok(doc)
}

/// The width Word draws a table border at when the file names a line style
/// and no width (`<w:bottom w:val="single"/>`): a quarter point, measured
/// on Word's own page (`problems/defects-2026-12-03.md`, 8).
const RULE_WITHOUT_WIDTH: f32 = 0.25;

/// A table border with a line style and no width is a rule Word draws; the
/// reader keeps it as width 0, and the layout draws nothing for it. The
/// width is stated here, in the table styles and on the tables and their
/// cells, nested ones too (Sprints/S41). Paragraph, character and page
/// borders are left as read.
fn give_table_rules_a_width(doc: &mut Document) {
    use wordcraft_doc::props::{Border, BorderStyle, Borders};
    fn one(border: &mut Option<Border>) -> bool {
        match border {
            Some(border) if border.style != BorderStyle::None && border.width == 0.0 => {
                border.width = RULE_WITHOUT_WIDTH;
                true
            }
            _ => false,
        }
    }
    fn all(borders: &mut Option<Borders>) -> bool {
        let Some(b) = borders else { return false };
        // (not short-circuited: every side is looked at)
        [one(&mut b.top), one(&mut b.left), one(&mut b.bottom), one(&mut b.right), one(&mut b.between), one(&mut b.inside_v)].contains(&true)
    }
    fn needs(borders: &Option<Borders>) -> bool {
        let mut copy = borders.clone();
        all(&mut copy)
    }
    fn blocks(list: &mut Blocks) {
        for block in list.iter_mut() {
            let Some(table) = block.as_table() else { continue };
            let here = needs(&table.props.borders) || table.rows.iter().flat_map(|row| &row.cells).any(|cell| needs(&cell.props.borders) || cell.blocks.iter().any(|b| b.as_table().is_some()));
            if !here {
                continue;
            }
            if let Block::Table(table) = std::sync::Arc::make_mut(block) {
                all(&mut table.props.borders);
                for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                    all(&mut cell.props.borders);
                    blocks(&mut cell.blocks);
                }
            }
        }
    }
    let styled = doc.styles.styles.iter().any(|style| {
        style.table.as_ref().is_some_and(|t| {
            [&t.borders, &t.header_borders, &t.band_borders, &t.first_col_borders, &t.last_col_borders, &t.total_borders, &t.col_band_borders].into_iter().any(needs)
                || t.total_border_top.as_ref().is_some_and(|b| b.style != BorderStyle::None && b.width == 0.0)
                || t.regions.values().any(|part| needs(&part.borders))
        })
    });
    if styled {
        for style in &mut std::sync::Arc::make_mut(&mut doc.styles).styles {
            let Some(t) = &mut style.table else { continue };
            for borders in [&mut t.borders, &mut t.header_borders, &mut t.band_borders, &mut t.first_col_borders, &mut t.last_col_borders, &mut t.total_borders, &mut t.col_band_borders] {
                all(borders);
            }
            one(&mut t.total_border_top);
            for part in t.regions.values_mut() {
                all(&mut part.borders);
            }
        }
    }
    blocks(&mut doc.body);
}

/// Convert one `.doc` or `.docx` into `out` (.pdf), laid out as the
/// document is: each section on its own page size, with its margins,
/// columns, headers and footers; fonts, sizes and colours as set; text
/// that can be selected. The layout is wordcraft's, with the fonts of the
/// machine. The final text is shown: tracked deletions and comments are
/// left out.
pub fn doc_to_pdf(input: &Path, out: &Path) -> anyhow::Result<WordPdfReport> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let mut doc = read_word(input, &bytes)?;
    // A Word 97-2003 paragraph that does not say so has no automatic space
    // between an ideograph and a Latin letter or a digit: Word's page of
    // such a file sets 37 ideographs of 11 pt in 407 pt, digits among
    // them. The reader carries neither property, and the layout's default
    // is the newer format's, where the space is on (Sprints/S24).
    if bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        let defaults = &mut std::sync::Arc::make_mut(&mut doc.styles).default_para;
        defaults.auto_space_de.get_or_insert(false);
        defaults.auto_space_dn.get_or_insert(false);
    }
    let options = wordcraft_pdf::PdfOptions::default();
    // The machine's faces for CJK, Cyrillic and Greek, before the engine
    // looks for a fallback of its own.
    super::fonts::preload_word_fallbacks();
    // Fonts an earlier document of this run asked for and the machine
    // lacks, with the stand-in that has their metrics: known before the
    // first layout, so that this document is laid out once.
    static WITH_METRICS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    {
        let known = WITH_METRICS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for (font, family) in known.iter() {
            if !doc.settings.font_alt_names.iter().any(|(named, _)| named.eq_ignore_ascii_case(font)) {
                doc.settings.font_alt_names.push((font.clone(), family.clone()));
            }
        }
    }
    let mut layout = wordcraft_layout::layout(&doc, &mut wordcraft_layout::LayoutCache::new(), &options.layout_options());
    // A CJK font the machine lacks is drawn in a face of the same script
    // and kind: the engine takes it as the font's alternate name, as Word
    // takes the one a document's font table gives. Laid out again only
    // when the first layout met such a font.
    let db = wordcraft_fonts::FontDb::global();
    let mut alternates: Vec<(String, String)> = Vec::new();
    let mut script: Option<Option<super::fonts::CjkScript>> = None;
    for (asked, face) in layout.substituted_fonts() {
        if doc.settings.font_alt_names.iter().chain(&alternates).any(|(font, _)| font.eq_ignore_ascii_case(&asked)) {
            continue;
        }
        // (the document's text is read only when a font asks the question)
        let script = *script.get_or_insert_with(|| super::fonts::cjk_script_of(&doc.plain_text(wordcraft_doc::StoryRef::Body)));
        let cjk = super::fonts::word_alternate(&asked, script, |family| db.has_family(family));
        // A font whose metrics xxun knows is laid out in them: the
        // stand-in's glyphs at the font's own widths and line, so that
        // lines break and pages end where the document's font would put
        // them (Sprints/S24). The stand-in is the CJK face chosen above,
        // or the face the engine drew a Latin font in.
        // The stand-in whose glyphs take the font's metrics: the CJK face
        // chosen above; for an East Asian font with none chosen, the face
        // the layout drew it in; for a Latin font, the face the engine
        // gives the font itself — never `face`, which may be a fallback
        // of another script: the layout reports every face it drew the
        // font's runs in, and a Times New Roman run that holds Chinese
        // has a CJK face among them (Sprints/S26).
        let with_metrics = super::metrics::metrics_of(&super::fonts::canonical(&asked)).and_then(|metrics| {
            let stand_in = match cjk {
                Some(family) => family.to_string(),
                None if metrics.is_east_asian() => face.family.clone(),
                None => latin_stand_in(&asked)?,
            };
            // Chinese under a Japanese font: Word draws the characters
            // that font lacks in 微软雅黑, and the line is that font's.
            let borrowed = if script == Some(super::fonts::CjkScript::Chinese) { super::metrics::borrowed_for_chinese(metrics) } else { metrics };
            let named = if std::ptr::eq(borrowed, metrics) { asked.as_str() } else { "微软雅黑" };
            super::fonts::family_with_metrics(&stand_in, borrowed, named)
        });
        if let Some(family) = with_metrics {
            if cjk.is_none() {
                // (a CJK font's stand-in depends on the document's script)
                WITH_METRICS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push((asked.clone(), family.clone()));
            }
            alternates.push((asked, family));
        } else if let Some(family) = cjk {
            alternates.push((asked, family.to_string()));
        }
    }
    if !alternates.is_empty() {
        doc.settings.font_alt_names.extend(alternates);
        layout = wordcraft_layout::layout(&doc, &mut wordcraft_layout::LayoutCache::new(), &options.layout_options());
    }
    let pdf = wordcraft_pdf::export_layout(&doc, &layout, &options).with_context(|| format!("rendering {}", input.display()))?;
    super::super::write_out(out, &pdf)?;
    Ok(WordPdfReport {
        pages: layout.pages.len(),
        tables: doc.body.iter().filter(|block| block.as_table().is_some()).count(),
        pictures: doc.media.len(),
        sections: 1 + doc.body.iter().filter_map(|b| b.as_para().and_then(|p| p.section.as_ref())).count(),
        fonts_not_found: fonts_not_found(&layout),
    })
}

/// Rows and the most cells a row holds, per table: what a reader sees of a
/// table's shape.
fn shapes<'a>(tables: impl Iterator<Item = (usize, usize)>) -> Vec<(usize, usize)> {
    tables.collect()
}

/// Tables the two engines read differently. wordcraft's reader takes some
/// tables apart (their rows and cells come out wrong) where the default
/// engine reads them right, so a disagreement is a reason not to trust the
/// table. Returns (differing, tables read by wordcraft); `None` when the
/// default engine cannot read the file.
fn tables_in_doubt(input: &Path, cfg: &RunConfig, body: &Blocks) -> Option<(usize, usize)> {
    use office_oxide::ir::Element;
    let ours = shapes(body.iter().filter_map(|block| block.as_table()).map(|table| {
        (table.rows.len(), table.rows.iter().map(|row| row.cells.len()).max().unwrap_or(0))
    }));
    let mut options = office_oxide::options::ParseOptions::default();
    options.lazy_pictures = true;
    options.limits.memory_bytes = cfg.mem_limit_bytes();
    let ir = office_oxide::Document::open_with(input, &options).ok()?.to_ir();
    let theirs = shapes(ir.sections.iter().flat_map(|section| &section.elements).filter_map(|element| match element {
        Element::Table(table) => Some((
            table.rows.len(),
            table.rows.iter().map(|row| row.cells.len()).max().unwrap_or(0),
        )),
        _ => None,
    }));
    let differing = ours.iter().zip(&theirs).filter(|(a, b)| a != b).count() + ours.len().abs_diff(theirs.len());
    Some((differing, ours.len()))
}

/// A Word 97 table of contents is a field whose result holds one paragraph
/// per entry, each with a nested field for its page number. The reader
/// hands the result over as the text of one field object on the paragraph
/// the field ends in, with a line per entry, and leaves the entries' own
/// paragraphs — the ones that carry the contents' styles and the tab stops
/// with their leaders — empty before it. Put each entry back into its
/// paragraph. Returns the number of entries rebuilt.
///
/// `keep_field` says what becomes of the field itself. For a DOCX it stays
/// a field, opened in the first entry and closed where it ended, so that
/// Word can update it. For a page laid out here it goes: the entries are
/// the text to show, and a field open across paragraphs is not.
fn rebuild_flattened_toc(doc: &mut Document, keep_field: bool) -> usize {
    let mut rebuilt = 0;
    let mut body: Vec<Arc<Block>> = Vec::with_capacity(doc.body.len());
    for block in std::mem::take(&mut doc.body) {
        if let Some(entries) = refill_toc_paragraphs(&mut body, &block, keep_field) {
            rebuilt += entries;
            continue;
        }
        // The shape an older reader gave: one paragraph to split.
        match split_toc_paragraph(&block) {
            Some(entries) => {
                rebuilt += entries.len();
                body.extend(entries);
            }
            None => body.push(block),
        }
    }
    doc.body = body;
    rebuilt
}

/// Whether a paragraph shows nothing: no text but the anchors of its objects
/// (a bookmark, usually).
fn shows_nothing(para: &Paragraph) -> bool {
    para.text.chars().all(|c| c == wordcraft_doc::para::OBJ)
}

/// If `block` holds a table of contents whose result has a line per entry
/// and the paragraphs before it (the end of `body`) are the entries' empty
/// paragraphs, fills them and pushes `block` without the result. Returns
/// the number of entries, or `None` with `body` untouched.
fn refill_toc_paragraphs(body: &mut Vec<Arc<Block>>, block: &Arc<Block>, keep_field: bool) -> Option<usize> {
    let holder = block.as_para()?;
    let at = holder.objects.iter().position(|object| {
        matches!(object, InlineObject::Field { instr, result, .. } if instr.trim_start().starts_with("TOC") && result.contains('\n'))
    })?;
    let InlineObject::Field { instr, result, .. } = &holder.objects[at] else { return None };
    // Every entry ends with the mark of its paragraph; what follows the last
    // mark belongs to the paragraph the field ends in.
    let (lines, rest) = result.rsplit_once('\n')?;
    let mut entries: Vec<&str> = lines.split('\n').collect();
    // The entries' paragraphs are the empty ones just before this one. A
    // contents that closes on an empty line may have one line more than
    // paragraphs: the mark of that last line is this paragraph's own.
    let empty = body.iter().rev().take_while(|b| b.as_para().is_some_and(shows_nothing)).count();
    // One line more than paragraphs: the last entry's mark was this
    // paragraph's own (a section ends where the contents do, and the mark of
    // a section is not a paragraph of its own). Its text goes here.
    let closing = if entries.len() == empty + 1 { entries.pop().filter(|line| !line.trim().is_empty()) } else { None };
    if entries.is_empty() || entries.len() > empty {
        return None;
    }
    let first = body.len() - entries.len();
    for (i, entry) in entries.iter().enumerate() {
        let mut para = body[first + i].as_para()?.clone();
        if i == 0 && keep_field {
            para.text.insert(0, wordcraft_doc::para::OBJ);
            para.objects.insert(0, InlineObject::FieldStart { instr: instr.clone(), locked: false, dirty: false });
            match para.runs.first_mut() {
                Some(run) => run.len += wordcraft_doc::para::OBJ.len_utf8(),
                None => para.runs.push(Run { len: wordcraft_doc::para::OBJ.len_utf8(), props: Default::default() }),
            }
        }
        if !entry.is_empty() {
            para.text.push_str(entry);
            para.runs.push(Run { len: entry.len(), props: Default::default() });
        }
        body[first + i] = Arc::new(Block::Para(para));
    }
    // The paragraph the field ends in keeps its place and its anchor: the
    // field's end for a DOCX, and for a page an object that shows only what
    // the result had after its last entry (nothing, as a rule).
    let mut last = holder.clone();
    if let Some(entry) = closing {
        last.text.insert_str(0, entry);
        last.runs.insert(0, Run { len: entry.len(), props: Default::default() });
    }
    last.objects[at] = if keep_field {
        InlineObject::FieldEnd
    } else {
        InlineObject::Field { instr: String::new(), result: rest.to_string(), locked: false, dirty: false, code: false, form: String::new() }
    };
    body.push(Arc::new(Block::Para(last)));
    Some(entries.len() + usize::from(closing.is_some()))
}

/// The instruction a flattened entry starts with.
const HYPERLINK: &str = "HYPERLINK \\l \"";
/// The instruction that holds an entry's page number.
const PAGEREF: &str = "PAGEREF _Toc";

/// If `block` is a paragraph holding a flattened table of contents, the
/// paragraphs that replace it; otherwise `None`.
fn split_toc_paragraph(block: &Arc<Block>) -> Option<Vec<Arc<Block>>> {
    let para = block.as_para()?;
    let is_toc = |object: &InlineObject| {
        matches!(object, InlineObject::Field { instr, result, .. }
            if instr.trim_start().starts_with("TOC") && (result.contains(HYPERLINK) || result.contains('\n')))
    };
    let field = para.objects.iter().position(is_toc)?;
    let InlineObject::Field { instr, result, .. } = &para.objects[field] else {
        return None;
    };
    let entries = toc_entries(result);
    if entries.len() < 2 {
        return None;
    }
    // The field's opening stays in the first paragraph, its end in the last.
    let opening = InlineObject::FieldStart { instr: instr.clone(), locked: false, dirty: false };
    let (before, after) = para.objects.split_at(field);
    let after = &after[1..];
    let entry_props = para.runs.first().map(|run| run.props.clone()).unwrap_or_default();
    let last = entries.len() - 1;
    let paragraphs = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let mut text = String::new();
            let mut objects = Vec::new();
            if i == 0 {
                objects.extend(before.iter().cloned());
                objects.push(opening.clone());
                text.push(wordcraft_doc::para::OBJ);
            }
            text.push_str(entry);
            if i == last {
                objects.push(InlineObject::FieldEnd);
                objects.extend(after.iter().cloned());
                text.push(wordcraft_doc::para::OBJ);
            }
            Arc::new(Block::Para(Paragraph {
                runs: vec![Run { len: text.len(), props: entry_props.clone() }],
                text,
                props: para.props.clone(),
                mark: para.mark.clone(),
                objects,
                section: (i == last).then(|| para.section.clone()).flatten(),
                rev: para.rev,
            }))
        })
        .collect();
    Some(paragraphs)
}

/// The entries of a flattened table of contents, in order, without the
/// nested field instructions.
fn toc_entries(result: &str) -> Vec<String> {
    // The reader's copy under `crates/xxun-docbin` keeps the entries
    // apart and leaves the nested instructions out: one line an entry.
    if result.contains('\n') {
        return result.split('\n').filter(|entry| !entry.trim().is_empty()).map(str::to_string).collect();
    }
    let mut entries = Vec::new();
    let first = result.find(HYPERLINK).unwrap_or(result.len());
    if first > 0 {
        entries.push(result[..first].to_string());
    }
    let mut text = String::new();
    let mut rest = &result[first..];
    while let Some(after) = rest.strip_prefix(HYPERLINK) {
        // `HYPERLINK \l "<bookmark>" \h`: the instruction ends at `" \h`.
        let Some(close) = after.find("\" \\h") else { break };
        let after = &after[close + 4..];
        let Some(page_at) = after.find(PAGEREF) else {
            text.push_str(after);
            break;
        };
        text.push_str(&after[..page_at]);
        let tail = &after[page_at..];
        let next = tail.find(HYPERLINK).unwrap_or(tail.len());
        // `PAGEREF _Toc1000000 \h` ends at ` \h`; what follows is the page number.
        let instruction_end = tail[..next].find(" \\h").map_or(0, |at| at + 3);
        text.push_str(&tail[instruction_end..next]);
        entries.push(std::mem::take(&mut text));
        rest = &tail[next..];
    }
    if !text.is_empty() {
        entries.push(text);
    }
    entries.into_iter().flat_map(|entry| split_merged_entries(&entry)).collect()
}

/// The first stretch of a flattened table of contents can hold several
/// entries already glued together (`Foreword……III Preface……IV`): the paragraph marks
/// between them became single spaces. Split again after a page number that
/// is followed by more text. A leader counts as one only from eight dots,
/// so an ellipsis inside an entry is left alone.
fn split_merged_entries(text: &str) -> Vec<String> {
    const LEADER: usize = 8;
    let bytes = text.as_bytes();
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'.' {
            i += 1;
            continue;
        }
        let dots = i;
        while i < bytes.len() && bytes[i] == b'.' {
            i += 1;
        }
        if i - dots < LEADER {
            continue;
        }
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        let number = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || b"IVXLC".contains(&bytes[i])) {
            i += 1;
        }
        let glued = i > number && i + 1 < bytes.len() && bytes[i] == b' ' && !bytes[i + 1].is_ascii_whitespace();
        if glued {
            pieces.push(text[start..i].to_string());
            start = i + 1;
        }
    }
    pieces.push(text[start..].to_string());
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table border that names a line style and no width is a rule Word
    /// draws (a quarter point); read as width 0, nothing was drawn. A
    /// border with a width keeps it, and one that says "none" stays none
    /// (Sprints/S41; `problems/defects-2026-12-03.md`, 8).
    #[test]
    fn a_table_rule_without_a_width_gets_words() {
        use wordcraft_doc::props::{Border, BorderStyle, Borders};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/defects/docx_nested_table_borders.docx");
        let bytes = std::fs::read(&path).unwrap();
        // As read, without the pass: the header row's bottom border has no width.
        let raw = wordcraft_docx::read(&bytes).unwrap();
        let header_bottom = |doc: &Document| -> Vec<f32> {
            doc.styles
                .styles
                .iter()
                .filter_map(|style| style.table.as_ref())
                .flat_map(|t| t.header_borders.iter().chain(t.regions.values().filter_map(|part| part.borders.as_ref())))
                .filter_map(|b| b.bottom.as_ref())
                .filter(|b| b.style != BorderStyle::None)
                .map(|b| b.width)
                .collect()
        };
        let before = header_bottom(&raw);
        assert!(!before.is_empty() && before.iter().all(|w| *w == 0.0), "the fixture's rule has no width: {before:?}");
        let doc = read_word(&path, &bytes).unwrap();
        let after = header_bottom(&doc);
        assert_eq!(after.len(), before.len());
        assert!(after.iter().all(|w| *w == RULE_WITHOUT_WIDTH), "{after:?}");

        // On a table itself: a width is kept, "none" stays none, no width gets Word's.
        let mut doc = raw;
        let border = |style, width| Some(Border { style, width, color: None, space: 0.0 });
        let table = doc.body.iter_mut().find(|b| b.as_table().is_some()).expect("a table");
        if let Block::Table(table) = std::sync::Arc::make_mut(table) {
            table.props.borders = Some(Borders { top: border(BorderStyle::Single, 1.5), left: border(BorderStyle::None, 0.0), bottom: border(BorderStyle::Single, 0.0), ..Default::default() });
        }
        give_table_rules_a_width(&mut doc);
        let borders = doc.body.iter().find_map(|b| b.as_table()).and_then(|t| t.props.borders.clone()).unwrap();
        assert_eq!(borders.top.map(|b| b.width), Some(1.5));
        assert_eq!(borders.left.map(|b| (b.style, b.width)), Some((BorderStyle::None, 0.0)));
        assert_eq!(borders.bottom.map(|b| b.width), Some(RULE_WITHOUT_WIDTH));
    }

    const LEADER: &str = "........................................";

    /// The shape wordcraft's reader produces: nested instructions inside the
    /// result text, the first entries glued together, tabs before page numbers.
    fn flattened() -> String {
        format!(
            "HYPERLINK \\l \"_Toc1\" \\hForeword{LEADER}III Preface{LEADER}IV 1 Scope\tPAGEREF _Toc1 \\h1\
             HYPERLINK \\l \"_Toc2\" \\h2 References\tPAGEREF _Toc2 \\h1\
             HYPERLINK \\l \"_Toc3\" \\h3 Terms\tPAGEREF _Toc3 \\h1"
        )
    }

    fn paragraph(text: &str, objects: Vec<InlineObject>) -> Arc<Block> {
        let anchors: String = objects.iter().map(|_| wordcraft_doc::para::OBJ).collect();
        let text = format!("{anchors}{text}");
        Arc::new(Block::Para(Paragraph { runs: vec![Run { len: text.len(), props: Default::default() }], text, objects, ..Default::default() }))
    }

    fn contents(result: &str) -> InlineObject {
        InlineObject::Field { instr: "TOC \\o \"1-3\"".into(), result: result.into(), locked: false, dirty: false, code: false, form: String::new() }
    }

    fn document(body: Vec<Arc<Block>>) -> Document {
        let mut doc = Document::default();
        doc.body = body;
        doc
    }

    fn texts(doc: &Document) -> Vec<String> {
        doc.body.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(wordcraft_doc::para::OBJ, "¤")).collect()
    }

    /// The shape the reader under `crates/xxun-docbin` gives: the
    /// entries' paragraphs empty, the result a line an entry on the paragraph
    /// the field ends in. Each entry goes back into its own paragraph; for a
    /// page the field is gone, for a DOCX it opens in the first entry and
    /// closes where it ended.
    #[test]
    fn entries_go_back_into_their_own_paragraphs() {
        let body = || {
            vec![
                paragraph("Contents", vec![]),
                paragraph("", vec![]),
                paragraph("", vec![InlineObject::BookmarkStart { name: "_Toc2".into() }]),
                paragraph("", vec![contents("1. Общие положения\t3\n2. 适用范围\t11\n")]),
                paragraph("after", vec![]),
            ]
        };
        let mut page = document(body());
        assert_eq!(rebuild_flattened_toc(&mut page, false), 2);
        assert_eq!(texts(&page), ["Contents", "1. Общие положения\t3", "¤2. 适用范围\t11", "¤", "after"]);
        let last = page.body[3].as_para().unwrap();
        assert!(matches!(&last.objects[0], InlineObject::Field { instr, result, .. } if instr.is_empty() && result.is_empty()), "nothing left to show");
        for block in &page.body {
            let para = block.as_para().unwrap();
            assert_eq!(para.runs.iter().map(|run| run.len).sum::<usize>(), para.text.len(), "runs cover the text: {:?}", para.text);
        }

        let mut docx = document(body());
        assert_eq!(rebuild_flattened_toc(&mut docx, true), 2);
        assert_eq!(texts(&docx), ["Contents", "¤1. Общие положения\t3", "¤2. 适用范围\t11", "¤", "after"]);
        assert!(matches!(&docx.body[1].as_para().unwrap().objects[0], InlineObject::FieldStart { instr, .. } if instr.starts_with("TOC")));
        assert!(matches!(&docx.body[3].as_para().unwrap().objects[0], InlineObject::FieldEnd));
    }

    /// A section that ends where the contents do: the last entry's mark is
    /// the mark of the paragraph the field ends in, so there is one entry
    /// more than empty paragraphs, and its text goes there.
    #[test]
    fn the_last_entry_may_share_the_paragraph_the_field_ends_in() {
        let mut doc = document(vec![paragraph("", vec![]), paragraph("", vec![contents("One\t1\nTwo\t2\n")])]);
        assert_eq!(rebuild_flattened_toc(&mut doc, false), 2);
        assert_eq!(texts(&doc), ["One\t1", "Two\t2¤"]);
        let last = doc.body[1].as_para().unwrap();
        assert_eq!(last.runs.iter().map(|run| run.len).sum::<usize>(), last.text.len());
    }

    /// Without the entries' paragraphs before it, the one paragraph is split.
    #[test]
    fn a_contents_with_no_paragraphs_of_its_own_is_split() {
        let mut doc = document(vec![paragraph("Contents", vec![]), paragraph("", vec![contents("One\t1\nTwo\t2\nThree\t3\n")])]);
        assert_eq!(rebuild_flattened_toc(&mut doc, true), 3);
        assert_eq!(texts(&doc), ["Contents", "¤One\t1", "Two\t2", "Three\t3¤"]);
    }

    #[test]
    fn entries_lose_the_instructions_and_keep_their_pages() {
        assert_eq!(
            toc_entries(&flattened()),
            ["Foreword........................................III", "Preface........................................IV", "1 Scope\t1", "2 References\t1", "3 Terms\t1"]
        );
    }

    /// The same with Chinese entries: a page number in roman numerals, a
    /// space that does not come between the words, and a byte offset for
    /// every character. Invented entries, of that shape.
    #[test]
    fn chinese_entries_lose_the_instructions_and_keep_their_pages() {
        let flattened = format!(
            "HYPERLINK \\l \"_Toc1\" \\h总则{LEADER}I 编制说明{LEADER}II 1 适用范围\tPAGEREF _Toc1 \\h1\
             HYPERLINK \\l \"_Toc2\" \\h2 命名规则\tPAGEREF _Toc2 \\h1\
             HYPERLINK \\l \"_Toc3\" \\h3 术语和缩略语\tPAGEREF _Toc3 \\h1"
        );
        assert_eq!(
            toc_entries(&flattened),
            ["总则........................................I", "编制说明........................................II", "1 适用范围\t1", "2 命名规则\t1", "3 术语和缩略语\t1"]
        );
    }

    #[test]
    fn text_before_the_first_entry_is_kept() {
        let entries = toc_entries(&format!("heading{LEADER}1{}", flattened()));
        assert_eq!(entries[0], "heading........................................1");
        assert_eq!(entries.len(), 6);
    }

    #[test]
    fn an_ellipsis_inside_an_entry_is_not_a_leader() {
        assert_eq!(split_merged_entries("see section 3... and then 4 more"), ["see section 3... and then 4 more"]);
    }
}
