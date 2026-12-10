//! The fonts of this machine for the scripts the standard PDF fonts lack.
//!
//! gridcraft's PDF writer sets Latin text in the fourteen standard fonts,
//! which every PDF reader has, and — in xxun's fork under `crates/xxun-sheet-pdf`
//! — draws every other character with a glyph embedded from a face it is
//! given (Sprints/S13). The faces are chosen here, once a process, from the
//! fonts the machine has and the few built into xxun (which read Cyrillic
//! and Greek, so those never depend on the machine):
//!
//! 1. a text face for Cyrillic and Greek, so that those are not drawn with
//!    the letters a CJK font happens to carry;
//! 2. a face for Chinese, then for Japanese kana and for Korean where the
//!    first does not have them;
//! 3. a last resort that has nearly everything (GNU Unifont), when it is
//!    installed: a bitmap-like face, better than an empty cell.
//!
//! Latin text has faces of its own, chosen per workbook ([`set_text_fonts`],
//! Sprints/S17): a column sized for Calibri holds its numbers only when they
//! are measured in Calibri's widths, so the workbook's font — or the face
//! made with its metrics, Carlito for Calibri, Liberation Sans for Arial —
//! is measured, drawn and embedded in place of the standard PDF fonts.
//! `XXUN_PDF_TEXT_FONTS=none` keeps the standard fonts.
//!
//! `XXUN_PDF_FALLBACK_FONTS` overrides the choice: a list of font files
//! separated by the path separator (`:`; `;` on Windows), tried in order, or
//! `none` for no embedded glyphs at all (the text then needs the reader's
//! own fonts, and the note of each file says so).

use std::collections::HashMap;
use std::sync::OnceLock;

// What does not touch an engine lives in the `xxun-fonts` crate (Sprints/S37).
pub use xxun_fonts::names::{CjkScript, canonical, cjk_script_of, faces_of_script, is_last_resort_family, stand_in_family, word_alternate};
use xxun_fonts::names::{LAST_RESORT, of_script, stand_ins};

use typst::text::{FontInfo, FontStyle};
use typst_kit::fonts::{FontPath, embedded as embedded_fonts, system as system_fonts};

/// Characters that say a face reads a script.
const CYRILLIC_GREEK: &str = "ЖяЁфΩλπς";
const HAN: &str = "中国語漢字报告營業";
const KANA: &str = "かなカナ";
const HANGUL: &str = "한국어보고서";

/// Families preferred for each role, best first: what Office documents are
/// set in, then the free faces a server has. Any other face that covers
/// the script is taken when none of these is installed.
const TEXT_FAMILIES: &[&str] = &["Arial", "Helvetica Neue", "Liberation Sans", "Arimo", "Noto Sans", "Carlito", "DejaVu Sans", "Segoe UI", "Calibri"];
const CJK_FAMILIES: &[&str] = &[
    "Noto Sans CJK SC", "Source Han Sans SC", "Source Han Sans", "Noto Sans SC", "Microsoft YaHei", "PingFang SC", "SimSun", "SimHei", "Hiragino Sans GB", "Heiti SC", "Songti SC",
    "Noto Sans CJK JP", "Noto Sans CJK TC", "Noto Sans CJK KR", "Source Han Sans", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "Droid Sans Fallback", "IPAGothic", "Yu Gothic", "MS Gothic", "Malgun Gothic",
];
const SYMBOL_FAMILIES: &[&str] = &["DejaVu Sans", "Noto Sans Symbols", "Noto Sans Symbols 2", "Symbola", "FreeSans"];

fn covers(info: &FontInfo, probe: &str) -> usize {
    probe.chars().filter(|c| info.coverage.contains(*c as u32)).count()
}

/// The best face for `probe` among the `fonts` that are `usable`, by its
/// place in the list: an upright one of regular weight, a preferred family
/// before any other, more of the probe before less. `None` when no face has
/// half of it.
fn best<T>(fonts: &[(T, FontInfo)], probe: &str, preferred: &[&str], usable: impl Fn(&FontInfo) -> bool) -> Option<usize> {
    let need = probe.chars().count().div_ceil(2);
    fonts
        .iter()
        .enumerate()
        .filter(|(_, (_, info))| covers(info, probe) >= need && usable(info))
        .max_by_key(|(_, (_, info))| {
            let rank = preferred.iter().position(|family| info.family.eq_ignore_ascii_case(family)).map_or(0, |at| preferred.len() - at);
            let upright = info.variant.style == FontStyle::Normal;
            let weight = i32::from(info.variant.weight.to_number());
            (rank, upright, covers(info, probe), -(weight - 400).abs())
        })
        .map(|(at, _)| at)
}

