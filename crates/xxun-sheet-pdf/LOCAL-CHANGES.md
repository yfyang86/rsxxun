# Local changes to gridcraft-pdf

> Since Sprints/S42 this crate is xxun's own, at `crates/xxun-sheet-pdf`, and no longer a copy
> under `vendor/`. Where it came from and at which commit: `UPSTREAM.md`. Every
> changed line: `OURS.diff`. Below: why, sprint by sprint, as written at the time.

This directory is `crates/pdf` of
[storytold/gridcraft](https://github.com/storytold/gridcraft) at commit
`1b92ec071e407895f4245b238bf4063ef1efdb68` — the commit xxun pins —
unchanged except for the edits marked `LOCAL CHANGE (xxun S13)` and
`LOCAL CHANGE (xxun S17)`.
`gridcraft-pdf` is licensed under MIT or Apache-2.0 (`LICENSE-MIT`,
`LICENSE-APACHE`). `Cargo.toml` spells out the dependencies the
workspace's gave it.

## Sprints/S13: glyphs for the characters the standard fonts lack

Upstream sets text outside Windows-1252 — CJK, Cyrillic, Greek — in a CID
font the file only names (`STSong-Light`, Adobe-GB1): a reader without
that font shows nothing and extracts nothing. It already embeds one
script, Arabic, as Type 3 subsets of the outlines a page uses.

1. **`src/fallback.rs`** (new): `set_fallback_fonts` (the faces of the
   machine, given once by the program, in the order to try them),
   `has_fallback_fonts`, `take_unembedded_chars`; the lookup of a
   character's glyph and advance, remembered per thread; the glyph's
   outline as PDF path operators.
2. **`src/arabic.rs`**: `Pen` is shared with the fallback glyphs
   (`Pen::sheared`, `Pen::finish`); `Subset::fallback_glyph` puts such a
   glyph in the page's subset beside the Arabic ones: emboldened for a
   bold cell, slanted for an italic one, with its `ToUnicode` entry.
3. **`src/lib.rs`**: `Font::char_width` gives the advance of the glyph
   that will be drawn, so a cell is measured as it is set;
   `Page::standard_text` sets a run in the standard font, in a batch of
   the embedded subset, or — for a character no face has — in the named
   CID font as before, and counts those (`PdfDoc::unembedded_chars`).

## Sprints/S17: Latin text in the metrics of the workbook's font

Upstream measures and draws Latin text with the width tables of the
standard fonts. A column sized for Calibri is a tenth too narrow for
Helvetica: numbers are rounded or shown as `####`.

1. **`src/fallback.rs`**: `TextFaces` and `set_text_faces` — for the
   calling thread, the regular, bold, italic and bold italic face of each
   of the three families a font is reduced to; `text_glyph` (the glyph and
   advance of a character in the face of a font, the style drawn onto the
   regular face when the family lacks it), remembered per thread with a
   direct table for ASCII; outlines drawn once a thread.
2. **`src/lib.rs`**: `Font::char_width` asks the text face first;
   `Page::standard_text` draws a character with the text face's glyph when
   there is one, then as before; the codes of embedded glyphs are written
   as the shorter of a hex and a literal string.
3. **`src/arabic.rs`**: `Subset::fallback_glyph` takes the text face's
   glyph before a fallback face's; the procedure of a text or fallback
   glyph is written once for the document and named by every page that
   draws it (`Glyph::shared`; a page of a ledger no longer carries its own
   copy of the ten digits). Arabic glyphs are written per page, as before.

With no face given nothing changes: the content streams are upstream's,
and upstream's 56 tests pass as they are (`cargo test` in this directory).
The new path is tested from xxun, which chooses the faces
(`src/pipeline/accurate/fonts.rs`; `tests/legacy.rs`,
`a_printed_workbook_embeds_the_glyphs_the_standard_fonts_lack`): the
setting is one per process, and a test here that set it would change
what every other test of the crate measures.

Not done here: shaping (one character, one glyph), vertical text, and
the lines the Arabic path lays out, which keep the CID font for their
non-Arabic, non-Latin characters.

The same changes as one patch against upstream:
`Sprints/S17-latin-metrics/upstream/gridcraft-pdf-embedded-glyphs.patch`
(S13 and S17 together; it replaces S13's).

## Removing the copy

When upstream embeds these glyphs (or takes fonts from its caller): move
the gridcraft pin in `Cargo.toml` to that commit, delete this directory
and the `[patch."https://github.com/storytold/gridcraft"]` section, and
run the harness gate: `excel/pdf.accurate/token`, `page.token` and
`font.portable` must hold, on the CJK cases in particular ("By script").
