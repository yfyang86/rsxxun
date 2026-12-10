# Local changes to deckcraft-pdf

> Since Sprints/S42 this crate is xxun's own, at `crates/xxun-deck-pdf`, and no longer a copy
> under `vendor/`. Where it came from and at which commit: `UPSTREAM.md`. Every
> changed line: `OURS.diff`. Below: why, sprint by sprint, as written at the time.

storytold/deckcraft at `7fbdc085`, `crates/pdf`, copied whole in
Sprints/S39. The sibling crates (`deckcraft-render`, `-text`, `-fonts`,
`-model`) are upstream's at the same commit. The owner's decision is no
upstream pull requests, so this stays until upstream does the same.

## S39 — list marks in the text under a slide

`src/lib.rs`, `text_layer`, marked `LOCAL CHANGE (xxun S39)`, and the
function `glyph_char`. The layout gives each list mark (a bullet, a
number) a run of glyphs with no characters of the paragraph behind it;
the text layer skipped every run whose text was empty, so the picture
showed `• First` and the selectable text said `First`. A mark's
characters are now read back from the face that draws it — the
non-private character of the lowest value that maps to each glyph — and
written with a space after them.

Why it matters: PowerPoint's own PDF carries the marks
(`problems/set03/outputs/real/case07.pptx.office.pdf`: 100 `•`, 2 `–`;
`case06.ppt.office.pdf`: 24 and 11). xxun's pages of the same decks had
none and now have exactly those counts.

Not done: a picture bullet has no character and gets none.

Test: `tests.rs`, `list_marks_are_in_the_page_text_layer`. The crate is
a member of xxun's workspace: `cargo test --release -p deckcraft-pdf`
(22 tests).