fn is_last_resort(info: &FontInfo) -> bool {
    LAST_RESORT.iter().any(|family| info.family.eq_ignore_ascii_case(family))
}

/// The faces chosen from the machine's fonts, by their place in `fonts`, in
/// the order to try them.
fn choose<T>(fonts: &[(T, FontInfo)]) -> Vec<usize> {
    let all = |probe: &str, chosen: &[usize]| chosen.iter().filter_map(|at| fonts.get(*at)).any(|(_, info)| covers(info, probe) == probe.chars().count());
    let mut chosen: Vec<usize> = Vec::new();
    // A face that has Han is not the text face: its Cyrillic and Greek are
    // drawn to sit in a CJK line.
    chosen.extend(best(fonts, CYRILLIC_GREEK, TEXT_FAMILIES, |info| covers(info, HAN) == 0 && !is_last_resort(info)));
    for probe in [HAN, KANA, HANGUL] {
        if !all(probe, &chosen) {
            chosen.extend(best(fonts, probe, CJK_FAMILIES, |info| !is_last_resort(info)).filter(|at| !chosen.contains(at)));
        }
    }
    if !all(CYRILLIC_GREEK, &chosen) {
        chosen.extend(best(fonts, CYRILLIC_GREEK, TEXT_FAMILIES, |info| !is_last_resort(info)).filter(|at| !chosen.contains(at)));
    }
    chosen.extend(fonts.iter().position(|(_, info)| is_last_resort(info) && info.variant.style == FontStyle::Normal));
    chosen
}

/// What the PDF writer was given: the families, in order. Empty: no face
/// (none on the machine, or `XXUN_PDF_FALLBACK_FONTS=none`).
pub fn fallback_families() -> &'static [String] {
    static GIVEN: OnceLock<Vec<String>> = OnceLock::new();
    GIVEN.get_or_init(|| {
        let mut faces: Vec<(Vec<u8>, u32)> = Vec::new();
        let mut families = Vec::new();
        let (faces_cell, families_cell) = (std::cell::RefCell::new(&mut faces), std::cell::RefCell::new(&mut families));
        let add_bytes = |bytes: Vec<u8>, index: u32, family: String| {
            faces_cell.borrow_mut().push((bytes, index));
            families_cell.borrow_mut().push(family);
        };
        let add = |path: &std::path::Path, index: u32, family: String| match std::fs::read(path) {
            Ok(bytes) => add_bytes(bytes, index, family),
            Err(error) => log::warn!("font {}: {error}", path.display()),
        };
        match std::env::var_os("XXUN_PDF_FALLBACK_FONTS") {
            Some(list) if list.eq_ignore_ascii_case("none") => {}
            Some(list) => {
                for path in std::env::split_paths(&list).filter(|path| !path.as_os_str().is_empty()) {
                    let family = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
                    add(&path, 0, family);
                }
            }
            None => {
                // The machine's fonts first, then the ones built in.
                enum Source {
                    File(FontPath),
                    Memory(Vec<u8>, u32),
                }
                let mut fonts: Vec<(Source, FontInfo)> = machine_fonts().iter().map(|(path, info)| (Source::File(FontPath { path: path.path.clone(), index: path.index }), info.clone())).collect();
                fonts.extend(embedded_fonts().map(|(font, info)| (Source::Memory(font.data().to_vec(), font.index()), info)));
                for (source, info) in choose(&fonts).into_iter().filter_map(|at| fonts.get(at)) {
                    match source {
                        Source::File(path) => add(&path.path, path.index, info.family.clone()),
                        Source::Memory(bytes, index) => add_bytes(bytes.clone(), *index, info.family.clone()),
                    }
                }
            }
        }
        let given = faces.len();
        if gridcraft_pdf::set_fallback_fonts(faces) != Some(given) {
            log::warn!("some of the fonts chosen for PDF glyphs are not font files the writer reads: {}", families.join(", "));
        }
        log::debug!("PDF glyphs outside Windows-1252 from: {}", if families.is_empty() { "no font".to_string() } else { families.join(", ") });
        families
    })
}

