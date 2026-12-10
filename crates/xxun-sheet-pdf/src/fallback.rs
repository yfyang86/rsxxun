//! LOCAL CHANGE (xxun S13). Glyphs for the characters the standard fonts lack.
//!
//! The fourteen standard fonts cover Windows-1252. Everything else — CJK, Cyrillic, Greek, … —
//! was set in a CID font the file only names (`STSong-Light`): a reader without that font shows
//! nothing and extracts nothing. Here the program that writes the PDF gives the faces of its
//! machine once ([`set_fallback_fonts`]), in the order to try them; a character one of them has
//! is drawn with that face's outline, embedded in the page's Type 3 subset beside the Arabic
//! glyphs (`arabic::Subset::fallback_glyph`), with its own advance and a `ToUnicode` entry. A
//! character no face has keeps the named CID font, and the page counts it.
//!
//! No shaping: one character, one glyph, left to right. That is right for Han, kana, Hangul
//! syllables, Cyrillic and Greek; scripts that need shaping (Indic, Thai marks) are drawn
//! unshaped, which is still more than a font the reader may not have.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
    outline::DrawSettings,
};

use crate::Error;

/// Faces tried at most, and the size of one face file.
const MAX_FACES: usize = 16;
const MAX_FACE_BYTES: usize = 64 << 20;

struct Face {
    bytes: Vec<u8>,
    index: u32,
}

impl Face {
    fn font(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(&self.bytes, self.index).ok()
    }
}

static FACES: OnceLock<Vec<Face>> = OnceLock::new();

/// Give the faces to draw characters outside Windows-1252 with: each a font file's bytes and
/// the index of the face in it (0 for a file with one face), in the order to try them. Faces
/// that are not fonts, or too large, are left out. Only the first call counts; it returns how
/// many faces were kept, a later call `None`.
pub fn set_fallback_fonts(fonts: Vec<(Vec<u8>, u32)>) -> Option<usize> {
    let faces: Vec<Face> = fonts
        .into_iter()
        .filter(|(bytes, index)| bytes.len() <= MAX_FACE_BYTES && FontRef::from_index(bytes, *index).is_ok())
        .take(MAX_FACES)
        .map(|(bytes, index)| Face { bytes, index })
        .collect();
    let kept = faces.len();
    FACES.set(faces).ok().map(|()| kept)
}

/// Whether any fallback face was given.
pub fn has_fallback_fonts() -> bool {
    FACES.get().is_some_and(|faces| !faces.is_empty())
}

/// Where a character's glyph is: the face, the glyph, and its advance in 1/1000 em.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// A fallback face by its place in the list; a text face of this thread from [`TEXT_FACE`].
    pub face: usize,
    pub glyph: u32,
    pub advance: u16,
    /// The face is upright or regular where the text asks for italic or bold: the outline is
    /// slanted, or stroked, to say so.
    pub slant: bool,
    pub embolden: bool,
}

// ---------------------------------------------------------------- text faces (xxun S17)

/// LOCAL CHANGE (xxun S17). The first face id of this thread's text faces: family (sans, serif,
/// mono) times four styles (regular, bold, italic, bold italic) follow.
pub(crate) const TEXT_FACE: usize = 1000;

/// The faces Latin text is measured and drawn in, instead of the standard fonts: for each of
/// the three families a font is reduced to, the regular, bold, italic and bold italic face (a
/// font file's bytes and the index of the face in it). `None` keeps the standard font for that
/// family or draws the style from the regular face (stroked for bold, slanted for italic).
#[derive(Clone, Default)]
pub struct TextFaces {
    pub sans: [Option<(std::sync::Arc<Vec<u8>>, u32)>; 4],
    pub serif: [Option<(std::sync::Arc<Vec<u8>>, u32)>; 4],
    pub mono: [Option<(std::sync::Arc<Vec<u8>>, u32)>; 4],
}

thread_local! {
    static TEXT: RefCell<Option<TextFaces>> = const { RefCell::new(None) };
    static TEXT_SEEN: RefCell<HashMap<(u8, char), Option<Found>>> = RefCell::new(HashMap::new());
    static OUTLINES: RefCell<HashMap<(usize, u32, bool), (String, [f32; 4])>> = RefCell::new(HashMap::new());
    /// Whether text faces are set, and what each ASCII character is in each of the twelve
    /// fonts: a sheet of numbers measures the same ten digits a million times.
    static TEXT_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TEXT_ASCII: RefCell<Vec<Option<Option<Found>>>> = const { RefCell::new(Vec::new()) };
}

