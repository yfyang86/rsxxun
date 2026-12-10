//! The metrics of fonts a machine may lack, and a stand-in face given them
//! (Sprints/S24, S25).
//!
//! A page breaks its lines where the font's widths say and spaces them as
//! the font's height says. A stand-in with other metrics gives another
//! page, whatever its letters look like. For the fonts whose metrics are
//! known here, xxun hands the layout engine the stand-in's file with the
//! original's advance widths and line written into it: the text is laid
//! out as in the document's font and drawn in the stand-in's glyphs.
//!
//! What is known: **every font Office ships or downloads**, and a few of
//! the system's that documents name — 416 faces of 233 families, regular,
//! bold, italic and bold italic — each with its line and the advance of
//! the characters from U+0020 to U+024F and of eighteen others
//! (`office-metrics.bin`, made by `tools/office_metrics.py` from the
//! tables the owner's machine printed, `problems/set03`). Numbers about
//! fonts, not fonts.
//!
//! Where Word does not use the font's own line, the line Word was measured
//! to use (`problems/set03/outputs/pitch.md`): 1.000 / 0.300 for 宋体,
//! ＭＳ 明朝 and their kin, 1.262 / 0.451 for 微软雅黑.
//!
//! A stand-in that already measures like the original (Carlito for
//! Calibri) is left as it is: the check is of the installed file, not of a
//! name.

use std::collections::HashMap;
use std::sync::OnceLock;
use ttf_parser::{Face, GlyphId, Tag};

static TABLE: &[u8] = include_bytes!("office-metrics.bin");

/// The characters a face's widths are kept for beyond U+0020–U+024F, in
/// the table's order (`tools/office_metrics.py`, `CHARS`).
const PROBES: [u32; 18] = [0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x3000, 0x3001, 0x3002, 0x4E2D, 0x6587, 0x306E, 0xD55C, 0xFF0C, 0xFF21, 0xFF71];
const RANGE: std::ops::Range<u32> = 0x20..0x250;
const CHARS: usize = (RANGE.end - RANGE.start) as usize + PROBES.len();

/// Which face of a family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceStyle {
    pub bold: bool,
    pub italic: bool,
}

/// One face of the table: its line as its `hhea` table states it, and its
/// widths (two bytes a character, big-endian, 0xFFFF for none).
#[derive(Debug, Clone, Copy)]
struct TableFace {
    ascender: i16,
    descender: i16,
    line_gap: i16,
    widths: &'static [u8],
}

/// What xxun knows of a font family: its faces, and the line Word gives it
/// where that is not the font's own.
#[derive(Debug)]
pub struct Metrics {
    /// The family's name, lower case.
    pub name: &'static str,
    faces: [Option<TableFace>; 4],
    line: Option<(u16, u16)>,
}

/// The line Word was measured to give these families (ascent, descent, in
/// thousandths of the size): not what their tables say.
fn measured_line(family: &str) -> Option<(u16, u16)> {
    Some(match family {
        "simsun" | "nsimsun" | "simhei" | "kaiti" | "fangsong" | "ms mincho" | "ms pmincho" | "ms gothic" | "ms pgothic" | "ms ui gothic" | "mingliu" | "pmingliu" | "batang" | "batangche" | "gulim" | "gulimche" | "dotum"
        | "dotumche" | "gungsuh" | "gungsuhche" => (1000, 300),
        "microsoft yahei" | "microsoft yahei ui" => (1262, 451),
        // (the height was measured, 1.36 and 1.73; the split is the font's)
        "dengxian" => (1058, 302),
        "malgun gothic" => (1415, 315),
        "times new roman" => (933, 216),
        _ => return None,
    })
}

fn table() -> &'static HashMap<&'static str, Metrics> {
    static FAMILIES: OnceLock<HashMap<&'static str, Metrics>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let mut families: HashMap<&'static str, Metrics> = HashMap::new();
        let data = TABLE;
        let word = |at: usize| data.get(at..at + 2).map_or(0, |b| i16::from_be_bytes([b[0], b[1]]));
        if data.get(..5) != Some(b"XXFM\x01") {
            return families;
        }
        let count = word(5) as u16;
        let mut at = 7;
        for _ in 0..count {
            let Some(&length) = data.get(at) else { break };
            let Some(name) = data.get(at + 1..at + 1 + usize::from(length)).and_then(|b| std::str::from_utf8(b).ok()) else { break };
            at += 1 + usize::from(length);
            let Some(&style) = data.get(at) else { break };
            let Some(widths) = data.get(at + 7..at + 7 + CHARS * 2) else { break };
            let face = TableFace { ascender: word(at + 1), descender: word(at + 3), line_gap: word(at + 5), widths };
            at += 7 + CHARS * 2;
            let family = families.entry(name).or_insert_with(|| Metrics { name, faces: [None; 4], line: measured_line(name) });
            family.faces[usize::from(style & 3)] = Some(face);
        }
        families
    })
}

