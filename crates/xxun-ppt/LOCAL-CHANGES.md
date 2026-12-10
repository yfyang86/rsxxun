# Local changes to deckcraft-ppt

> Since Sprints/S42 this crate is xxun's own, at `crates/xxun-ppt`, and no longer a copy
> under `vendor/`. Where it came from and at which commit: `UPSTREAM.md`. Every
> changed line: `OURS.diff`. Below: why, sprint by sprint, as written at the time.

This directory is `crates/ppt` of
[storytold/deckcraft](https://github.com/storytold/deckcraft) at commit
`7fbdc085ebfd6ded43abd3d12a87377a7a0fa852` — the commit xxun pins —
unchanged except for the edits marked `LOCAL CHANGE (xxun S02)` and
`LOCAL CHANGE (xxun S07)` and `(xxun S15)`.
`deckcraft-ppt` is licensed under MIT or Apache-2.0 (`LICENSE-MIT`,
`LICENSE-APACHE`).

## Why the copy exists

Every deck xxun reads from a `.ppt`, `.pps` or `.pot` — to `.pptx`, to PDF
in accurate mode, to Markdown in `--ir-mode` — is read by this crate. It
read a table as the group of rectangles and lines PowerPoint 97-2003
stores it as. The reader now hands over a table. Cargo swaps the copy in
with `[patch."https://github.com/storytold/deckcraft"]` in the top-level
`Cargo.toml`; the sibling crates (`deckcraft-model`, `-geom`, `-color`)
stay upstream's, at the same commit.

## The changes

1. **`src/table.rs`** (new): `table_of` turns the shapes of a table group
   into a `deckcraft_model::Table` — columns and rows from the cells'
   edges, a rectangle over several rows or columns into a merged cell, each
   rectangle's text, fill, insets and anchor into its cell, each line into
   the border of the cells it runs along; a slot no rectangle holds is an
   empty cell. Shapes that overlap, or that are neither cells nor lines,
   return `None`.
2. **`src/convert.rs`**, `shape`: a group whose own shape has
   `tableProperties` (`fIsTable`) and whose children `table_of` accepts
   becomes `ShapeKind::Table`; any other group is the group it was.
3. **`src/draw.rs`**: the property id, `prop::TABLE_PROPS` (0x039F).
4. **`src/lib.rs`**: `mod table;`.

Tests: six in `src/table.rs` (a grid, merged cells, a hole, what is not a
table, borders, fill and outline).

## Sprints/S07: hyperlinks and the data of embedded objects

Upstream reads neither the document's hyperlink list nor the actions on
text and shapes, nor the storages of embedded objects; deckcraft's model
has `RunProps::link`, `Shape::click` and writers for both.

1. **`src/doc.rs`**: record types; `Doc` keeps the persist directory and
   the stream; `hyperlinks()` (the `ExHyperlink` entries of `ExObjList`:
   target, location, and the name when PowerPoint 97 wrote the address as
   the name only); `embedded_objects()` (`ExOleEmbed`: id, storage, class).
2. **`src/text.rs`**: `LinkRef`, `link_ref()`; a text block's `links`
   (`InteractiveInfo` then `TxInteractiveInfoAtom`: an action and the range
   of characters it is on).
3. **`src/draw.rs`**: a shape's `click`, `hover` and `ex_obj`
   (`InteractiveInfo` and `ExObjRefAtom` in its client data).
4. **`src/convert.rs`**: `Ctx::hyperlink()` turns an action into the
   model's (`Url`, `Slide`, the jumps of a show; `#Slide N` as LibreOffice
   writes a slide link); runs break at the edges of a linked range and
   carry `link` and `hover`; shapes carry `click` and `hover`; when a deck
   has links every slide gets its id before any is read, so a link can
   name a later slide, and links to slides that were not read are dropped;
   `convert_with_objects` also returns the shapes that show an embedded
   object.
5. **`src/ole.rs`** (new): the storage of an embedded object (inflated
   when deflated, bounded), the datasheet of a Microsoft Graph chart from
   its `Workbook` stream (`Number` 0x0003, `Label` 0x0004, the first chart
   group for the kind), an Excel workbook handed on as bytes.