// ---------------------------------------------------------------- text faces (Sprints/S17)

/// The fonts of the machine, scanned once.
fn machine_fonts() -> &'static [(FontPath, FontInfo)] {
    static FONTS: OnceLock<Vec<(FontPath, FontInfo)>> = OnceLock::new();
    FONTS.get_or_init(|| system_fonts().collect())
}

/// Load into wordcraft's font database, once a process and before any
/// page is laid out, the faces this machine has for the scripts a
/// document's own fonts may lack: the text face for Cyrillic and Greek,
/// then the CJK faces ([`fallback_families`], without the last resort).
/// wordcraft draws a character no font of the run has in the first loaded
/// face that has it, and looks at the system's other fonts only when none
/// does: without this, the first CJK character of a run was drawn in
/// whichever system font the search met first — GNU Unifont, a
/// bitmap-style face, on a machine that also has WenQuanYi (Sprints/S15).
pub fn preload_word_fallbacks() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        if std::env::var_os("XXUN_PDF_FALLBACK_FONTS").is_some() {
            // The user named the faces of the workbook route; the Word
            // route has its engine's own order unless told otherwise.
            return;
        }
        let db = wordcraft_fonts::FontDb::global();
        let fonts = machine_fonts();
        let chosen: Vec<&str> = choose(fonts).into_iter().filter_map(|at| fonts.get(at)).filter(|(_, info)| !is_last_resort(info)).map(|(_, info)| info.family.as_str()).collect();
        // The text face, then faces with the symbols, arrows and boxes a
        // document's fonts often lack, then the CJK faces: a character is
        // drawn in the first of these that has it.
        let (text, cjk) = chosen.split_at(chosen.len().min(1));
        for family in text.iter().copied().chain(SYMBOL_FAMILIES.iter().copied().filter(|family| fonts.iter().any(|(_, info)| info.family.eq_ignore_ascii_case(family)))).chain(cjk.iter().copied()) {
            let _ = db.face(family, "Regular");
        }
    });
}

type FaceBytes = (std::sync::Arc<Vec<u8>>, u32);

/// The regular, bold, italic and bold italic faces of a family the machine
/// has, read once a process. `None`: the machine has no regular face of it.
fn faces_of(family: &str) -> Option<[Option<FaceBytes>; 4]> {
    static READ: OnceLock<std::sync::Mutex<HashMap<String, Option<[Option<FaceBytes>; 4]>>>> = OnceLock::new();
    let mut read = READ.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(faces) = read.get(&family.to_ascii_lowercase()) {
        return faces.clone();
    }
    let of_style = |bold: bool, italic: bool| -> Option<FaceBytes> {
        let (path, _) = machine_fonts()
            .iter()
            .filter(|(_, info)| info.family.eq_ignore_ascii_case(family))
            .filter(|(_, info)| (info.variant.style != FontStyle::Normal) == italic && (info.variant.weight.to_number() >= 600) == bold)
            // the plain face of the style: regular among lights and mediums, bold among blacks
            .min_by_key(|(_, info)| (i32::from(info.variant.weight.to_number()) - if bold { 700 } else { 400 }).abs())?;
        std::fs::read(&path.path).ok().map(|bytes| (std::sync::Arc::new(bytes), path.index))
    };
    let faces = of_style(false, false).map(|regular| [Some(regular), of_style(true, false), of_style(false, true), of_style(true, true)]);
    read.insert(family.to_ascii_lowercase(), faces.clone());
    faces
}

/// The characters of the Symbol font, as Unicode: Greek, the signs of
/// arithmetic, logic and sets, arrows, and the pieces tall brackets are
/// built of.
const SYMBOL_PROBE: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖαβχδεφγηιϕκλμνοπθρστυϖωξψζ∀∃∋∗−≅∴⊥∼ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…↵ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓◊∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭";
/// Among faces that have (nearly) all of it, Times-like ones first: Symbol
/// was cut to go with Times, and its signs are as wide as Times's — a
/// wider face's plus overruns the place an equation's picture gives it.
const SYMBOL_STAND_INS: &[&str] = &["FreeSerif", "STIX Two Text", "XITS", "Times New Roman", "Liberation Serif", "Tinos", "DejaVu Serif", "DejaVu Sans", "FreeSans"];

