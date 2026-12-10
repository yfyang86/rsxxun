//! A drawing to PDF: one page of the drawing's size, its shapes as
//! vectors and its text as text (Sprints/S35).
//!
//! The reader and the PDF writer are the ones the typesetter already
//! brings (`usvg`, `krilla-svg`, `krilla`); Sprints/S34 measured them
//! against the alternative. What is xxun's here:
//!
//! - **The fonts.** A named font that is not installed takes the stand-in
//!   the same name takes in a Word file; a character no chosen font has
//!   is drawn in a face of its script — never in a bitmap last-resort
//!   face while an outline face has it.
//! - **The guard.** A drawing that refers to itself overflows the
//!   reader's stack and one with a looping gradient never ends: the
//!   pipeline converts every drawing in a child with a time limit
//!   (`pipeline::convert_in_subprocess`), so such a file fails alone.
//! - **What a file may read.** A picture a drawing names by path is read
//!   only from the drawing's own folder or below it, and the note counts
//!   the ones that were not.
//!
//! A second vector format would be a second function that gives a
//! `usvg::Tree`: everything after the reader is shared.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Context;
use krilla_svg::{SurfaceExt, SvgSettings};
use usvg::fontdb;

use super::accurate::fonts::{self, CjkScript};

/// What a drawing became, for the note.
#[derive(Debug, Default)]
pub struct VectorReport {
    /// The page, in points.
    pub width: f32,
    pub height: f32,
    /// Fonts the drawing names that the machine lacks, with what stood in
    /// (empty: nothing of that name, the next family or the default).
    pub missing: BTreeMap<String, String>,
    /// Pictures named by a path outside the drawing's folder: not read.
    pub outside: usize,
}

impl std::fmt::Display for VectorReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "1 page, {} x {} pt", trim(self.width), trim(self.height))?;
        if !self.missing.is_empty() {
            let list: Vec<String> = self
                .missing
                .iter()
                .map(|(asked, drawn)| if drawn.is_empty() { asked.clone() } else { format!("{asked} (drawn in {drawn})") })
                .collect();
            write!(f, ", fonts not found: {}", list.join(", "))?;
        }
        if self.outside > 0 {
            write!(f, ", {} picture(s) outside the drawing's folder not read (--outside-pictures to read them)", self.outside)?;
        }
        Ok(())
    }
}

fn trim(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Whether a file is a drawing this module converts, by its extension.
pub fn is_vector(ext: &str) -> bool {
    matches!(ext, "svg" | "svgz")
}

const SANS: &[&str] = &["Arial", "Liberation Sans", "Arimo", "Helvetica", "Nimbus Sans", "DejaVu Sans", "Noto Sans"];
const SERIF: &[&str] = &["Times New Roman", "Liberation Serif", "Tinos", "Nimbus Roman", "DejaVu Serif", "Noto Serif", "Libertinus Serif"];
const MONO: &[&str] = &["Courier New", "Liberation Mono", "Cousine", "Nimbus Mono PS", "DejaVu Sans Mono", "Noto Sans Mono"];

/// The machine's fonts and the typesetter's built-in ones, read once, with
/// the generic families pointed at faces that are there.
fn font_database() -> &'static (Arc<fontdb::Database>, HashSet<String>) {
    static FONTS: OnceLock<(Arc<fontdb::Database>, HashSet<String>)> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        // After the machine's: a machine with no font still draws text.
        for font in typst_assets::fonts() {
            db.load_font_data(font.to_vec());
        }
        let names: HashSet<String> = db.faces().flat_map(|face| face.families.iter().map(|(name, _)| name.to_lowercase())).collect();
        let first = |list: &[&str]| list.iter().find(|name| names.contains(&name.to_lowercase())).map(|name| name.to_string());
        if let Some(family) = first(SANS) {
            db.set_sans_serif_family(family);
        }
        if let Some(family) = first(SERIF) {
            db.set_serif_family(family);
        }
        if let Some(family) = first(MONO) {
            db.set_monospace_family(family);
        }
        (Arc::new(db), names)
    })
}