/// The names documents give fonts of the table that the table has under
/// another: the fonts' own-language names, and older names of the same
/// fonts.
fn alias(canonical: &str) -> &str {
    match canonical {
        "宋体" => "simsun",
        "新宋体" => "nsimsun",
        "黑体" => "simhei",
        "仿宋" | "仿宋_gb2312" | "fangsong_gb2312" => "fangsong",
        "楷体" | "楷体_gb2312" | "kaiti_gb2312" => "kaiti",
        "微软雅黑" => "microsoft yahei",
        "等线" => "dengxian",
        "ms 明朝" => "ms mincho",
        "ms p明朝" => "ms pmincho",
        "ms ゴシック" => "ms gothic",
        "ms pゴシック" => "ms pgothic",
        "メイリオ" => "meiryo",
        "游ゴシック" => "yu gothic",
        "游明朝" => "yu mincho",
        "細明體" => "mingliu",
        "新細明體" => "pmingliu",
        "微軟正黑體" => "microsoft jhenghei",
        "바탕" => "batang",
        "바탕체" => "batangche",
        "굴림" => "gulim",
        "굴림체" => "gulimche",
        "돋움" => "dotum",
        "돋움체" => "dotumche",
        "궁서" => "gungsuh",
        "맑은 고딕" => "malgun gothic",
        other => other,
    }
}

/// The metrics of the font `canonical` names (lower case, as
/// `fonts::canonical` writes it), when xxun knows them.
pub fn metrics_of(canonical: &str) -> Option<&'static Metrics> {
    table().get(alias(canonical)).filter(|family| family.faces[0].is_some())
}

