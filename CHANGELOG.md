# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/). What a version means for
someone who uses xxun is in [RELEASE_NOTES.md](RELEASE_NOTES.md); every
change is here.

## [Unreleased]

## [0.7.0] — 2026-12-22

The first version released to crates.io since 0.4.0: 0.5.0 and 0.6.0 were
cut in the repository and not uploaded.

### Fixed
- **A long text in the last column of a sheet was cut at the column's
  edge.** Excel lets a text that is not wrapped run over the empty cells
  to its right, and prints it up to the paper's edge. The print engine
  ends a page at the last column that holds a cell and clips there, so a
  sheet of one column of sentences showed eleven characters of each. The
  page now takes the empty columns up to the paper's edge, and the note
  counts the cells whose text is past it. A merged title over empty
  columns is printed whole. Not widened: a sheet that prints its
  gridlines or its column letters, is centred on the page, or has a
  print area (S48).
- **A formula without a stored result printed nothing** — on the page,
  and empty in the IR's Markdown. Excel stores each result beside its
  formula; a workbook written by a program has none, and the applications
  calculate them on opening. The results are now calculated with the
  workbook engine's calculator before the sheet is laid out or the IR is
  made: a stored result stays as stored, an error is a result (`#DIV/0!`),
  and the note counts what was calculated. Not calculated, and counted:
  a result wider than one cell, a circle, and what is past the
  calculator's budget. The plain `md` target reads with another reader
  and still shows an empty cell (S48).
- **A file whose extension lies was refused, failed or rebuilt from its
  text.** A `.docx` saved as `.doc` — common in the wild — came back as
  text without its formatting (`salvaged`); a `.pptx` as `.ppt` lost its
  layout; a `.docx` as `.pdf` was refused; `md` read a `.doc` or a `.ppt`
  by the name alone. A file is now read by what its bytes are (the stream
  names of a compound file, the content types of a package). One that
  already is what the target makes is written as it is, byte for byte;
  one of another family under a target's name is skipped with what it is
  (S48).
- **Two inputs with one name, both converted in a child process, lost
  one output without a word.** `case05.ppt` beside `case05.pptx`, both
  over 16 MB: the run said "2 done" and wrote one file. The child names
  its output by the stem, so the second child wrote over the first
  one's finished output, and the rename to the second's own name then
  carried it off. Such inputs now take turns, and an output already
  standing under the name steps aside while the child runs. Found by
  the release comparison (S47): which output survived depended on
  which child ended first.