/// Set, for the documents this thread draws from now on, the faces of Latin text; `None` goes
/// back to the standard fonts. A column sized for a workbook's font holds its numbers only when
/// they are measured in that font's metrics: Helvetica's digits are a tenth wider than
/// Calibri's. The glyphs drawn are embedded in each page's subset, as the fallback glyphs are.
pub fn set_text_faces(faces: Option<TextFaces>) {
    let faces = faces.filter(|f| [&f.sans, &f.serif, &f.mono].iter().any(|family| family[0].as_ref().is_some_and(|(bytes, index)| FontRef::from_index(bytes, *index).is_ok())));
    TEXT_SET.with(|set| set.set(faces.is_some()));
    TEXT.with(|text| *text.borrow_mut() = faces);
    TEXT_SEEN.with(|seen| seen.borrow_mut().clear());
    TEXT_ASCII.with(|ascii| {
        let mut ascii = ascii.borrow_mut();
        ascii.clear();
        ascii.resize(12 * 128, None);
    });
    // The outlines of the faces that were set are another workbook's.
    OUTLINES.with(|outlines| outlines.borrow_mut().retain(|(face, _, _), _| *face < TEXT_FACE));
}

/// (family, style) of a text font: sans, serif, mono; regular, bold, italic, bold italic.
fn slot(font: crate::Font) -> Option<(usize, usize)> {
    use crate::Font as F;
    Some(match font {
        F::Helvetica => (0, 0),
        F::HelveticaBold => (0, 1),
        F::HelveticaOblique => (0, 2),
        F::HelveticaBoldOblique => (0, 3),
        F::TimesRoman => (1, 0),
        F::TimesBold => (1, 1),
        F::TimesItalic => (1, 2),
        F::TimesBoldItalic => (1, 3),
        F::Courier => (2, 0),
        F::CourierBold => (2, 1),
        F::CourierOblique => (2, 2),
        F::CourierBoldOblique => (2, 3),
        F::Symbol => return None,
    })
}

fn with_text_face<T>(family: usize, style: usize, f: impl FnOnce(FontRef<'_>) -> Option<T>) -> Option<T> {
    TEXT.with(|text| {
        let text = text.borrow();
        let faces = match (text.as_ref()?, family) {
            (t, 0) => &t.sans,
            (t, 1) => &t.serif,
            (t, _) => &t.mono,
        };
        let (bytes, index) = faces.get(style)?.as_ref()?;
        f(FontRef::from_index(bytes, *index).ok()?)
    })
}

/// The glyph this thread's text face for `font` has for `ch`: the face of the style when the
/// family has one, else its regular face with the style drawn onto it.
pub(crate) fn text_glyph(font: crate::Font, ch: char) -> Option<Found> {
    if !TEXT_SET.with(std::cell::Cell::get) {
        return None;
    }
    let (family, style) = slot(font)?;
    let key = ((family * 4 + style) as u8, ch);
    let ascii = ((ch as u32) < 128).then(|| usize::from(key.0) * 128 + ch as usize);
    if let Some(at) = ascii {
        if let Some(found) = TEXT_ASCII.with(|seen| seen.borrow().get(at).copied().flatten()) {
            return found;
        }
    } else if let Some(found) = TEXT_SEEN.with(|seen| seen.borrow().get(&key).copied()) {
        return found;
    }
    let find = |from: usize| {
        with_text_face(family, from, |font| {
            let glyph = font.charmap().map(ch).filter(|glyph| glyph.to_u32() != 0 && glyph.to_u32() <= 0xFFFF)?;
            let advance = font.glyph_metrics(Size::new(1000.0), LocationRef::default()).advance_width(glyph)?;
            let advance = if advance.is_finite() { advance.round().clamp(0.0, 4000.0) as u16 } else { return None };
            Some(Found { face: TEXT_FACE + family * 4 + from, glyph: glyph.to_u32(), advance, slant: false, embolden: false })
        })
    };
    // The style's own face; else the bold one slanted or the italic one stroked; else the
    // regular one with both.
    let found = find(style)
        .or_else(|| (style == 3).then(|| find(1).map(|f| Found { slant: true, ..f })).flatten())
        .or_else(|| (style == 3).then(|| find(2).map(|f| Found { embolden: true, ..f })).flatten())
        .or_else(|| (style != 0).then(|| find(0).map(|f| Found { embolden: style & 1 != 0, slant: style & 2 != 0, ..f })).flatten());
    match ascii {
        Some(at) => TEXT_ASCII.with(|seen| {
            if let Some(slot) = seen.borrow_mut().get_mut(at) {
                *slot = Some(found);
            }
        }),
        None => TEXT_SEEN.with(|seen| {
            let mut seen = seen.borrow_mut();
            if seen.len() < MAX_SEEN {
                seen.insert(key, found);
            }
        }),
    }
    found
}

thread_local! {
    /// Characters already looked up on this thread: a sheet measures each of its cells.
    static SEEN: RefCell<HashMap<char, Option<Found>>> = RefCell::new(HashMap::new());
    /// Characters this thread drew in the named CID font since the count was last taken.
    static UNEMBEDDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn note_unembedded() {
    UNEMBEDDED.with(|count| count.set(count.get().saturating_add(1)));
}

/// The characters drawn on this thread, since the last call, for which the file holds no glyph:
/// no fallback face has them (or none was given), so they are set in a font the reader of the
/// PDF must have. For a program that renders through a layer that does not hand the document
/// back ([`crate::PdfDoc::unembedded_chars`] is the same count for one document).
pub fn take_unembedded_chars() -> usize {
    UNEMBEDDED.with(|count| count.replace(0))
}

/// Lookups remembered per thread.
const MAX_SEEN: usize = 1 << 17;

fn find(ch: char) -> Option<Found> {
    for (face, data) in FACES.get()?.iter().enumerate() {
        let Some(font) = data.font() else { continue };
        let Some(glyph) = font.charmap().map(ch).filter(|glyph| glyph.to_u32() != 0 && glyph.to_u32() <= 0xFFFF) else { continue };
        let advance = font.glyph_metrics(Size::new(1000.0), LocationRef::default()).advance_width(glyph).unwrap_or(1000.0);
        // An advance a page can use: a zero-width mark still takes no room, nothing is wider
        // than two ems.
        let advance = if advance.is_finite() { advance.round().clamp(0.0, 2000.0) as u16 } else { 1000 };
        return Some(Found { face, glyph: glyph.to_u32(), advance, slant: false, embolden: false });
    }
    None
}

/// The glyph a fallback face has for `ch`.
pub(crate) fn lookup(ch: char) -> Option<Found> {
    if !has_fallback_fonts() {
        return None;
    }
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if let Some(found) = seen.get(&ch) {
            return *found;
        }
        let found = find(ch);
        if seen.len() < MAX_SEEN {
            seen.insert(ch, found);
        }
        found
    })
}