/// The font Word draws Chinese text in when the font named is a Japanese
/// one without the simplified characters: 微软雅黑 (`problems/set03`: the
/// 18.24 pt lines of `d11_cjk` are its lines).
pub fn borrowed_for_chinese(metrics: &'static Metrics) -> &'static Metrics {
    match metrics.name {
        "ms mincho" | "ms pmincho" | "ms gothic" | "ms pgothic" | "ms ui gothic" | "meiryo" | "meiryo ui" | "yu gothic" | "yu gothic ui" | "yu mincho" => metrics_of("microsoft yahei").unwrap_or(metrics),
        _ => metrics,
    }
}

impl Metrics {
    /// The face of `style`: its own, or the nearest the family has (a
    /// family with no bold italic takes the italic's widths, one with no
    /// bold the regular's — Word then emboldens or slants the same face).
    fn face(&self, style: FaceStyle) -> Option<&TableFace> {
        let order: [usize; 4] = match (style.bold, style.italic) {
            (false, false) => [0, 0, 0, 0],
            (true, false) => [1, 0, 0, 0],
            (false, true) => [2, 0, 0, 0],
            (true, true) => [3, 2, 1, 0],
        };
        order.iter().find_map(|at| self.faces[*at].as_ref())
    }

    /// The width of `c` in this family's `style`, thousandths of the size.
    /// `None`: the table does not say, and the stand-in's own is kept.
    pub fn width(&self, c: char, style: FaceStyle) -> Option<u16> {
        let face = self.face(style)?;
        let code = c as u32;
        let at = if RANGE.contains(&code) { Some((code - RANGE.start) as usize) } else { PROBES.iter().position(|probe| *probe == code).map(|i| (RANGE.end - RANGE.start) as usize + i) };
        let of = |at: usize| face.widths.get(at * 2..at * 2 + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).filter(|width| *width != 0xFFFF);
        if let Some(width) = at.and_then(of) {
            return Some(width);
        }
        // An East Asian font: every ideograph, kana and hangul is as wide
        // as the one the table holds.
        let ideograph = of((RANGE.end - RANGE.start) as usize + 11)?;
        matches!(code, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF).then_some(ideograph)
    }

    /// Whether the family is an East Asian font: it has an ideograph.
    pub fn is_east_asian(&self) -> bool {
        self.width('中', FaceStyle { bold: false, italic: false }).is_some()
    }

    /// The ascent and descent of a line of this family as Word sets it,
    /// thousandths of the size: measured where Word departs from the font,
    /// else the font's ascender with its line gap above it, and its
    /// descender.
    pub fn line(&self, style: FaceStyle) -> (u16, u16) {
        if let Some(line) = self.line {
            return line;
        }
        let Some(face) = self.face(style) else { return (1000, 250) };
        ((i32::from(face.ascender) + i32::from(face.line_gap).max(0)).clamp(1, 4000) as u16, face.descender.unsigned_abs().min(4000))
    }
}

/// A face's advance for `c`, thousandths of the size; `None` when the face
/// has no glyph for it.
fn advance(face: &Face<'_>, c: char) -> Option<u16> {
    let glyph = face.glyph_index(c)?;
    Some((f32::from(face.glyph_hor_advance(glyph)?) * 1000.0 / f32::from(face.units_per_em())).round() as u16)
}

/// Whether the face in `data` already measures like `metrics`: its line
/// within a hundredth of the size, and nineteen in twenty of the letters,
/// digits and signs of ASCII and Latin-1 that both have within three
/// thousandths — and, for an East Asian font, its ideograph too.
pub fn is_twin(data: &[u8], index: u32, metrics: &Metrics, style: FaceStyle) -> bool {
    let Ok(face) = Face::parse(data, index) else { return false };
    let upem = f32::from(face.units_per_em());
    let (ascent, descent) = metrics.line(style);
    let own_ascent = (f32::from(face.ascender()) + f32::from(face.line_gap()).max(0.0)) * 1000.0 / upem;
    let own_descent = f32::from(face.descender()).abs() * 1000.0 / upem;
    if (own_ascent - f32::from(ascent)).abs() > 10.0 || (own_descent - f32::from(descent)).abs() > 10.0 {
        return false;
    }
    let (mut seen, mut alike) = (0usize, 0usize);
    for c in (0x21u32..0x100).filter_map(char::from_u32).chain(['中']) {
        let (Some(own), Some(want)) = (advance(&face, c), metrics.width(c, style)) else { continue };
        seen += 1;
        alike += usize::from(own.abs_diff(want) <= 3);
    }
    seen > 20 && alike * 20 >= seen * 19
}

/// The face at `index` of `data` as a font file of its own, with
/// `metrics`' advance widths and line. `None` when the file cannot be read
/// as a font with horizontal metrics.
pub fn with_metrics(data: &[u8], index: u32, metrics: &Metrics, style: FaceStyle) -> Option<Vec<u8>> {
    let face = Face::parse(data, index).ok()?;
    let upem = f32::from(face.units_per_em());
    let glyphs = face.number_of_glyphs();
    let to_units = |thousandths: u16| (f32::from(thousandths) * upem / 1000.0).round().clamp(0.0, 65535.0) as u16;

    // The character of each glyph: the first the character map gives it.
    let mut chars: Vec<Option<char>> = vec![None; usize::from(glyphs)];
    if let Some(cmap) = face.tables().cmap {
        for subtable in cmap.subtables.into_iter().filter(|subtable| subtable.is_unicode()) {
            subtable.codepoints(|code| {
                if let (Some(c), Some(glyph)) = (char::from_u32(code), subtable.glyph_index(code)) {
                    if let Some(slot) = chars.get_mut(usize::from(glyph.0)) {
                        slot.get_or_insert(c);
                    }
                }
            });
        }
    }

    let mut hmtx = Vec::with_capacity(usize::from(glyphs) * 4);
    for glyph in 0..glyphs {
        let own = face.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0);
        let wanted = chars[usize::from(glyph)].and_then(|c| metrics.width(c, style)).map(to_units);
        // A glyph that advances nothing (a combining mark) stays so.
        let advance = if own == 0 { 0 } else { wanted.unwrap_or(own) };
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(&face.glyph_hor_side_bearing(GlyphId(glyph)).unwrap_or(0).to_be_bytes());
    }

    let raw = face.raw_face();
    let line = metrics.line(style);
    let (ascent, descent) = (to_units(line.0) as i16, -(to_units(line.1) as i16));
    let mut tables: Vec<(Tag, Vec<u8>)> = Vec::new();
    for record in raw.table_records {
        let start = record.offset as usize;
        let mut table = data.get(start..start.checked_add(record.length as usize)?)?.to_vec();
        match &record.tag.to_bytes() {
            b"hmtx" => table = hmtx.clone(),
            b"hhea" if table.len() >= 36 => {
                table[4..6].copy_from_slice(&ascent.to_be_bytes());
                table[6..8].copy_from_slice(&descent.to_be_bytes());
                table[8..10].copy_from_slice(&0i16.to_be_bytes());
                table[34..36].copy_from_slice(&glyphs.to_be_bytes());
            }
            b"OS/2" if table.len() >= 78 => {
                table[68..70].copy_from_slice(&ascent.to_be_bytes());
                table[70..72].copy_from_slice(&descent.to_be_bytes());
                table[72..74].copy_from_slice(&0i16.to_be_bytes());
                table[74..76].copy_from_slice(&(ascent as u16).to_be_bytes());
                table[76..78].copy_from_slice(&descent.unsigned_abs().to_be_bytes());
            }
            // Per-size widths made for the old advances would contradict
            // the new ones.
            b"hdmx" | b"LTSH" | b"VDMX" => continue,
            _ => {}
        }
        tables.push((record.tag, table));
    }
    if !tables.iter().any(|(tag, _)| &tag.to_bytes() == b"hmtx") || !tables.iter().any(|(tag, _)| &tag.to_bytes() == b"hhea") {
        return None;
    }
    Some(sfnt(tables))
}