/// The font of the machine that stands in for Symbol: one that has nine
/// in ten of its characters if any does (a face that lacks `∈` or the
/// bracket pieces leaves them to the renderer's look-alikes, which are
/// letters), then the preferred family, then the most characters.
fn symbol_stand_in() -> Option<&'static (FontPath, FontInfo)> {
    let all = SYMBOL_PROBE.chars().count();
    machine_fonts()
        .iter()
        .filter(|(_, info)| info.variant.style == FontStyle::Normal && (300..=500).contains(&info.variant.weight.to_number()))
        .filter(|(_, info)| covers(info, SYMBOL_PROBE) * 2 >= all)
        .max_by_key(|(_, info)| {
            let has = covers(info, SYMBOL_PROBE);
            let rank = SYMBOL_STAND_INS.iter().position(|family| info.family.eq_ignore_ascii_case(family)).map_or(0, |at| SYMBOL_STAND_INS.len() - at);
            (has * 10 >= all * 9, rank, has)
        })
}

/// Give deckcraft's font database a face named Symbol, once a process,
/// when the machine has no Symbol font: the text of an equation's preview
/// — its operators and its Greek — is set in Symbol, and the renderer
/// draws a symbol font it does not have with look-alike bullets, a dot for
/// every `+` and `=`. With a face of that name it draws each code as the
/// character the Symbol encoding gives it (Sprints/S31). The face is a
/// font of the machine under the name; where Symbol is installed nothing
/// is added.
pub fn preload_symbol() -> Option<&'static str> {
    static MADE: OnceLock<Option<String>> = OnceLock::new();
    MADE.get_or_init(|| {
        let db = deckcraft_fonts::FontDb::global();
        if db.has_family("Symbol") {
            return None;
        }
        let (path, info) = symbol_stand_in()?;
        let data = std::fs::read(&path.path).ok()?;
        let file = xxun_fonts::metrics::as_symbol(&data, path.index)?;
        (db.add_font(file) > 0).then(|| info.family.clone())
    })
    .as_deref()
}

/// The family under which wordcraft's font database holds `stand_in` with
/// `metrics` written into its faces (`accurate::metrics`), made and added
/// the first time it is asked for. `None` when the machine has no such
/// family, when its faces already measure like the font (a true twin is
/// left alone), or when its files cannot be rewritten.
pub fn family_with_metrics(stand_in: &str, metrics: &'static xxun_fonts::metrics::Metrics, named: &str) -> Option<String> {
    use xxun_fonts::metrics::{FaceStyle, is_twin, with_metrics};
    static MADE: OnceLock<std::sync::Mutex<HashMap<(String, &'static str), Option<String>>>> = OnceLock::new();
    let mut made = MADE.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (stand_in.to_ascii_lowercase(), metrics.name);
    if let Some(family) = made.get(&key) {
        return family.clone();
    }
    let styles = [(false, false), (true, false), (false, true), (true, true)].map(|(bold, italic)| FaceStyle { bold, italic });
    let family = faces_of(stand_in).and_then(|faces| {
        let present: Vec<(&FaceBytes, FaceStyle)> = faces.iter().zip(styles).filter_map(|(face, style)| face.as_ref().map(|face| (face, style))).collect();
        if present.iter().all(|((data, index), style)| is_twin(data, *index, metrics, *style)) {
            return None;
        }
        let name = format!("{stand_in} at {named}'s widths");
        let files: Vec<(Vec<u8>, String)> = present.iter().filter_map(|((data, index), style)| with_metrics(data, *index, metrics, *style)).map(|file| (file, name.clone())).collect();
        (!files.is_empty() && wordcraft_fonts::FontDb::global().add_document_fonts(files) > 0).then_some(name)
    });
    made.insert(key, family.clone());
    family
}

/// What the printed pages of a workbook are set in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextFonts {
    /// (the font the workbook asks for, the family drawn with its metrics),
    /// for each of sans, serif and mono that has one.
    pub drawn: Vec<(String, String)>,
    /// Fonts the workbook is set in for which the machine has neither the
    /// font nor a face with its metrics: their text is measured and drawn
    /// in a standard PDF font, and numbers may not fit their columns.
    pub not_found: Vec<String>,
    /// The width in pixels of a digit of the workbook's default font, as
    /// the faces chosen draw it: the unit its columns are counted in.
    pub digit_px: Option<u32>,
}