6. **`src/lib.rs`**: `mod ole;`, `import_with_objects()`, `Embedded`,
   `DataCell`.

Tests: one in `src/text.rs` (linked ranges, with CJK text), one in
`src/doc.rs` (a link named by its address), three in `src/ole.rs` (a
datasheet, CJK labels, damaged streams). The crate's end-to-end builder
(`src/tests.rs`) has no hyperlink list and no object storage: the whole
path is tested from xxun, on real decks (`tests/legacy.rs`,
`deck_links_are_kept_on_their_words`, `deck_chart_data_is_read_into_the_markdown`).

The same changes as one patch against upstream (on top of S02's):
`Sprints/S07-deck-links-charts/upstream/deckcraft-ppt-links-objects.patch`.

## Sprints/S15: a link's text takes the scheme's link colour

**`src/convert.rs`**, `paragraphs`: a run that carries a link has no fill
and no underline of its own. The file stores a colour for it (often
blue) and PowerPoint ignores it: linked text is drawn in the colour
scheme's "accent and hyperlink" colour, underlined. With the run's own
colour kept, deckcraft's renderer and LibreOffice (which also follows the
scheme) drew the same deck in two colours.

Patch: `Sprints/S15-cjk-pages/upstream/deckcraft-ppt-link-colour.patch` (on
top of S07's).

The crate's dev-dependencies need the `krilla` patch of the top-level
`Cargo.toml`, and a patch counts only at the root of a build, so its tests
run from a copy:

    cargo test --release -p xxun-ppt   # from xxun's root; formerly a copy outside the workspace:
    # cp -r <this crate> /tmp/deckcraft-ppt && cd /tmp/deckcraft-ppt
    printf '\n[patch.crates-io]\nkrilla = { git = "https://github.com/storytold/craft-libs", rev = "63196e66f3033a6623eb629af95a104d26986725", version = "=0.8.2" }\n' >> Cargo.toml
    cargo test        # 62 tests: upstream's 51, six of S02, five of S07

The same changes as one patch against upstream:
`Sprints/S02-powerpoint-tables/upstream/deckcraft-ppt-tables.patch`.

## Removing the copy

When upstream reads tables: move the deckcraft pin in `Cargo.toml` to a
commit that does, delete this directory and the
`[patch."https://github.com/storytold/deckcraft"]` section, and run the
harness gate: `powerpoint/ooxml.*/table.*` and
`powerpoint/md.ir/table.celltext` must hold, and `powerpoint/ooxml.*/hyperlink`.

## S28 — what PowerPoint itself writes for three things

`convert.rs`, marked `LOCAL CHANGE (xxun S28)`:

- `index_placeholders`: a slide's placeholder with position −1 (no place
  in the layout; how PowerPoint stores a slide's own) came out as index
  4294967295. The title gets index 0, the others number from 1.
- `number_fields`: a slide-number field on a slide holds the slide's
  number (`first_slide_number` + its place), not `‹#›`.
- `xfrm`: a shape flipped once turns the other way (`360° − rot`): the
  file turns then flips, DrawingML flips then turns.

Each is what PowerPoint's own `.pptx` of the same `.ppt` holds
(`problems/set03/outputs/real`, `case05`–`07`). Tested from xxun
(`tests/legacy.rs`) and by the real-corpus harness; this crate's own
tests do not build outside its workspace.

## S39 — text records outside the drawing

`convert.rs`, marked `LOCAL CHANGE (xxun S39)`: `loose_blocks`,
`has_text`, `take_placed_loose_text`, and their use in `slide` and
`notes`. A slide container that holds `TextHeaderAtom` + text atoms as
its own children, and whose drawing holds no shape with text, was read
as an empty slide (`problems/defects-2026-12-03.md`, 5: two handmade
files; LibreOffice opens neither). Its title blocks (types 0 and 6)
become a title placeholder and the others one body placeholder, placed
by the layout; a notes container's first such block becomes the notes.
A slide with text in its drawing is left as it was. The number placed
is counted per thread for the caller's note.

Test: `tests.rs`, `text_outside_the_drawing_is_placed_only_on_a_slide_without_text`.