/// The face at `index` of `data` as a font file of its own under another
/// family name: its glyphs, its metrics, its character map, and a `name`
/// table that says `family`, Regular. For a font the layout looks up by
/// name and the machine has under no such name (`fonts::preload_symbol`).
pub fn renamed(data: &[u8], index: u32, family: &str) -> Option<Vec<u8>> {
    renamed_with(data, index, family, &[])
}

/// The Symbol font's encoding: what each of its codes draws, as Unicode
/// (Adobe's table; the angle brackets by the mathematical ones too, which
/// more fonts have).
pub const SYMBOL_ENCODING: &[(u8, &[char])] = &[
    (0x22, &['∀']), (0x24, &['∃']), (0x27, &['∋']), (0x2A, &['∗']), (0x2D, &['−']), (0x40, &['≅']),
    (0x41, &['Α']), (0x42, &['Β']), (0x43, &['Χ']), (0x44, &['Δ', '∆']), (0x45, &['Ε']), (0x46, &['Φ']), (0x47, &['Γ']), (0x48, &['Η']), (0x49, &['Ι']), (0x4A, &['ϑ']), (0x4B, &['Κ']),
    (0x4C, &['Λ']), (0x4D, &['Μ']), (0x4E, &['Ν']), (0x4F, &['Ο']), (0x50, &['Π']), (0x51, &['Θ']), (0x52, &['Ρ']), (0x53, &['Σ']), (0x54, &['Τ']), (0x55, &['Υ']), (0x56, &['ς']),
    (0x57, &['Ω', 'Ω']), (0x58, &['Ξ']), (0x59, &['Ψ']), (0x5A, &['Ζ']), (0x5C, &['∴']), (0x5E, &['⊥']), (0x60, &['‾', '¯']),
    (0x61, &['α']), (0x62, &['β']), (0x63, &['χ']), (0x64, &['δ']), (0x65, &['ε']), (0x66, &['φ']), (0x67, &['γ']), (0x68, &['η']), (0x69, &['ι']), (0x6A, &['ϕ', 'φ']), (0x6B, &['κ']),
    (0x6C, &['λ']), (0x6D, &['μ', 'µ']), (0x6E, &['ν']), (0x6F, &['ο']), (0x70, &['π']), (0x71, &['θ']), (0x72, &['ρ']), (0x73, &['σ']), (0x74, &['τ']), (0x75, &['υ']), (0x76, &['ϖ']),
    (0x77, &['ω']), (0x78, &['ξ']), (0x79, &['ψ']), (0x7A, &['ζ']), (0x7E, &['∼', '~']),
    (0xA0, &['€']), (0xA1, &['ϒ']), (0xA2, &['′']), (0xA3, &['≤']), (0xA4, &['⁄', '/']), (0xA5, &['∞']), (0xA6, &['ƒ']), (0xA7, &['♣']), (0xA8, &['♦']), (0xA9, &['♥']), (0xAA, &['♠']),
    (0xAB, &['↔']), (0xAC, &['←']), (0xAD, &['↑']), (0xAE, &['→']), (0xAF, &['↓']), (0xB0, &['°']), (0xB1, &['±']), (0xB2, &['″']), (0xB3, &['≥']), (0xB4, &['×']), (0xB5, &['∝']),
    (0xB6, &['∂']), (0xB7, &['•']), (0xB8, &['÷']), (0xB9, &['≠']), (0xBA, &['≡']), (0xBB, &['≈']), (0xBC, &['…']), (0xBD, &['⏐', '|']), (0xBE, &['⎯', '─', '—']), (0xBF, &['↵']),
    (0xC0, &['ℵ']), (0xC1, &['ℑ']), (0xC2, &['ℜ']), (0xC3, &['℘']), (0xC4, &['⊗']), (0xC5, &['⊕']), (0xC6, &['∅']), (0xC7, &['∩']), (0xC8, &['∪']), (0xC9, &['⊃']), (0xCA, &['⊇']),
    (0xCB, &['⊄']), (0xCC, &['⊂']), (0xCD, &['⊆']), (0xCE, &['∈']), (0xCF, &['∉']), (0xD0, &['∠']), (0xD1, &['∇']), (0xD2, &['®']), (0xD3, &['©']), (0xD4, &['™']), (0xD5, &['∏']),
    (0xD6, &['√']), (0xD7, &['⋅', '·']), (0xD8, &['¬']), (0xD9, &['∧']), (0xDA, &['∨']), (0xDB, &['⇔']), (0xDC, &['⇐']), (0xDD, &['⇑']), (0xDE, &['⇒']), (0xDF, &['⇓']),
    (0xE0, &['◊']), (0xE1, &['〈', '⟨', '<']), (0xE2, &['®']), (0xE3, &['©']), (0xE4, &['™']), (0xE5, &['∑']),
    (0xE6, &['⎛']), (0xE7, &['⎜']), (0xE8, &['⎝']), (0xE9, &['⎡']), (0xEA, &['⎢']), (0xEB, &['⎣']), (0xEC, &['⎧']), (0xED, &['⎨']), (0xEE, &['⎩']), (0xEF, &['⎪']),
    (0xF1, &['〉', '⟩', '>']), (0xF2, &['∫']), (0xF3, &['⌠']), (0xF4, &['⎮']), (0xF5, &['⌡']), (0xF6, &['⎞']), (0xF7, &['⎟']), (0xF8, &['⎠']), (0xF9, &['⎤']), (0xFA, &['⎥']), (0xFB, &['⎦']),
    (0xFC, &['⎫']), (0xFD, &['⎬']), (0xFE, &['⎭']),
];