- **Found by a review of the experimental formats, before any release.**
  In an OpenDocument presentation: a part nested deeper than 256
  elements is refused (the XML parser's stack ended the run on one), a
  table row is read up to 1,000 cells (a row naming millions took the
  memory of the run), a turned shape lies where it lay and turns the way
  it did, a shape's own style gives its text its size, colour and weight,
  and a picture held as SVG with a PNG beside it shows the PNG.
  `md --ir-mode` reads a presentation through the deck model, slide by
  slide. The order of the formulas without a stored result is found
  within the workbook's 20 seconds and without the cube of a circle's
  size. A file the Word, workbook or
  slide engine refuses is salvaged under a WPS Office name as under its
  own. `pdf` and `md` skip a file of another program under `.wps`, `.et`
  or `.dps`. A page widened for a long text no longer paints the fill
  and borders of rows and columns formatted as a whole across the added
  room. A formula of an `.ods` with an empty text as its result is a
  blank cell, where it showed the reader's mark. A macro-enabled package
  or a template under a legacy name is skipped with what it is, where it
  was copied under an extension the applications refuse it under.

### Added (experimental)
- **WPS Office files convert.** WPS Writer, Spreadsheets and Presentation
  save in the Office 97-2003 formats under names of their own — `.wps`,
  `.et`, `.dps` — and each target now takes them for what they are, as it
  takes a `.doc`, an `.xls` or a `.ppt`: `docx`, `xlsx`, `pptx`, `pdf` and
  `md`, in every mode. They were skipped as files of a kind the target
  does not read (`… is not a doc file`). A directory walk collects them.
  What WPS keeps in streams of its own is not read (S49).
- **An OpenDocument spreadsheet is a workbook.** `xxun xlsx a.ods` and
  `xxun pdf a.ods` read its sheets, cells with their values and types,
  merged cells and number formats, where `xlsx` skipped the file and `pdf`
  typeset it as a table. A formula is written as the result the file
  stores; fonts, fills, borders, pictures and charts are left out, and the
  note says so (S49).
- **An OpenDocument text is a document.** `xxun docx a.odt` writes the
  `.docx` wordcraft writes of a `.doc`, where it skipped the file; `xxun
  pdf a.odt` is laid out on the document's own page by wordcraft, where it
  was typeset on A4 from a flat model. The reader is storytold's
  `craft-odf` at the revision the RTF reader's model comes from, now a
  dependency with its `text` feature. `md` reads it as before (S50).
- **An OpenDocument presentation is a deck.** `xxun pptx a.odp` writes a
  slide per page with its text boxes, pictures (the bytes as the package
  holds them), shapes, groups, tables and speaker notes, where it skipped
  the file; `xxun pdf a.odp` draws one page per slide that is not hidden,
  at the page's own size, where it typeset the file as one A4 page — and
  failed on some. The reader is xxun's own (`crates/xxun-odp`), and it
  reads at the content level: what a master page draws behind a slide,
  animations, transitions, charts and gradients are not carried, and the
  note says so. `md` reads it as before; with `--fast-mode` the PDF is
  typeset, as it was (S51).
- **xxun can be released to crates.io.** `tools/crates_release.py`
  writes the release as a second workspace in which every git
  dependency is a crate named `xxun-…` (upstream's source untouched),
  verifies that it is the same program, packs and checks every crate,
  and rehearses the upload. `tools/RELEASING.md` is
  the runbook. The repository keeps its git pins.
- The lock no longer pins yanked versions (`serde` 1.0.230,
  `pin-project-lite` 0.2.19).

### Changed
- The IR's value of a formula cell the file stores no result for is the
  calculated one; it was empty, and the Markdown showed the formula in
  brackets. The formula is still there, beside the result (S48).
- A legacy deck named as a workbook (`deck.xlsx`) is read as the deck it
  is under `md --ir-mode`; it was refused as a workbook that could not be
  read (S48).
- `md` skips a PDF and says it is one. It failed with a message about a
  function of the parser's (S48).
- `cfb` is a dependency of xxun's own, as `ttf-parser` is: it was already
  in the tree through anydoc. anydoc reads a whole compound file into
  memory to tell what it is; xxun opens it from the file's first megabyte
  (S48).
- **There is no `vendor/` directory.** The six upstream crates xxun
  carries with changes of its own are crates of xxun's workspace, under
  `crates/`: `xxun-docbin`, `xxun-rtf`, `xxun-ppt`, `xxun-deck-pdf`,
  `xxun-typst-pdf`, and `xxun-sheet-pdf`. Five are depended on by their
  own names, with no `[patch]`; the sixth is still given to upstream's
  print engine as `gridcraft-pdf`, which is the only way to reach it.
  Each has `UPSTREAM.md` (where it came from, at which commit, under
  which licence, how to move to a newer upstream) and `OURS.diff` (every
  line xxun changed: 3,277 added, 79 removed, in about 45,000 of
  upstream's). No output changes: 6,739 outputs of the fixtures, the
  owner's files and the Apache POI folders were compared with the
  previous build's on every route.
- `wordcraft-formats` is no longer a dependency: xxun calls its RTF
  reader itself.

### Added
- `tools/fork_diff.py`: writes and checks each fork's `OURS.diff` and
  `UPSTREAM.md`.
- `harness/same_outputs.py`: do two builds give the same outputs, file
  by file and note by note? The acceptance of a refactor.

## [0.6.0] — 2026-12-07

### Added
- **RTF.** A `.rtf` file converts wherever a `.doc` does — `docx`,
  `pdf`, `md` — read by the engine that reads Word files. On twenty
  documents saved as RTF, against the same documents as `.docx`: text,
  headings, lists, tables, merged cells, pictures, footnotes, endnotes,
  comments, links, headers, footers and page set-up all match; a table
  nested in a cell is not kept as a table. Text in the code pages a file
  names (`\ansicpg`, a font's `\fcharset`) is read in them. A folder
  walk now takes `.rtf` files. `docx --fast-mode` refuses an RTF file
  and says to drop the flag.
- **`xxun pdf file.svg`**: an `.svg` or `.svgz` drawing given by name
  becomes one PDF page of the drawing's size — shapes as vectors, text
  as selectable text. On the resvg test suite (1,817 files) 1,804
  convert and score 98.05 for likeness to the reference pictures, where
  the reference renderer itself scores 98.44. Each drawing is read in a
  process of its own with a time limit, so a drawing that refers to
  itself (it overflows the reader's stack) or never ends fails alone
  with a reason. Fonts: a named font the machine lacks takes the
  stand-in it takes in a Word file, a character without a font takes a
  face of its script and never a bitmap one while an outline face has
  it; the note names what stood in. A picture named by a path outside
  the drawing's folder is not read unless `--outside-pictures` is
  given; the note counts the ones left out. `docs/drawings.md` is the
  page for the route. A folder walk does not pick drawings up; the
  other targets skip one and name `pdf`.
- **`--codepage <name or number>`**: the code page of 8-bit text an old
  file does not label (`gbk`, `big5`, `shift_jis`, `euc-kr`, `1251`, …).
  It applies to Word 6.0/95 documents on `docx`, `pdf` and `md
  --ir-mode`, and never changes text the file does label. Without it
  xxun guesses when there are a dozen such bytes or more, and reads the
  text as Western otherwise, as before. The file's note says which:
  `code page 936 (Simplified Chinese (GBK)) as asked, for 412 bytes the
  file does not label`, or `… guessed …; --codepage to say otherwise`.
- **`docs/encodings.md`**: for the person at the terminal — what the
  option is for, what each language's text looks like when it is read
  wrongly, the names accepted, and what the option does not reach.
  Linked from `--help` and the README.
- **A workbook set in a CJK font prints its numbers.** `pdf
  --accurate-mode` knows the CJK fonts Office workbooks are set in by
  either of their names (`ＭＳ Ｐゴシック` / MS PGothic, `宋体` / SimSun,
  `新細明體` / PMingLiU, `돋움` / Dotum, …) and draws such a workbook —
  digits, Latin and CJK — in a face of the machine of the same script and
  kind. A column's width is counted in digits of the workbook's own
  default font for the printed page (the readers assumed Calibri's):
  workbooks in a 12-point Song or Ming font, or in Times New Roman 12 or
  Arial 12, had every column too narrow and printed `####`.
- **A printed workbook's numbers fit their columns.** `pdf --accurate-mode`
  measures and draws a workbook's Latin text in a face with the metrics of
  its own font — the font when the machine has it, else Carlito for
  Calibri, Liberation Sans, Serif and Mono for Arial, Times New Roman and
  Courier New, Caladea for Cambria — and embeds the glyphs. Before, text
  was measured in Helvetica, a tenth wider than Calibri: amounts were
  rounded or printed as `####`. The note names a font the machine has no
  such face for. `XXUN_PDF_TEXT_FONTS=none` keeps the standard PDF fonts.
- **A printed workbook carries its CJK text.** `pdf --accurate-mode` of a
  workbook draws Chinese, Japanese, Korean, Cyrillic and Greek text with
  glyphs embedded in the PDF, taken from a font of the converting machine
  (a built-in one for Cyrillic and Greek when it has none): the text shows
  in every reader and can be extracted. Before, such text was set in a
  font the file only named and was empty where the reader lacked it. A
  character no font has is counted in the file's note.
  `XXUN_PDF_FALLBACK_FONTS` names the font files to use, or `none`.
- **A `.ppt` keeps its links.** In the `.pptx` (every mode) and as
  Markdown links in `md --ir-mode`: web and mail addresses, links to
  another slide, the jumps of a slide show, on the words or the shape that
  carry them, for Latin and CJK text. The note counts them (`3 link(s)`).
- **`md --ir-mode` carries the numbers of a `.ppt`'s charts.** Under the
  picture of a chart or an embedded sheet comes its data as a table: the
  datasheet of a Microsoft Graph chart, or the first sheet of an embedded
  Excel workbook. The `.pptx` and the PDF keep the picture, and the
  `.pptx`'s note says where the numbers are.
- `harness/poi.py`: any directory of real legacy files against
  LibreOffice, by category. The scorecard has a "By script" section:
  Latin and CJK cases side by side.
- **`pdf --accurate-mode` prints a workbook on its own pages.** `.xls`
  (and `.xlsx`, `.xlsb`, `.ods` given by name) go through gridcraft's
  print path: each visible sheet on its own paper and orientation, cells
  with their widths, fills, borders and number formats, pages broken where
  the page setup breaks them, headers and footers. Twelve workbooks, one of
  20,000 rows: 1 s and 110 MB, where the typeset PDF takes 13 s and 3.9 GB.
  The page setup of an `.xls` is read by xxun from the file (the engine's
  `.xls` reader imports only the print area). **Not the default, and why**:
  the engine's PDF writer embeds no font, so text outside Latin-1 is set in
  a standard CJK font the viewer must supply and is empty where it has
  none; the note counts those cells. Without the flag a workbook under
  `pdf` is typeset as before — a route the README now documents.
- **`pdf --accurate-mode` lays a Word document out on its own pages.**
  `.doc` and `.docx` go through wordcraft's layout and PDF export: each
  section's page size, orientation, margins and columns, headers and
  footers with their page numbers, fonts, sizes and colours as set, tables
  on their grid, the contents with their leaders, and text that can be
  selected, with links and an outline from the headings. The final text is
  shown: hidden text and tracked deletions are left out. Against
  LibreOffice's PDF of the same files, on the harness's corpus: every page
  the right size and every file the right number of pages; the ink in the
  same places to 91 %, where the typeset PDF reaches 45 %. Over the Apache
  POI Word files it converts 149 of 159 `.doc` (the default path: 130) in
  the same time and less memory. Without the flag nothing changes. A file
  the engine cannot read fails with its reason.
- **`harness/`**: a fidelity harness. It writes a synthetic corpus of 41
  files with known content, has LibreOffice save each as Word, Excel or
  PowerPoint 97-2003, converts them on every route and scores what
  survives at four levels (content, structure, formatting, layout) with
  python-docx, openpyxl and python-pptx, beside LibreOffice's own
  conversion. `report.py --gate` fails a change that keeps less than
  `harness/baseline.json`.
- **`Sprints/`**: how the project is driven — the loop (PRD and UAT,
  design, implement, test and fix, plan next), the levels, the fidelity
  matrix of every route, the roadmap, and the records of S00 (baseline and
  review), S01 (Word tables), S02 (PowerPoint tables), S03 (Word PDF),
  S08 (tables in cells, numbers from styles), S10 (the default for Word),
  S04 (comments) and S06 (workbook PDF).

### Changed
- **`md --ir-mode` reads a `.doc` with wordcraft**, the reader `docx` and
  `pdf` of the file use, instead of the lenient reader behind `md`: every
  picture of the document is in the Markdown (the 130 formula pictures
  of a 34-page paper were not), comments and footnotes are comments and
  footnotes, headings and lists keep their numbers. The note says `ir:
  wordcraft engine`. A file that reader refuses falls back as before. A
  folder holding a hostile `.doc` no longer aborts the run on this route.
- **The metrics of every font Office ships.** The layout of a Word page
  in a font the machine lacks (below) now takes that font's advance
  widths and line from a table of 416 faces of 233 families — Cambria in
  all four styles, Verdana, Tahoma, Georgia, Consolas, Aptos, 微软雅黑,
  ＭＳ Ｐゴシック, 맑은 고딕 … — and, for the East Asian fonts, the line
  Word was measured to give them. Chinese text under a Japanese font is
  set on the line of 微软雅黑, the font Word draws it in. Adds 0.5 MB to
  the binary.
- **A Word page is laid out in the metrics of the fonts the document
  names, where xxun knows them.** A machine without Cambria draws it in
  Caladea, and the Caladea most Linux systems ship is not its metric
  twin: a word is 3 to 17 % narrower and lines broke elsewhere than in
  Word. xxun now gives the layout the stand-in's glyphs with the
  original's advance widths and line height — Cambria's from the widths
  Word writes into its own PDFs, and the fixed-pitch CJK fonts (宋体,
  黑体, 仿宋, 楷体, ＭＳ 明朝, ＭＳ ゴシック, 細明體 and others) at half
  and whole. On Word's own pages of the test files, the lines that start
  with the same word went from 71 % to 98 %. The note names it:
  `Cambria (drawn in Caladea at Cambria's widths)`. A stand-in that
  already measures like the font is left alone.
- A Word 97-2003 paragraph that does not ask for it no longer gets
  automatic space between an ideograph and a Latin letter or digit in
  the PDF, as Word sets it.
- **A deck's PDF is the rendered slide by default.** `xxun pdf` without
  a mode flag renders `.ppt`, `.pptx`, `.pps` and `.pot` slide by slide,
  as PowerPoint shows them: one page per slide at the slide's size, a
  picture under selectable text. A deck the slide engine refuses
  (PowerPoint 95, a damaged file) is typeset in a child process and its
  note says `salvaged`; a strict run fails it. **`--fast-mode` is the
  previous default**: content-level typeset pages. `--accurate-mode` is
  the new default without the salvage. What it costs: a rendered deck is
  about fifteen times the bytes (0.4 MB a page at the default 150 dpi;
  `--pdf-dpi` lowers it) and takes three to nine times as long. With
  this, Word, workbooks and decks all give the application's page with
  no flag.
- **Rows with no height are fitted to their text on the printed page.**
  A workbook written by a program (pandas, openpyxl, POI) states no row
  heights; `xxun pdf` printed such rows at 15 pt, so a wrapped cell of
  five lines showed one. Each is now as tall as its tallest font and its
  wrapped cells need, up to Excel's 409.5 pt, measured in the faces the
  page is drawn in, Latin and CJK; the note counts them (`6 row(s) fitted
  to their text`). A row with a height in the file keeps it. A wrapped
  text taller than its cell shows its first lines, as Excel prints it,
  where it showed its last.
- **A workbook's PDF is the printed sheet by default.** `xxun pdf`
  without a mode flag prints `.xls`, `.xlsx`, `.xlsm`, `.xlsb` and `.ods`
  as the application would: each sheet on its own paper, cells with their
  widths, fills, borders and number formats, pages broken where the page
  setup breaks them, text embedded in Latin and CJK. A value too wide for
  its column prints as `####` and text is clipped at its cell, as in
  Excel. A workbook the print engine refuses (Excel 5/95, a damaged file)
  is typeset as a table in a child process and its note says `salvaged`;
  a strict run fails it. **`--fast-mode` is the previous default**: each
  sheet one typeset table, every value in full. `--accurate-mode` is the
  new default without the salvage. A folder of 418 real workbooks that
  the old default could not finish (stopped at 13.6 GB) converts in 14 s
  within 2.7 GB, and in 5 s and 400 MB without the six salvaged files.
- **Word files are read by the accurate engine by default.** `xxun docx`
  and `xxun pdf` without a mode flag read `.doc` and `.docx` with
  wordcraft: the `.docx` keeps its formatting, its page, its merged and
  nested tables and the numbers of its headings; the PDF is laid out on
  the document's own pages and leaves out hidden text and tracked
  deletions, as Word prints. A file wordcraft refuses is salvaged by the
  engine that was the default, and its note says `salvaged`; a strict run
  (`--profile safe`) fails it. **`--fast-mode` is the previous default**,
  unchanged: the content-only `.docx` and the PDF typeset afresh on A4.
  `--accurate-mode` is the new default without the salvage. Decks made
  this move in 0.5.0; workbooks do in this release too, under `xlsx` and under `pdf`.
  - What it costs: the laid-out PDF takes about 2.8 times as long as the
    typeset one on one-page documents (600 files: 1.3 s against 0.5 s on
    4 cores) and less on long ones (an 82 MB, 500-page document: 2.7 s
    against 4.3 s). For a corpus of very many small documents where the
    page does not matter, pass `--fast-mode`.
  - A laid-out PDF's note names the fonts the machine does not have and
    what was drawn in their place: line breaks move with them.
  - The salvage to PDF runs in a child process, so that a file that kills
    the typeset path's reader fails alone.

- **Workbooks are read by gridcraft by default, with their objects.**
  `xxun xlsx` without a mode flag writes one `.xlsx` that holds the cell
  formatting `--accurate-mode` kept and what neither engine wrote before:
  comments, conditional formats and the autofilter — with the pictures,
  hyperlinks and frozen panes the previous default kept, and the page
  setup. xxun reads these from the file and puts them on gridcraft's
  workbook before it is written. Over the Apache POI workbooks: 97 % of
  filled cells against 42 %, every comment against 9 %, and the corpus in
  4.3 s against 36 s. A workbook gridcraft refuses (Excel 5/95, a damaged
  compound file) is converted by the engines that were the default, and
  its note says `salvaged`. **`--fast-mode` is the previous default**,
  unchanged; `--accurate-mode` is the new default without the salvage.
  Charts are still not carried; the note says so.
  - A validation rule over a whole column is written as `K1:K65536`, the
    range the `.xls` states, not `K:K`, which openpyxl does not load.
  - `pdf --accurate-mode` prints the pictures of an `.xls` on its pages.
- `vendor/craft-doc-binary` is storytold/craft-libs' Word 97-2003 reader
  at the commit wordcraft pins, with the fixes above; Cargo patches it in.
  See its `LOCAL-CHANGES.md`.
- `vendor/deckcraft-ppt` is deckcraft's PowerPoint 97-2003 reader at the
  pinned commit, with the table reading above; Cargo patches it in. See its
  `LOCAL-CHANGES.md`.

### Fixed
- Word → PDF: **a table rule that names a line style and no width is
  drawn.** A table style that says `<w:bottom w:val="single"/>` under
  its header row had no rule on the page; Word draws it a quarter point
  wide, and so does xxun now.
- RTF: **an empty paragraph is as tall as its mark.** A file that
  spaces its pages with empty paragraphs of 1 pt or 24 pt had them all
  at the default size, and every page began some points low. With the
  spacing above, a report made from a PDF goes from 18 pages to 12, page
  for page as Word's (Word has 13: it runs one section over).
- RTF: **equations are kept.** A formula in RTF's math markup was
  dropped on every route, and a displayed formula took its whole
  paragraph with it. They are equations of the `.docx` (`m:oMath`), are
  drawn on the PDF page and are in the Markdown. Markup that cannot be
  rebuilt keeps its characters as text and the note counts it.
- RTF: **lists are numbered as the file says.** Headings of a file
  LibreOffice wrote no longer carry a bullet each; a numbered list
  starts at 1 with its own sub-level formats (`a)`, `i.`), goes on after
  a plain paragraph, and the list after it is a list of its own.
- RTF: character spacing and width (`\expndtw`, `\charscalex`) are
  read: a report made from a PDF tightens its lines to fit, and without
  them lines wrapped that should not.
- Decks → PDF: **the list marks are in the text under a slide.** The
  picture showed `• First` and the selectable text said `First`; a copy
  or a text extraction lost every bullet and number. They are in the
  text where they are drawn, as PowerPoint's own PDF has them (two real
  decks: 100 and 24 bullets, 2 and 11 dashes, the same counts as
  PowerPoint's pages).
- `.ppt`: a deck whose slides hold their text outside any drawing (a
  file not written by PowerPoint) was read as empty slides, with
  nothing said. The text is on its slide — a title as the title, the
  rest as the body — the notes are notes, and the file's note counts
  what was placed: `2 text block(s) outside the drawing placed as
  placeholders`.
- A Word 6.0/95 document whose text is in an East Asian code page —
  Japanese (Shift-JIS), Simplified Chinese (GBK), Traditional Chinese
  (Big5) or Korean (UHC) — was refused on every route. It converts, with
  its text.
- Decks (PDF and the slide pictures of `md --ir-mode`): text in the
  Symbol font inside a picture — the operators, Greek letters and tall
  brackets of an Equation object's preview — was drawn as dots on a
  machine without the Symbol font. It is drawn as the characters it
  stands for, from a font of the machine that has them (FreeSerif,
  DejaVu Serif, …).
- `.doc` → `.docx` and PDF: a table keeps the margins the document gives
  its cells, and its indent. They were not read, so every table took
  5.4 pt left and right where a Word document often says 0.5 pt: text
  that fits a cell wrapped, and rows grew by a line.
- `.ppt` → `.pptx`: the title of a slide is found as its title. A deck
  saved by PowerPoint keeps a slide's own placeholders at position −1,
  which was written as index 4294967295; python-pptx and other readers
  then found no title on any slide. Titles are at index 0, the other
  placeholders number from 1.
- `.ppt` → `.pptx`, PDF, Markdown: a shape turned and flipped once is
  turned the way PowerPoint turns it (it was mirrored: 90° for 270°).
- A slide-number box holds the slide's number, not `‹#›`.
- In a PDF of a Word document, a Latin font the machine lacks whose runs
  also hold Chinese, Japanese or Korean (Times New Roman in a Chinese
  report) had all its text drawn in the CJK stand-in face. Its letters are
  drawn in the font's own stand-in again.
- **CJK text of a Word PDF was set in a bitmap-style last-resort font**
  (GNU Unifont) on machines that have a proper CJK font. The machine's
  faces for CJK, Cyrillic, Greek and symbols are now tried first, and a
  CJK font the document names but the machine lacks (`宋体`, `黑体`,
  `ＭＳ 明朝`, `ＭＳ ゴシック`, `돋움`, …) is drawn in a face of the same script
  and kind, chosen by the script the document is written in. Lines of
  CJK text are as tall as the CJK face, so some documents run longer than
  before.
- **A deck's links are drawn in the deck's link colour**, in the PDF and
  the `.pptx`, as PowerPoint draws them, not in the colour the file
  stores on the linked text.
- **The comments of a Word file are in the `.docx`.** Converting a `.doc`
  dropped every comment, on every route, and said nothing. Each comment
  now keeps its text, its author and initials and its place in the text
  (`word/comments.xml` and the marks in the body), and the file's note
  counts them. Not carried: the stretch of text a comment covers, its
  date, reply threads. `--fast-mode` still loses comments. Footnotes and
  endnotes were already whole; a case in the harness now shows it.
- **`--accurate-mode`, Word: a table in a cell is a table in a cell.** The
  reader modelled tables one deep and, on meeting a table inside a cell,
  wrote the outer table too as paragraphs. Tables nest now, to any depth
  the file has, in the DOCX and on the PDF page.
- **`--accurate-mode`, Word: numbers that come from a style.** A heading
  numbered through its style — "2.3.1 Scope", the usual way — had no
  number, and the headings under it counted from the wrong place. The list
  a style names is read.
- `docx --accurate-mode` and the new PDF: the items of a list no longer
  stand apart (the reader did not read "no space between paragraphs of the
  same style"), and a table of contents without hyperlinks — the older
  kind, a page reference per entry — is rebuilt entry by entry in the
  contents' own paragraphs, where it came out as field codes.
- **`docx --accurate-mode`: wide and merged tables keep their shape.** A
  table of about eight columns or more keeps its row properties in the
  Data stream behind `sprmPHugePapx`; the reader did not follow it and
  wrote the whole table as one row. Merges written in the cells' own
  descriptors were skipped, and a merged cell written as one wide cell
  landed in the wrong columns. Rows, spans, vertical merges and each
  cell's own borders are now carried. Over 138 Word documents of the
  Apache POI corpus, against LibreOffice's conversion of the same files:
  merged cells 4 % → 74 %, cells 86 % → 90 %. Still not carried: a table
  nested in a cell, and the tables of Word 6/95 files.
- **A table of a `.ppt` is a table.** PowerPoint 97-2003 stores a table
  as a group of rectangles and lines that the file marks as a table; it
  arrived as that group. It is now a table in the `.pptx` (both modes) —
  rows, columns, merged cells, each cell's text, fill, insets and borders —
  and a pipe table in the Markdown of `md --ir-mode`. Over 115 decks of
  the Apache POI corpus, against LibreOffice's conversion: 42 of 43
  tables, 97.6 % of their cells, 95.5 % of their merged cells; no deck
  newly refused, and the slide text as before. A marked group whose
  rectangles overlap stays a group.
- `docx --accurate-mode`: superscript and subscript are kept.
- A file large enough to be converted in a subprocess (over 16 MB, `pdf`
  and `md`) is converted with the run's `--pdf-dpi` and its strictness; the
  child took the defaults.

## [0.5.0] — 2026-11-25

A deck goes to PDF and to Markdown as well as to `.pptx`. Every
conversion has a second engine, `--accurate-mode`, that keeps the page.
And Markdown can come from one common IR, written beside each file as
JSON.

### Added
- **`--ir-mode`** (`md`): Markdown derived from a common IR, with the IR
  written beside each file as JSON (`<stem>.json`:
  `{"source": …, "ir": …}`). `.docx` is read with wordcraft, workbooks
  with gridcraft, every other format with anydoc. Whatever is not carried
  is named in a comment on the first line and in `ir.losses`. A mode of
  its own: it excludes `--fast-mode` and `--accurate-mode`.
  - Word: beyond the default Markdown it keeps section numbers on
    headings, the label each list item has in the source (`a)`, `（一）`,
    `1.1.`), the anchor a table of contents links to, stacked table
    headers folded into one, cells merged over rows, comments, math, page
    headers and footers, and a picture's caption as its alt text.
  - Workbooks (`.xls`, `.xlsx`, `.xlsm`, `.xltx`, `.xltm`, `.xlsb`,
    `.ods`): every sheet, every row, in a pipe table with column letters
    and row numbers. A cell shows what the application shows, then its
    formula (`6 $=SUM(B2:B3)$`; `\[=VLOOKUP(…)\]` in a cell that holds
    nothing else). Comments by address, hidden sheets, rows and columns
    marked, defined names; a link to a cell of the workbook leads to that
    sheet's section. Written row by row through a task pool, so the
    output is the same bytes with any `--nthread`; a sheet of a million
    rows takes about 6 s with 8 threads. A directory walk takes the
    workbook extensions in this mode.
  - Decks (ppt, pps, pot, pptx and the other PowerPoint packages): one
    section per slide — its number and title as the heading, the slide
    rendered as a picture (`--dpi`, 96 by default; 0 for none),
    then its shapes in natural reading order (top to bottom, then left
    to right): text boxes with their bullets as nested lists, pictures
    byte for byte, tables, a chart as a table of its data, speaker notes
    under their own heading. A legacy deck and an OOXML one are read by
    the same reader; a deck it cannot open falls back to anydoc, and one
    neither opens fails with both reasons.
- **`--md-comments inline|end|both|off`** (`md --ir-mode`): where
  comments appear — a quote with the author where they are anchored (the
  default), a section at the end, both, or nowhere.
- **Logging**: `-v`, `-vv`, `-vvv` say more on the terminal (info, debug,
  trace; warnings only by default); `--log-file FILE` with `--log-level`
  writes every event with its time and its module to a file. Each level
  says what the one before did. The workbook conversions worth talking
  about (5 s or more, a batch size stepped down, a failure) are reported
  in a `streamed` section of the end-of-run summary.
- **`--accurate-mode`**: a second engine per conversion, for when the
  layout matters more than the speed; **`--fast-mode`** names the default.
  - `docx`: wordcraft reads Word 97-2003 and writes the DOCX. Sections
    keep their size and orientation, text boxes keep their anchors,
    footnotes, headers and fields stay. A table of contents the reader
    flattens into one run of field codes is rebuilt as one paragraph per
    entry. The reader takes some tables apart (rows and cells read wrong),
    so the file's note counts the tables the two engines read differently.
  - `xlsx`: gridcraft reads Excel 97-2003 and writes the XLSX. Over the
    Apache POI workbooks about 2.8 times as many bordered and 5 times as
    many filled cells as the default engine, and about 17 times faster.
  - `pptx`: deckcraft reads PowerPoint 97-2003. Shapes keep their
    positions, groups stay groups.
  - `pdf`: decks are rendered slide by slide by deckcraft — one page per
    visible slide, a picture under a layer of selectable text, CJK
    included — at `--pdf-dpi` (default 150).
  - In accurate mode a file the engine refuses fails with its reason. The
    default engines are never used as a fallback.
- **`--pdf-dpi`**: the resolution of rendered slide pages, 36 to 600.
- Decks as inputs of the `pdf` target in the default mode (one typst page
  per visible slide, content-level); the `md` target accepts decks;
  directory walks pick up `.pptx`.
- Pictures on the way to a document PDF are judged by their bytes, not by
  the type the file claims, so a mislabelled legacy picture no longer
  fails the document.
- A conversion that fails removes the partial output it may have written:
  a resumed run would otherwise skip that file as done.

### Changed
- **ppt → pptx reads through deckcraft** by default. It is faster (147 POI
  decks in 0.14 s against 0.22 s) and keeps what office_oxide merged: text
  boxes, tables, shape geometry. A master's text box no longer becomes a
  trailing "Slide Master" slide. office_oxide stays as the salvage for the
  decks deckcraft refuses, outside strict runs, and the note says
  `salvaged`.
- Requires Rust 1.95 (was 1.88).
- Deck, Word and spreadsheet conversions in accurate mode pull in
  deckcraft, wordcraft and gridcraft as git dependencies, each pinned to
  one commit. Cargo cannot publish a crate with git dependencies, so xxun
  builds from a checkout and is not published to crates.io in this form.
- `vendor/typst-pdf` is crates.io's typst-pdf 0.15.1 with four small edits
  so that it builds against the `krilla` fork deckcraft needs. Document
  PDFs are unchanged: over 242 real Word files every one of the 943 pages
  is pixel-identical, and one XMP metadata field reads `default` where it
  read `proof`.

### Fixed
- `md --ir-mode` says what a file that is no workbook is — password-
  protected, a text file, a compound file without a workbook stream, or
  nothing it recognises — where every such file failed as "not a valid
  zip package".
- `md --ir-mode` reads a workbook that is a zip package wrapped in a
  compound file, as some writers leave it under an `.xls` name.

### Known limits of accurate mode
- Word: cell borders and widths of some tables are not carried, and some
  tables come apart (on one real document 72 of 79 had the wrong rows and
  cells). The note says how many tables the engines disagree on.
  Word 6/95 files, password-protected files and corrupt files are refused.
- Spreadsheets: no column widths, freeze panes, comments, charts, pictures
  or hyperlinks. Shared formulas expand up to 262,144 per sheet; past that
  the cells keep their values (named in the file's note). Excel 5.0/95
  workbooks, encrypted files and files with a damaged compound structure
  are refused.
- Decks: header/footer text a master defines but the deck does not display
  is not written, and text boxes arrive as fixed-size shapes. Fuzzer-
  corrupted compound files and two PowerPoint 95-era files of the Apache
  POI corpus are refused.

## [0.4.0] — 2026-11-23

### Renamed
- Project/package/binary renamed to **xxun** (许逊 — Xu Xun, the Daoist
  patriarch 许旌阳, remembered for the legend of 点石成金; "un" for
  unstructured data). Binary and crate are `xxun`; environment variables
  are `XXUN_*` (`XXUN_BIG_BYTES`, `XXUN_IN_SUBPROCESS`,
  `XXUN_DEBUG_PICTURES`).

### Changed
- License simplified to **Apache-2.0 only** (was: Apache-2.0 OR
  Transwarp Commercial). LICENSE, README and Cargo metadata updated.
- Docs: `Dev-Harness.md` (the development/verification loop, traffic
  lights, release checklist) and its Chinese human-readable edition;
  manuals and README updated for the rename.

## [0.3.0] — 2026-11-23

Legacy spreadsheets and decks join the batch.

### Added
- **`xlsx` target** — `.xls` → `.xlsx` via a hybrid engine: `rxls 0.1.4`
  carries the workbook (typed cells, formulas, styles, number formats,
  dates, column widths/row heights, hidden sheets, data validation, defined
  names); a post-write package pass injects `<mergeCells>` and
  `<hyperlinks>` losslessly (rxls's `Sheet::merge` route drops every covered
  cell); an OfficeArt walker recovers **picture anchors** from the BIFF
  stream (MSODRAWINGGROUP store + per-sheet drawings; FSP type 75, `pib`,
  client anchors) and re-embeds pictures on their cells; the writer's
  validator is recovered from (XML-forbidden control characters scrubbed
  from the produced XML); office_oxide remains as fallback — and a fallback
  that reads no cells fails the file instead of writing an empty workbook.
- **`pptx` target** — `.ppt` → `.pptx` via office_oxide's native
  PowerPoint 97 reader (also `.pps`/`.pot`): slides in order, titles, body
  text, tables, pictures and speaker notes.
- Directory discovery now collects `.xls`/`.ppt`/`.pps`/`.pot`; each target
  reports foreign inputs as skipped.
- `.timing.csv` notes now carry per-file engine reports (sheets, cells,
  formulas, merges, images, hyperlinks, recoveries, fallback reasons).
- Independent verification pipelines (readers sharing no code with the
  converter): `benchmarks/xls_verify.py` (xlrd vs openpyxl — values,
  formulas, merges, widths, number formats, dates) and
  `benchmarks/ppt_verify.py` (office_oxide source dump vs python-pptx —
  slides, text, notes, pictures, tables), plus `benchmarks/legacy_linux.sh`
  for the Linux leg.
- Real-binary fixtures from Apache POI test-data (Apache-2.0, attributed in
  `tests/fixtures/LEGACY.md`); 22 new tests (picture-walker units incl. a
  CONTINUE-spliced drawing, OOXML injection units, target integration).
  **57 tests total.**
- Docs: engine shootout table and the legacy design section in the
  developer manual (EN/中文), user manual coverage for both targets.

### Measured (independent readers)
- 131 real legacy workbooks: cell values 100 % (58,437), formulas kept,
  merged ranges 100 % (29,862), column widths 100 % (39,509), number
  formats 100 %, dates 100 % (275); 411 pictures re-anchored (0 corrupt);
  every XML part well-formed.
- Apache POI deck corpus: 131/145 convert (14 rejections are by design:
  password-protected, fuzzer-corrupted, PowerPoint 4.0); 100 % of slide
  text and of speaker notes survive; pictures kept except byte-reuse.
- Known not carried: xls charts, conditional formatting, cell comments;
  metafile/grouped pictures; ppt masters/animations/transitions geometry.

## [0.2.0] — 2026-11-20

First public release. Pure-Rust batch document conversion: **doc→docx,
doc/docx→pdf, doc/docx→markdown(+media)** — no LibreOffice, no Java, no OCR,
no LLM; images kept byte-for-byte.

### Added
- Three conversion pipelines on one CLI (`docx` / `pdf` / `md`) built on
  `anydoc 0.2` (document model), `office_oxide 0.1.17` (native Word 97 →
  OOXML), and an in-process `typst 0.15` engine for real typeset PDFs.
- Batch machinery: `--input-file` manifests, recursive directory discovery,
  collision-safe output naming (`{stem}_{blake3-8}`), automatic media
  sub-folders for markdown, resumable runs (skip-if-exists, `--force`).
- Memory governance: `--mem-limit` (1..=512 GB) enforced as per-document
  hard limits on the docx path and as an admission semaphore plus
  **subprocess isolation for >16 MB files** on the pdf/md paths.
- LaTeX→Typst math translation (fractions, roots, greek, scripts, operators)
  with a verbatim fallback that never fails a document.
- `--profile` presets (`single` / `safe` / `balanced` / `fast`).
- Per-file `.timing.csv` instrumentation (duration + end timestamp) for
  latency analysis.
- Cross-platform verification: macOS arm64 + Linux x86-64, 33/33 tests on
  both; CJK covered via system-font fallback.
- Documentation: user + developer manuals (EN/中文), six benchmark reports
  (metrics, memory, throughput, 32 GB extension, Linux, stress P50–P99)
  and a reproducible benchmark pipeline (`benchmarks/`).
- Debug tooling: `dump_typst` (inspect generated Typst source, optional
  in-example compile) and `model_probe` (inspect the parsed model).

### Performance
- 600 real documents → PDF: 116 s → **33 s** at 12 threads (LPT ordering,
  byte-aware chunking, work stealing, admission deferral); peak tree RSS
  held under the 16 GiB budget.
- Budget acts as a throughput dial: 48-big-file stress corpus 77 s → 16 s
  from 16 GB → 128 GB; end-to-end P99 76.9 s → 15.2 s.
- Small-document throughput up to ~1,400 files/s (Linux, 12 threads).

### Fixed (found via real-world corpora; details in benchmark reports v1–v6)
- Word TOC bookmark links to missing labels (typst fatal → plain-text degrade).
- `/*` block-comment poisoning from edge-whitespace emphasis runs and
  zero-width characters embedded by Word.
- Table auto-placement overflow on ragged grids (exact slot-flow replication
  + empty filler cells; column count by summed spans).
- Trailing hard-breaks before `#table(`; nested-table cell newline corruption.
- Emphasis/function-call glue (`*5*43`, `#box(..).x`) via zero-width guards.
- Term-list `/` line-start marker triggered by ASCII art.
- Letter-digit math glue (`k6`) causing unknown-identifier compile failures.
- Scheduler: `--batch` chunk starvation of threads; heavy files serialized
  inside one chunk; RSS-gate livelock (reverted — reservations only);
  child-process recursion (fork bomb) via `XXUN_IN_SUBPROCESS` guard.

### Security / robustness
- Zip-bomb guard honored (pathological declared decompression sizes refused).
- Corrupt archives and password-protected files rejected without sinking
  the batch; per-file panic isolation keeps workers alive.

## [0.1.0] — 2026-11-17..18

Initial implementation (three internal sprints; never released publicly):
CLI skeleton, discovery/naming, chunked scheduler, all three pipelines,
GFM renderer with media extraction, Typst world + renderers, fixture-based
test suite, first real-corpus benchmarks.

[0.7.0]: https://github.com/yfyang86/rsxxun/releases/tag/v0.7.0
[0.6.0]: https://github.com/yfyang86/xxun/releases/tag/v0.6.0
[0.5.0]: https://github.com/yfyang86/xxun/releases/tag/v0.5.0
[0.4.0]: https://github.com/yfyang86/xxun/releases/tag/v0.4.0
[0.3.0]: https://github.com/yfyang86/xxun/releases/tag/v0.3.0
[0.2.0]: https://github.com/yfyang86/xxun/releases/tag/v0.2.0