/// The outline of a glyph of a fallback face at 1000 units to the em, as PDF path operators,
/// with its bounds; `shear` slants it (an italic cell).
pub(crate) fn outline(found: Found, shear: f32) -> Result<(String, [f32; 4]), Error> {
    // (S17) Drawn once a thread: every page of a ledger has the same digits.
    let key = (found.face, found.glyph, shear != 0.0);
    if let Some(drawn) = OUTLINES.with(|outlines| outlines.borrow().get(&key).cloned()) {
        return Ok(drawn);
    }
    let drawn = outline_uncached(found, shear)?;
    OUTLINES.with(|outlines| {
        let mut outlines = outlines.borrow_mut();
        if outlines.len() < MAX_SEEN {
            outlines.insert(key, drawn.clone());
        }
    });
    Ok(drawn)
}

fn outline_uncached(found: Found, shear: f32) -> Result<(String, [f32; 4]), Error> {
    let draw = |font: FontRef<'_>| -> Result<(String, [f32; 4]), Error> {
        let glyph = font.outline_glyphs().get(found.glyph.into()).ok_or_else(|| Error("Missing PDF fallback glyph outline".into()))?;
        let mut pen = crate::arabic::Pen::sheared(shear);
        glyph
            .draw(DrawSettings::unhinted(Size::new(1000.0), LocationRef::default()), &mut pen)
            .map_err(|e| Error(format!("Cannot draw PDF fallback glyph: {e}")))?;
        pen.finish().ok_or_else(|| Error("PDF fallback glyph outline is too large".into()))
    };
    if let Some(text) = found.face.checked_sub(TEXT_FACE) {
        return with_text_face(text / 4, text % 4, |font| Some(draw(font))).unwrap_or_else(|| Err(Error("Missing PDF text font".into())));
    }
    let font = FACES.get().and_then(|faces| faces.get(found.face)).and_then(Face::font).ok_or_else(|| Error("Missing PDF fallback font".into()))?;
    draw(font)
}

#[cfg(test)]
mod tests {
    /// With no faces set, a font is measured by its own table: every other test of the crate
    /// relies on it. (Setting faces is tested from the program that chooses them: the fallback
    /// faces are one per process, and would change what the other tests here measure.)
    #[test]
    fn without_text_faces_the_standard_tables_measure() {
        super::set_text_faces(None);
        assert_eq!(super::text_glyph(crate::Font::Helvetica, '0'), None);
        assert_eq!(crate::Font::Helvetica.char_width('0'), 556);
        // A set of faces with no regular face of any family is no set.
        super::set_text_faces(Some(super::TextFaces::default()));
        assert_eq!(super::text_glyph(crate::Font::Helvetica, '0'), None);
    }
}