/// A face as the Symbol font: under that name, and with each code of the
/// Symbol encoding — at U+F000 + the code, where a symbol font keeps its
/// glyphs and where a renderer looks first — drawing the face's own glyph
/// for the character the code stands for. Codes of printable ASCII the
/// table does not name (digits, `+`, `=`, brackets) draw themselves.
pub fn as_symbol(data: &[u8], index: u32) -> Option<Vec<u8>> {
    let mut codes: Vec<(u32, &[char])> = SYMBOL_ENCODING.iter().map(|(code, chars)| (0xF000 + u32::from(*code), *chars)).collect();
    const ASCII: [[char; 1]; 95] = {
        let mut table = [[' '; 1]; 95];
        let mut i = 0;
        while i < 95 {
            table[i] = [(0x20 + i as u8) as char];
            i += 1;
        }
        table
    };
    for (i, own) in ASCII.iter().enumerate() {
        let code = 0x20 + i as u8;
        if !SYMBOL_ENCODING.iter().any(|(named, _)| *named == code) {
            codes.push((0xF000 + u32::from(code), own));
        }
    }
    renamed_with(data, index, "Symbol", &codes)
}

/// [`renamed`], with `extra` code points added to the character map: each
/// draws the glyph of the first of its characters the face has.
fn renamed_with(data: &[u8], index: u32, family: &str, extra: &[(u32, &[char])]) -> Option<Vec<u8>> {
    let face = Face::parse(data, index).ok()?;
    let strings: [(u16, &str); 5] = [(1, family), (2, "Regular"), (3, family), (4, family), (6, family)];
    let mut name = Vec::new();
    name.extend_from_slice(&0u16.to_be_bytes());
    name.extend_from_slice(&(strings.len() as u16).to_be_bytes());
    name.extend_from_slice(&((6 + 12 * strings.len()) as u16).to_be_bytes());
    let mut storage: Vec<u8> = Vec::new();
    for (id, text) in strings {
        let encoded: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        // Windows platform, Unicode BMP, US English.
        for field in [3u16, 1, 0x409, id, encoded.len() as u16, storage.len() as u16] {
            name.extend_from_slice(&field.to_be_bytes());
        }
        storage.extend_from_slice(&encoded);
    }
    name.extend_from_slice(&storage);
    let mut tables: Vec<(Tag, Vec<u8>)> = Vec::new();
    for record in face.raw_face().table_records {
        let start = record.offset as usize;
        let table = data.get(start..start.checked_add(record.length as usize)?)?.to_vec();
        let table = match &record.tag.to_bytes() {
            b"name" => name.clone(),
            b"cmap" if !extra.is_empty() => character_map(&face, extra)?,
            _ => table,
        };
        tables.push((record.tag, table));
    }
    tables.iter().any(|(tag, _)| &tag.to_bytes() == b"name").then(|| sfnt(tables))
}