/// The faces to try for a character no chosen font has, best first: a
/// face of the character's script and of the kind (serif or not) of the
/// font it sits in. Kana are Japanese and Hangul Korean; a Han character
/// is of the script the drawing's text as a whole is in.
fn faces_for(c: char, text: Option<CjkScript>, serif: bool) -> &'static [&'static str] {
    let script = match c as u32 {
        0x3040..=0x30FF | 0xFF66..=0xFF9F | 0x31F0..=0x31FF => Some(CjkScript::Japanese),
        0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => Some(CjkScript::Korean),
        0x2E80..=0x2FDF | 0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FFFF => Some(text.unwrap_or(CjkScript::Chinese)),
        _ => None,
    };
    match script {
        Some(script) => fonts::faces_of_script(script, serif),
        None if serif => SERIF,
        None => SANS,
    }
}

/// Whether a face has a glyph for a character.
fn has_char(db: &fontdb::Database, id: fontdb::ID, c: char) -> bool {
    db.with_face_data(id, |data, index| ttf_parser::Face::parse(data, index).is_ok_and(|face| face.glyph_index(c).is_some())).unwrap_or(false)
}

/// Convert one `.svg` or `.svgz` into `out` (.pdf).
pub fn svg_to_pdf(input: &Path, out: &Path, outside_pictures: bool) -> anyhow::Result<VectorReport> {
    let data = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let (db, installed) = font_database();
    let has = |name: &str| installed.contains(&name.to_lowercase());
    // The script of the drawing's text decides the face of a Han character.
    let text_script = fonts::cjk_script_of(&String::from_utf8_lossy(&data));
    let missing: Arc<Mutex<BTreeMap<String, String>>> = Arc::default();

    let select_font: usvg::FontSelectionFn = {
        let missing = missing.clone();
        Box::new(move |font, db| {
            let mut names: Vec<String> = Vec::new();
            let mut families: Vec<Option<fontdb::Family>> = Vec::new();
            for family in font.families() {
                match family {
                    usvg::FontFamily::Serif => families.push(Some(fontdb::Family::Serif)),
                    usvg::FontFamily::SansSerif => families.push(Some(fontdb::Family::SansSerif)),
                    usvg::FontFamily::Cursive => families.push(Some(fontdb::Family::Cursive)),
                    usvg::FontFamily::Fantasy => families.push(Some(fontdb::Family::Fantasy)),
                    usvg::FontFamily::Monospace => families.push(Some(fontdb::Family::Monospace)),
                    usvg::FontFamily::Named(name) if has(name) => {
                        names.push(name.clone());
                        families.push(None);
                    }
                    usvg::FontFamily::Named(name) => {
                        let stand_in = fonts::stand_in_family(name, has);
                        let mut missing = missing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        missing.entry(name.clone()).or_insert_with(|| stand_in.clone().unwrap_or_default());
                        if let Some(stand_in) = stand_in {
                            names.push(stand_in);
                            families.push(None);
                        }
                    }
                }
            }
            let mut named = names.iter();
            let mut list: Vec<fontdb::Family> = families.into_iter().filter_map(|family| family.or_else(|| named.next().map(|name| fontdb::Family::Name(name)))).collect();
            // As the reader's own default: serif when nothing above is there.
            list.push(fontdb::Family::Serif);
            let stretch = match font.stretch() {
                usvg::FontStretch::UltraCondensed => fontdb::Stretch::UltraCondensed,
                usvg::FontStretch::ExtraCondensed => fontdb::Stretch::ExtraCondensed,
                usvg::FontStretch::Condensed => fontdb::Stretch::Condensed,
                usvg::FontStretch::SemiCondensed => fontdb::Stretch::SemiCondensed,
                usvg::FontStretch::Normal => fontdb::Stretch::Normal,
                usvg::FontStretch::SemiExpanded => fontdb::Stretch::SemiExpanded,
                usvg::FontStretch::Expanded => fontdb::Stretch::Expanded,
                usvg::FontStretch::ExtraExpanded => fontdb::Stretch::ExtraExpanded,
                usvg::FontStretch::UltraExpanded => fontdb::Stretch::UltraExpanded,
            };
            let style = match font.style() {
                usvg::FontStyle::Normal => fontdb::Style::Normal,
                usvg::FontStyle::Italic => fontdb::Style::Italic,
                usvg::FontStyle::Oblique => fontdb::Style::Oblique,
            };
            db.query(&fontdb::Query { families: &list, weight: fontdb::Weight(font.weight()), stretch, style })
        })
    };

    let select_fallback: usvg::FallbackSelectionFn = Box::new(move |c, used, db| {
        let base = used.first().and_then(|id| db.face(*id));
        let (weight, style) = base.map_or((fontdb::Weight::NORMAL, fontdb::Style::Normal), |face| (face.weight, face.style));
        let serif = base.and_then(|face| face.families.first()).is_some_and(|(name, _)| {
            let name = name.to_lowercase();
            name.contains("serif") && !name.contains("sans") || SERIF.iter().any(|family| family.eq_ignore_ascii_case(&name)) || name.contains("mincho") || name.contains("song") || name.contains("ming")
        });
        let usable = |id: fontdb::ID| !used.contains(&id) && has_char(db, id, c);
        // A face of the character's script, in the weight and slant of the text.
        for family in faces_for(c, text_script, serif) {
            let query = fontdb::Query { families: &[fontdb::Family::Name(family)], weight, style, stretch: fontdb::Stretch::Normal };
            if let Some(id) = db.query(&query).filter(|id| usable(*id)) {
                return Some(id);
            }
        }
        // Any outline face that has it; a bitmap last-resort face only then.
        let mut last_resort = None;
        for face in db.faces() {
            if !usable(face.id) {
                continue;
            }
            if face.families.iter().any(|(name, _)| fonts::is_last_resort_family(name)) {
                last_resort.get_or_insert(face.id);
            } else {
                return Some(face.id);
            }
        }
        last_resort
    });

    // A picture named by path: from the drawing's folder or below, no other.
    // (`--outside-pictures` lifts it, for drawings one trusts.)
    let anywhere = outside_pictures;
    let outside: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
    let resolve_string: usvg::ImageHrefStringResolverFn = {
        let default = usvg::ImageHrefResolver::default_string_resolver();
        let outside = outside.clone();
        Box::new(move |href, options| {
            let path = Path::new(href);
            let inside = path.is_relative() && !path.components().any(|part| matches!(part, std::path::Component::ParentDir));
            if !inside && !anywhere {
                outside.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return None;
            }
            default(href, options)
        })
    };

    let options = usvg::Options {
        resources_dir: input.parent().map(Path::to_path_buf),
        fontdb: db.clone(),
        font_resolver: usvg::FontResolver { select_font, select_fallback },
        image_href_resolver: usvg::ImageHrefResolver { resolve_data: usvg::ImageHrefResolver::default_data_resolver(), resolve_string },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(&data, &options).map_err(|error| anyhow::anyhow!("not an SVG xxun reads: {error}"))?;
    let size = tree.size();
    let page = krilla::page::PageSettings::from_wh(size.width(), size.height()).context("the drawing has no size")?;
    let drawn = krilla::geom::Size::from_wh(size.width(), size.height()).context("the drawing has no size")?;

    let mut document = krilla::Document::new();
    let mut sheet = document.start_page_with(page);
    let mut surface = sheet.surface();
    // A filter is drawn as a picture: twice the drawing's size is 144 dots
    // an inch, a quarter of the pixels of the library's default.
    let settings = SvgSettings { embed_text: true, filter_scale: 2.0 };
    surface.draw_svg(&tree, drawn, settings).context("drawing the SVG")?;
    surface.finish();
    sheet.finish();
    let bytes = document.finish().map_err(|error| anyhow::anyhow!("writing the PDF: {error:?}"))?;
    super::write_out(out, &bytes)?;

    let missing = missing.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    Ok(VectorReport { width: size.width(), height: size.height(), missing, outside: outside.load(std::sync::atomic::Ordering::Relaxed) })
}