/// The pixel width of a digit of `book`'s default font in the text faces
/// of this thread: the widest digit's advance at the font's size, at 96
/// pixels to the inch, rounded, as the application rounds it (Calibri 11
/// and Arial 10 give 7, Times New Roman 12 and the half-em digits of a
/// 12-point CJK font 8).
fn digit_px(book: &gridcraft_model::Workbook) -> Option<u32> {
    use gridcraft_pdf::Font;
    let font = &book.styles.get(gridcraft_model::StyleId::DEFAULT).font;
    let face = Font::styled(Font::family_for(&font.name), false, false);
    let widest = ('0'..='9').map(|digit| face.char_width(digit)).max()?;
    let px = f32::from(widest) / 1000.0 * font.size * 96.0 / 72.0;
    (px.is_finite() && px >= 1.0).then(|| px.round() as u32)
}

/// Choose, for the three families a cell's font is reduced to, the face a
/// workbook's Latin text is measured and drawn in: for each family the
/// font most of the workbook's cell formats name (its default font first),
/// then that font on the machine, or a face with its metrics. Gives the
/// faces to the PDF writer for this thread; `set_text_faces(None)` when
/// the page is done puts the standard fonts back.
pub fn set_text_fonts(book: &gridcraft_model::Workbook) -> TextFonts {
    use gridcraft_pdf::{Family, Font};
    let mut report = TextFonts::default();
    if std::env::var_os("XXUN_PDF_TEXT_FONTS").is_some_and(|v| v.eq_ignore_ascii_case("none")) {
        gridcraft_pdf::set_text_faces(None);
        return report;
    }
    // How many cell formats name each font, the default format counting
    // for the sheet's empty cells and headers.
    let mut named: HashMap<String, usize> = HashMap::new();
    for (id, style) in book.styles.iter() {
        if !style.font.name.is_empty() {
            *named.entry(style.font.name.clone()).or_default() += if id == gridcraft_model::StyleId::DEFAULT { 1000 } else { 1 };
        }
    }
    let mut faces = gridcraft_pdf::TextFaces::default();
    for (family, slot, generic) in [(Family::Sans, &mut faces.sans, "Arial"), (Family::Serif, &mut faces.serif, "Times New Roman"), (Family::Mono, &mut faces.mono, "Courier New")] {
        let asked = named.iter().filter(|(name, _)| Font::family_for(name) == family).max_by_key(|(name, count)| (**count, std::cmp::Reverse((*name).clone()))).map(|(name, _)| name.clone());
        // A family no cell names still sets headers and footers (sans).
        let wanted = asked.clone().unwrap_or_else(|| generic.to_string());
        let found = std::iter::once(wanted.as_str())
            .chain(stand_ins(&wanted).iter().copied())
            .chain(of_script(&wanted).iter().copied())
            .find_map(|candidate| faces_of(candidate).map(|faces| (candidate.to_string(), faces)));
        match (found, asked) {
            (Some((drawn, found)), _) => {
                *slot = found;
                report.drawn.push((wanted, drawn));
            }
            (None, Some(asked)) => report.not_found.push(asked),
            (None, None) => {}
        }
    }
    gridcraft_pdf::set_text_faces(Some(faces));
    report.digit_px = digit_px(book);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stand-in for Symbol has the signs and the Greek of an equation;
    /// a machine with none (no font with half of Symbol's characters) gets
    /// none, and the renderer's look-alikes stand.
    #[test]
    fn the_stand_in_for_symbol_has_what_an_equation_needs() {
        let Some((_, info)) = symbol_stand_in() else {
            eprintln!("skipped: no font of this machine has half of the Symbol font's characters");
            return;
        };
        assert!(covers(info, "+=×−αβΣ∂∞→") >= 8, "{} has too little of an equation", info.family);
        assert!(!is_last_resort(info), "{}", info.family);
    }
}