/// A `cmap` table holding the face's own character map and `extra`: one
/// subtable of format 12 (Windows, full Unicode), which every reader takes.
fn character_map(face: &Face<'_>, extra: &[(u32, &[char])]) -> Option<Vec<u8>> {
    let mut map: std::collections::BTreeMap<u32, u16> = std::collections::BTreeMap::new();
    for subtable in face.tables().cmap?.subtables.into_iter().filter(|subtable| subtable.is_unicode()) {
        subtable.codepoints(|code| {
            if let Some(glyph) = subtable.glyph_index(code) {
                map.entry(code).or_insert(glyph.0);
            }
        });
    }
    for (code, chars) in extra {
        if let Some(glyph) = chars.iter().find_map(|c| face.glyph_index(*c)) {
            map.insert(*code, glyph.0);
        }
    }
    // Runs of consecutive codes drawing consecutive glyphs.
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (code, glyph) in map {
        match groups.last_mut() {
            Some((start, end, first)) if *end + 1 == code && *first + (code - *start) == u32::from(glyph) => *end = code,
            _ => groups.push((code, code, u32::from(glyph))),
        }
    }
    let mut out = Vec::with_capacity(28 + groups.len() * 12);
    out.extend_from_slice(&[0, 0, 0, 1]); // version 0, one subtable
    out.extend_from_slice(&[0, 3, 0, 10]); // Windows, UCS-4
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(&[0, 12, 0, 0]); // format 12, reserved
    out.extend_from_slice(&((16 + groups.len() * 12) as u32).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes()); // language
    out.extend_from_slice(&(groups.len() as u32).to_be_bytes());
    for (start, end, glyph) in groups {
        for field in [start, end, glyph] {
            out.extend_from_slice(&field.to_be_bytes());
        }
    }
    Some(out)
}

