# Local changes to craft-doc-binary

> Since Sprints/S42 this crate is xxun's own, at `crates/xxun-docbin`, and no longer a copy
> under `vendor/`. Where it came from and at which commit: `UPSTREAM.md`. Every
> changed line: `OURS.diff`. Below: why, sprint by sprint, as written at the time.

This directory is `crates/doc-binary` of
[storytold/craft-libs](https://github.com/storytold/craft-libs) at commit
`b436ae992591173ce53fdb1314421ba2d8897e49` — the commit wordcraft pins —
unchanged except for the edits marked `LOCAL CHANGE (xxun S01)`,
`(xxun S03)`, `(xxun S04)` and `(xxun S08)`.
`craft-doc-binary` is licensed under MIT or Apache-2.0 (`LICENSE-MIT`,
`LICENSE-APACHE`).

## Why the copy exists

wordcraft reads Word 97-2003 files through this crate, and xxun's accurate
mode (`docx --accurate-mode`) reads them through wordcraft. Three defects of
its table reader took real tables apart; they are fixed here until upstream
has them. Cargo swaps the copy in with
`[patch."https://github.com/storytold/craft-libs"]` in the top-level
`Cargo.toml`. Its sibling crates (`craft-cfb`, `craft-codepage`,
`craft-wordmodel`) stay upstream's, at the same commit.

## The changes

1. **`sprmPHugePapx` is followed** (`src/lib.rs`, `huge_papx`). A PAPX
   larger than a formatting page holds — the row-end mark of any table of
   about eight columns or more — is stored in the Data stream, and the PAPX
   keeps only its offset. The reader did not follow it, so it never saw that
   such a mark ends a row: the whole table became one row of every cell.
2. **Cell descriptors are read** (`src/table.rs`, `def_table_cells`). The
   TC80s of `sprmTDefTable` carry the merges Word writes (`fFirstMerged`,
   `fMerged`, `fVertMerge`, `fVertRestart`), the vertical alignment and each
   cell's own borders. They were skipped.
3. **One grid per table** (`src/table.rs`, `regrid`). Every row brings its
   own cell edges, and a merged cell is usually written as one wide cell.
   The grid was the first row's edges with one column per cell; it is now
   the union of every row's edges, and a cell spans the columns between its
   own two.
4. **`sprmCIss` is read** (`src/fmt.rs`): superscript and subscript as Word
   and LibreOffice write them. Only `sprmCHpsPos` was.

5. **`sprmPFContextualSpacing` is read** (`src/fmt.rs`, marked
   `LOCAL CHANGE (xxun S03)`): no space between neighbours of the same
   style. List styles set it; without it every item of a list stood apart
   and a page laid out from the document ran long.
6. **A table of contents keeps its entries apart** (`src/lib.rs`, marked
   `LOCAL CHANGE (xxun S03)`). A contents field is one field whose result
   holds a paragraph per entry, each with a nested `PAGEREF` (and often
   `HYPERLINK`) field. The reader gave the result as one string with the
   nested instructions in it and the paragraph marks gone —
   `One\t PAGEREF _Toc1 \h 32. Two…`, where page 3 and the "2." of the next
   entry read "32.". Now the instruction of a field nested in a result is
   left out (for every field), and a paragraph mark inside the result of a
   `TOC`, `INDEX`, `TOA` or `BIBLIOGRAPHY` field is a line break in it:
   `One\t3\nTwo\t4\n`.

7. **Tables nest** (`src/table.rs`, `assemble_at`, marked
   `LOCAL CHANGE (xxun S08)`). A table in a cell has its cells ended by
   paragraph marks flagged `sprmPFInnerTableCell` and its rows by one
   flagged `sprmPFInnerTtp`, at `sprmPItap` 2 and up. The reader modelled
   one depth and, on meeting a second, gave up on the outer table too:
   both came back as paragraphs. Tables are now assembled depth by depth,
   to sixteen deep.
8. **A style's list is its paragraphs' list** (`src/fmt.rs`, `style_list`;
   `src/lib.rs`). `sprmPIlfo` and `sprmPIlvl` in a style's own properties
   were not read, so a heading numbered through its style — the usual way
   — had no number and the ones under it counted from the wrong place. A
   paragraph of such a style whose own properties say list 0 is left out.

9. **Comments are read** (`src/notes.rs`, `parse_comments`; `src/lib.rs`;
   marked `LOCAL CHANGE (xxun S04)`). A comment's mark in the text (U+0005)
   was dropped with every other control character, and the comment
   subdocument was never walked. `PlcfandRef` gives each comment's place,
   its author's initials and index; `GrpXstAtnOwners` the authors;
   `PlcfandTxt` the range of each text. Each comment becomes a
   `PartKind::Comment` part, an entry of `Document::comments`, and a
   `CommentStart`/`CommentEnd` pair at its mark. Not read: the stretch of
   text a comment covers (`PlcfAtnBkf`/`PlcfAtnBkl`), the date and the
   reply threads (`AtrdExtra`).

Tests: `a_row_end_in_the_data_stream_ends_the_row`,
`a_huge_papx_that_points_nowhere_is_not_followed`,
`cell_descriptors_merge_cells`, `iss_raises_and_lowers_a_run`,
`contextual_spacing_is_read`,
`a_table_of_contents_keeps_its_entries_apart`,
`a_nested_field_shows_its_result_not_its_instruction`,
`a_table_in_a_cell_is_a_table_in_a_cell`,
`tables_nest_to_the_depth_the_file_has`,
`a_style_puts_its_paragraphs_in_a_list`,
`comment_authors_are_read_up_to_the_bytes_there_are`; and
`table_merges_borders_shading` now expects spans counted on the union grid.

    cargo test --release -p xxun-docbin     # 235 unit tests, 1 doc test

The same changes as patches against upstream:
`Sprints/S01-word-tables/upstream/craft-doc-binary-tables.patch` (1–4) and
`Sprints/S03-word-pdf/upstream/craft-doc-binary-layout.patch` (5 and 6, on
top of it) and
`Sprints/S08-word-reader/upstream/craft-doc-binary-nesting-and-style-lists.patch`
(7 and 8, on top of both) and
`Sprints/S04-comments/upstream/craft-doc-binary-comments.patch` (9, on top
of those).

## Removing the copy

When upstream has these fixes: move wordcraft's pin in `Cargo.toml` to a
commit that includes them, delete this directory and the
`[patch."https://github.com/storytold/craft-libs"]` section, and run the
harness gate (`python3 harness/report.py … --gate harness/baseline.json`):
`word/ooxml.accurate/table.*` must hold.

## S30 — a table's cell margins and indent

`table.rs`, marked `LOCAL CHANGE (xxun S30)`: the reader reads
`sprmTCellPaddingDefault` (0xD634) into `TableProps::cell_margins` and
`sprmTWidthIndent` (0xF661) into `TableProps::indent`. Word writes both
in every row of a table; this crate's writer writes them; the reader
read neither, so every table of a `.doc` got the format's default cell
margins of 5.4 pt a side where the document says 0.5, and a cell that
was nearly full wrapped (`problems/set03/outputs/real/case01.doc`: 677
pt of extra height over 34 pages, 268 after).

## S32 — Word 6.0/95 text in East Asian code pages

`piece.rs`, `word6.rs`, marked `LOCAL CHANGE (xxun S32)`; `encoding_rs`
added to `Cargo.toml`. A file whose text is in a font of charset 128,
134, 136 or 129 was refused ("East Asian text is not read yet").
`PieceTable::char_at` now reads a non-ASCII byte of such a run with the
byte after it (`multibyte_char`): one character covering two CPs, as a
surrogate pair does; a byte that is a character alone (half-width
katakana) covers one; a pair that is no character is U+FFFD for the lead
byte. Big5's `F9 FE` is U+2593, as Windows' cp950 has it.

Tests: `tests/word6.rs`, `east_asian_text_is_read_by_lead_and_trail_byte`
(it replaces `east_asian_text_is_refused_not_lost`). **They run**: since
S32 this crate is a member of xxun's workspace —
`cargo test --release -p craft-doc-binary`.

## S33 — the code page of text a Word 6.0/95 file does not label

`word6.rs`, `lib.rs`, marked `LOCAL CHANGE (xxun S33)`; `chardetng`
added to `Cargo.toml`. A run with no charset from its font and no
language was Windows-1252. It is now resolved once per document: a hint
(`set_code_page_hint`, a thread-local, because wordcraft between xxun
and this crate has no argument for it), else a guess from the unlabelled
non-ASCII bytes when there are 12 or more (`chardetng`), else 1252. What
was decided is left for the caller (`take_code_page_decision`: code
page, hint or guess, byte count); a guessed 1252 leaves nothing.

Tests: `unlabelled_text_takes_the_hint_or_a_guess` (GBK, Shift-JIS,
Big5, UHC, Windows-1251; too little to guess; labelled text untouched;
a number that is no code page), `western_text_is_not_guessed_into_another_code_page`
(ten Western texts), and `writes_the_fixtures` (ignored: it writes
xxun's `tests/fixtures/word6/`).