/// A font file of `tables`.
fn sfnt(mut tables: Vec<(Tag, Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| tag.to_bytes());
    let count = tables.len() as u16;
    let postscript = tables.iter().any(|(tag, _)| matches!(&tag.to_bytes(), b"CFF " | b"CFF2"));
    let entry_selector = 15 - count.max(1).leading_zeros() as u16;
    let search_range = (1u16 << entry_selector) * 16;
    let mut out = Vec::new();
    out.extend_from_slice(if postscript { b"OTTO" } else { &[0, 1, 0, 0] });
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&(count * 16 - search_range).to_be_bytes());
    let checksum = |bytes: &[u8]| bytes.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    });
    let mut offset = 12 + usize::from(count) * 16;
    let mut head_at = None;
    for (tag, table) in &mut tables {
        if &tag.to_bytes() == b"head" && table.len() >= 12 {
            table[8..12].copy_from_slice(&[0; 4]);
            head_at = Some(offset);
        }
        out.extend_from_slice(&tag.to_bytes());
        out.extend_from_slice(&checksum(table).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(table.len() as u32).to_be_bytes());
        offset += table.len().next_multiple_of(4);
    }
    for (_, table) in &tables {
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    if let Some(at) = head_at {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[at + 8..at + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGULAR: FaceStyle = FaceStyle { bold: false, italic: false };
    const BOLD: FaceStyle = FaceStyle { bold: true, italic: false };
    const ITALIC: FaceStyle = FaceStyle { bold: false, italic: true };
    const BOLD_ITALIC: FaceStyle = FaceStyle { bold: true, italic: true };

    fn machine_face(names: &[&str]) -> Option<Vec<u8>> {
        names.iter().find_map(|name| ["/usr/share/fonts/truetype/crosextra", "/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/truetype/liberation"].iter().find_map(|dir| std::fs::read(format!("{dir}/{name}")).ok()))
    }

    #[test]
    fn the_table_reads_and_knows_the_fonts_documents_name() {
        assert!(table().len() > 200, "{} families", table().len());
        for family in ["cambria", "calibri", "times new roman", "arial", "verdana", "tahoma", "consolas", "georgia", "courier new", "aptos", "simsun", "simhei", "microsoft yahei", "ms mincho", "ms pgothic", "malgun gothic", "pmingliu"] {
            assert!(metrics_of(family).is_some(), "{family}");
        }
        // By the names documents written in their own language give them.
        for (name, family) in [("宋体", "simsun"), ("黑体", "simhei"), ("ms 明朝", "ms mincho"), ("微软雅黑", "microsoft yahei"), ("맑은 고딕", "malgun gothic"), ("仿宋_gb2312", "fangsong")] {
            assert_eq!(metrics_of(name).map(|m| m.name), Some(family), "{name}");
        }
        assert!(metrics_of("no such font").is_none());
    }

    /// The numbers of `problems/set03/outputs/metrics-office.json`, and of
    /// the fonts Word embedded in its PDFs (S24's table, which this one
    /// replaces: the same widths, now for every letter and style).
    #[test]
    fn widths_are_the_fonts_own() {
        let cambria = metrics_of("cambria").unwrap();
        for (c, style, width) in [('o', REGULAR, 531), ('e', REGULAR, 488), ('1', REGULAR, 554), (' ', REGULAR, 220), ('o', BOLD, 569), ('1', BOLD, 592), ('o', ITALIC, 507), ('1', ITALIC, 528)] {
            assert_eq!(cambria.width(c, style), Some(width), "{c} {style:?}");
        }
        // Letters Word's pages did not hold, and the fourth style: no guess.
        for c in ['j', 'k', 'x', 'z', 'Q', 'é', 'ß'] {
            assert!(cambria.width(c, REGULAR).is_some_and(|w| (150..1200).contains(&w)), "{c}");
        }
        assert_ne!(cambria.width('o', BOLD_ITALIC), cambria.width('o', ITALIC), "bold italic has its own widths");
        assert_eq!(cambria.width('中', REGULAR), None, "a Latin font has no ideograph: the stand-in's is kept");
        assert_eq!(cambria.line(REGULAR), (950, 222));
        assert!(!cambria.is_east_asian() && metrics_of("batang").unwrap().is_east_asian() && metrics_of("微软雅黑").unwrap().is_east_asian());

        let song = metrics_of("宋体").unwrap();
        for (c, width) in [('a', 500), ('W', 500), ('1', 500), (' ', 500), ('é', 500), ('中', 1000), ('，', 1000), ('“', 1000), ('語', 1000), ('한', 1000)] {
            assert_eq!(song.width(c, REGULAR), Some(width), "{c}");
        }
        assert_eq!(song.width('a', BOLD), Some(500), "one face: the bold is the regular, emboldened");
        assert_eq!(song.line(REGULAR), (1000, 300), "as Word sets it, not as the font says (859 / 141)");

        // A proportional East Asian font: its own Latin, whole ideographs.
        let yahei = metrics_of("微软雅黑").unwrap();
        assert_eq!((yahei.width('a', REGULAR), yahei.width('W', REGULAR), yahei.width('中', REGULAR)), (Some(553), Some(1018), Some(1000)));
        assert_eq!(yahei.line(REGULAR), (1262, 451));
        assert_eq!(borrowed_for_chinese(metrics_of("ms mincho").unwrap()).name, "microsoft yahei");
        assert_eq!(borrowed_for_chinese(song).name, "simsun");
    }

    /// The pairings every tool believes, against the files of this
    /// machine: which stand-ins are twins. Skipped where a face is absent.
    #[test]
    fn stand_ins_are_checked_not_believed() {
        for (file, family, twin) in [
            ("Carlito-Regular.ttf", "calibri", true),
            ("Carlito-Bold.ttf", "calibri", true),
            ("Caladea-Regular.ttf", "cambria", false),
            ("LiberationSans-Regular.ttf", "arial", true),
            ("LiberationSerif-Regular.ttf", "times new roman", true),
            ("LiberationMono-Regular.ttf", "courier new", true),
            ("DejaVuSans.ttf", "verdana", false),
        ] {
            let Some(data) = machine_face(&[file]) else {
                eprintln!("skipped: {file} is not on this machine");
                continue;
            };
            let style = FaceStyle { bold: file.contains("Bold"), italic: false };
            assert_eq!(is_twin(&data, 0, metrics_of(family).unwrap(), style), twin, "{file} for {family}");
        }
    }

    /// A face under another name: the name is all that changes.
    #[test]
    fn a_face_takes_a_name_and_keeps_everything_else() {
        let Some(data) = machine_face(&["DejaVuSerif.ttf", "DejaVuSans.ttf", "LiberationSerif-Regular.ttf", "Caladea-Regular.ttf"]) else {
            eprintln!("skipped: none of the four faces is on this machine");
            return;
        };
        let symbol = renamed(&data, 0, "Symbol").expect("a font file");
        let (before, after) = (Face::parse(&data, 0).unwrap(), Face::parse(&symbol, 0).unwrap());
        let family = after.names().into_iter().find(|name| name.name_id == ttf_parser::name_id::FAMILY).and_then(|name| name.to_string());
        assert_eq!(family.as_deref(), Some("Symbol"));
        assert_eq!(after.number_of_glyphs(), before.number_of_glyphs());
        for c in ['+', '=', 'a', 'α', '×'] {
            assert_eq!(after.glyph_index(c), before.glyph_index(c), "{c}");
            assert_eq!(advance(&after, c), advance(&before, c), "{c}");
        }
    }

    /// A face as Symbol: the codes of the Symbol encoding draw the glyphs
    /// of the characters they stand for, and the face's own characters
    /// still draw themselves.
    #[test]
    fn a_face_as_the_symbol_font() {
        let Some(data) = machine_face(&["DejaVuSerif.ttf", "DejaVuSans.ttf"]) else {
            eprintln!("skipped: neither DejaVu face is on this machine");
            return;
        };
        let symbol = as_symbol(&data, 0).expect("a font file");
        let (before, after) = (Face::parse(&data, 0).unwrap(), Face::parse(&symbol, 0).unwrap());
        let family = after.names().into_iter().find(|name| name.name_id == ttf_parser::name_id::FAMILY).and_then(|name| name.to_string());
        assert_eq!(family.as_deref(), Some("Symbol"));
        for (code, stands_for) in [(0x2B, '+'), (0x3D, '='), (0xB4, '×'), (0x2D, '−'), (0x61, 'α'), (0x53, 'Σ'), (0xB6, '∂'), (0xCE, '∈'), (0xE6, '⎛'), (0xF8, '⎠'), (0x31, '1')] {
            let pua = char::from_u32(0xF000 + code).unwrap();
            assert!(before.glyph_index(pua).is_none(), "the face had nothing at {code:#x}");
            assert_eq!(after.glyph_index(pua), before.glyph_index(stands_for), "{code:#x} draws {stands_for}");
            assert!(after.glyph_index(pua).is_some(), "{stands_for}");
        }
        for c in ['a', 'α', '×', '中'] {
            assert_eq!(after.glyph_index(c), before.glyph_index(c), "{c} is still itself");
        }
    }

    /// With a face of the machine (any of three common ones): the patched
    /// file is a font again, its widths and line are the table's, its
    /// outlines the face's own; and it then passes the check it failed.
    #[test]
    fn a_face_takes_the_metrics_and_keeps_its_glyphs() {
        let Some(data) = machine_face(&["Caladea-Regular.ttf", "DejaVuSerif.ttf", "LiberationSerif-Regular.ttf"]) else {
            eprintln!("skipped: none of the three faces is on this machine");
            return;
        };
        let cambria = metrics_of("cambria").unwrap();
        assert!(!is_twin(&data, 0, cambria, REGULAR), "none of them measures like Cambria");
        let patched = with_metrics(&data, 0, cambria, REGULAR).expect("a font file");
        let (before, after) = (Face::parse(&data, 0).unwrap(), Face::parse(&patched, 0).unwrap());
        assert_eq!(after.number_of_glyphs(), before.number_of_glyphs());
        assert_eq!((advance(&after, 'o'), advance(&after, '1'), advance(&after, 'z')), (Some(531), Some(554), cambria.width('z', REGULAR)));
        let upem = f32::from(after.units_per_em());
        assert!((f32::from(after.ascender()) * 1000.0 / upem - 950.0).abs() < 1.0 && (f32::from(after.descender()) * 1000.0 / upem + 222.0).abs() < 1.0);
        let glyph = after.glyph_index('g').unwrap();
        assert_eq!(after.glyph_bounding_box(glyph), before.glyph_bounding_box(before.glyph_index('g').unwrap()), "the same outline");
        assert!(is_twin(&patched, 0, cambria, REGULAR));

        let song = metrics_of("simsun").unwrap();
        let fixed = with_metrics(&data, 0, song, REGULAR).expect("a font file");
        let face = Face::parse(&fixed, 0).unwrap();
        assert_eq!((advance(&face, 'i'), advance(&face, 'W')), (Some(500), Some(500)));
    }
}
