# Release notes

What each version of xxun means for someone who uses it. Every change,
with what was measured, is in [CHANGELOG.md](CHANGELOG.md).

## 0.7.0 — 2026-12-22

xxun installs from crates.io again, a file is read by what it is rather
than by its name, and WPS Office and OpenDocument files convert
(experimental). 0.5.0 and 0.6.0 were not uploaded to crates.io: someone
coming from 0.4.0 gets this section and the two below it.

### What is new

**`cargo install --locked xxun` works.** xxun's engines are git
repositories, which crates.io does not take. A release republishes them,
and xxun's own crates, under `xxun-…` names at xxun's version — 81 crates
in all, each with its licence and a note of where it comes from. The
program built from them is the one built from this repository: every
output of the test set was compared.

**A file is read by what its bytes are.** A `.doc` that is really a
`.docx`, an RTF saved as `.doc`, a deck under a workbook's name: each is
read as what it is, on every target. One that already is what the target
makes is copied as it is. A macro-enabled package or a template under a
legacy name is skipped, with what it is.

**WPS Office files (experimental).** `.wps`, `.et` and `.dps` are the
Office 97-2003 files they are: `xxun docx a.wps`, `xxun xlsx a.et`,
`xxun pptx a.dps`, and `pdf` and `md` for each. A folder is searched for
them too; a file of another program under one of these names is skipped.

**OpenDocument (experimental).** An `.odt` is a document (`docx`, `pdf`,
`md`). An `.ods` is a workbook, read for its data: values, types and
merged cells, without fonts, fills, borders, pictures or charts. An
`.odp` is a deck: `pptx` and `pdf` read its slides at the content level —
text, pictures, shapes, tables and notes, without master pages,
animations or transitions — and `md --ir-mode` gives a section per slide.
Each note says what was left out.

**A formula with no stored result is calculated.** A workbook written by
a program often holds formulas and no results; the printed page and the
IR's Markdown showed blank cells. They now show the result, within 20
seconds a workbook; what could not be calculated is counted in the note.

**A long text in a sheet's last column is printed to the paper's edge**,
as Excel prints it, where it was cut at the column.

### What changes for you

- A folder run picks up `.wps`, `.et`, `.dps`, `.odt`, `.ods` and `.odp`
  files it used to pass over.
- A file under a wrong extension that used to fail, or to be skipped, may
  now convert or be copied; its note says so.
- The IR's value of a formula cell with no stored result is the
  calculated one, where it was empty.
- Two inputs with the same name converted in child processes both keep
  their output; one was lost.

### Known limits

- The WPS Office and OpenDocument routes are new and marked experimental.
  A presentation whose XML is nested deeper than 256 elements is refused.
- An `.ods` formula with an empty text as its result, or none stored, is
  a blank cell: the file does not tell the two apart.
- Windows is not yet tested by a runner of its own.

## 0.6.0 — 2026-12-07

The engines that keep the page are the default, RTF and SVG are read,
old files in East Asian code pages convert, and what Word and PowerPoint
themselves make of a file is now the measure.

### What is new

**The default keeps the page.** Without a flag, `docx`, `xlsx`, `pptx`
and `pdf` use the engines 0.5.0 called `--accurate-mode`:

| Input | `pdf` without a flag | Was, in 0.5.0 |
|---|---|---|
| Word (`.doc`, `.docx`, `.rtf`) | laid out on the document's own pages: sections, margins, columns, headers and footers, fonts and sizes | typeset afresh on A4 |
| Workbooks (`.xls`) | the printed sheet: page setup, column widths, fills, number formats, CJK glyphs embedded | each sheet as one long table |
| Decks (`.ppt`, `.pptx`) | the rendered slide under selectable text | content-level pages |

A file the main engine refuses is **salvaged** by the bundled one, in a
process of its own, and its note says `salvaged: …` and what was not
kept. `--fast-mode` asks for the bundled engines by name (what 0.5.0
did by default: the highest throughput, the content without the page).
`--accurate-mode` now means *no salvage*: a refused file fails with its
reason.

**RTF.** A `.rtf` goes wherever a `.doc` goes. Headings, lists numbered
as the file numbers them, tables, pictures, footnotes, comments, links,
headers and footers, equations in RTF's math markup, and text in the
code pages the file names.

**Drawings: `xxun pdf file.svg`.** An `.svg` or `.svgz` given by name
becomes one PDF page of its size, shapes as vectors, text selectable.
Each drawing is read in a process of its own with a time limit, so one
that crashes or hangs its reader fails alone. `--outside-pictures` lets
a drawing read pictures outside its own folder.
[docs/drawings.md](docs/drawings.md).

**Old files in Chinese, Japanese, Korean and other code pages.** Word
6.0/95 documents in Shift-JIS, GBK, Big5 and UHC convert (they were
refused). `--codepage gbk` (or `big5`, `shift_jis`, `euc-kr`, `1251` …)
says how to read text a file does not label; without it xxun guesses
when there is enough text, and the note says which.
[docs/encodings.md](docs/encodings.md).

**A Word page in the fonts the document was made with.** xxun carries
the metrics of the 416 faces Office ships. A document set in Calibri,
Cambria, 宋体 or MS Gothic is laid out in those widths and line heights
on a machine that has none of them, drawn in a stand-in; the note names
each stand-in.

**Decks.**

- The text under a rendered slide has its list marks — bullets and
  numbers — as PowerPoint's own PDF has (on two real decks: exactly
  PowerPoint's 100 and 24 bullets).
- A slide's title is found as its title by other readers of the
  `.pptx`; a shape turned and flipped turns the right way; a slide
  number box holds the number.
- A `.ppt` keeps its links; `md --ir-mode` carries the numbers of its
  charts.
- Text in the Symbol font (an equation's operators and Greek) is drawn
  as what it stands for on a machine without that font.

**Word.** Comments and footnotes of a `.doc` are in the `.docx` and the
Markdown; a table in a cell stays a table in a cell; a table keeps its
cell margins; `md --ir-mode` reads a `.doc` with the engine that keeps
the most (pictures in the Markdown of seven real documents: 7 → 137 of
137).

**Workbooks.** A printed workbook's numbers fit their columns, its rows
fit their text, and its CJK text is on the page.

### The new flags

| Flag | Target | What it does |
|---|---|---|
| `--fast-mode` | every one | The bundled engines: the content, at the highest throughput. 0.5.0's default |
| `--accurate-mode` | every one | The default's engines with no salvage: a refused file fails |
| `--codepage NAME` | Word 6.0/95 | The code page of text the file does not label |
| `--outside-pictures` | `pdf` of an SVG | Let a drawing read pictures outside its own folder |

### Upgrading from 0.5.0

- **Outputs change, because the defaults did.** A `pdf` of a Word file,
  a workbook or a deck is a different (and larger, slower) file than
  0.5.0 wrote; a `.docx` or `.xlsx` carries more of the source's
  formatting. To get 0.5.0's result, add `--fast-mode`.
- **`--accurate-mode` no longer selects an engine**; it forbids the
  salvage. Scripts that passed it keep working and now fail a file the
  engine refuses, as before.
- **A folder walk takes `.rtf`.** A folder that holds RTF files gives
  more output than with 0.5.0. Drawings are *not* picked up by a walk;
  name them.
- **A deck's PDF is rendered slides** at 150 dpi (`--pdf-dpi`): about
  0.4 MB a page. `--fast-mode` gives the small content-level pages.
- **Build as before**, from a checkout (`cargo install --path .`); Rust
  1.95. The binary is about 112 MB. xxun is still not on crates.io in
  this form: cargo cannot publish a crate with git dependencies.

### Known issues

- **The default `md` (without `--ir-mode`) can be stopped by one hostile
  Word file.** On the Apache POI folder, a fuzzer-made `.doc` makes the
  bundled reader ask for 27 GB; the process is aborted and the files
  after it are not converted. It was so in 0.5.0. `md --ir-mode` reads
  the same folder to the end (151 of 159). The default `md` also does
  not open Word 6.0/95 files.
- **Nine Word files give a PDF that differs byte for byte between two
  runs** (the pages look the same). Not yet explained.
- **RTF**: a table inside a table's cell is not kept as a table (its
  text is). No RTF written by Word itself was available to test; the
  measurements are on RTF written by LibreOffice and on the owner's
  files.
- **Drawings**: a line that mixes Latin and CJK is drawn whole in the
  CJK face when that face has all its characters. Seven
  self-referencing files of the SVG test suite crash the reader; each
  fails alone, with a reason.
- **Fonts a machine does not have**: xxun names its stand-in in the
  note. Word's own choice for a font nobody has differs from machine to
  machine, and so can the page count (seen: `KaTeX_Math`, which one
  Mac's Word draws in Segoe Print).
- **Long Word documents**: two of 470 and 1,056 pages come out 2 %
  shorter than LibreOffice's page count; Word's own count is not known
  yet.
- **Hyperlinks of a `.doc`** are not all kept (0 of 63 on one real
  document).

### Not carried

- **`--fast-mode`**: as 0.5.0's defaults — no page setup of a `.doc`,
  no charts, conditional formatting or comments of an `.xls`.
- **Workbooks, default**: charts; Excel 5.0/95 files are salvaged by the
  bundled engine.
- **`md --ir-mode`**: from a legacy `.ppt`, animations and transitions;
  a diagram drawn with shapes. The first line of each file says what
  was not carried.
- **EPS, AI, WMF/EMF, text and CSV** are not inputs.

### How it was checked

- **222 tests** of xxun, and 511 more: those of the four patched
  upstream crates whose tests run here (the `.doc` reader 237, the RTF
  reader 175, the `.ppt` reader 66, the deck PDF writer 22) and of
  xxun's own `xxun-fonts` (11). Linux x86-64, Rust 1.95.
- **A fidelity harness** (`harness/`): 41 synthetic documents, Latin and
  CJK, with known content, converted on every route and scored on four
  levels (content, structure, formatting, layout): 896 numbers held by a
  gate. And **seven real documents and decks** with the same file saved
  by Word and PowerPoint themselves, and their own PDF pages: 317
  numbers.
- **The Apache POI corpora**, 4 threads, no flags:

| Run | Converted | Of which salvaged |
|---|---|---|
| 159 `.doc` → `.docx` | 153 | 2 |
| 159 `.doc` → PDF | 151 | 0 |
| 159 `.doc` → `md --ir-mode` | 151 | – |
| 418 `.xls` → `.xlsx` | 409 | 18 |
| 418 `.xls` → PDF | 397 | 6 |
| 418 `.xls` → `md --ir-mode` | 391 | – |
| 147 `.ppt` → `.pptx` | 133 | 11 |
| 147 `.ppt` → PDF | 133 | 13 |
| 147 `.ppt` → `md --ir-mode` | 124 | – |

  Every file not converted says why: password-protected,
  fuzzer-corrupted, PowerPoint 95-era, no workbook stream.
- **The resvg test suite** (1,817 SVG files): 1,804 convert in one run;
  likeness to the reference pictures 98.05 where the reference renderer
  itself scores 98.44.
- **Microsoft's code-page tables** (cp932, cp936, cp949, cp950): 60,642
  entries decoded by the decoders in use; one difference, read as
  Windows reads it.
- **Fifteen files the owner found wrong** against Word's own pages on
  2026-12-03: six of eight defects fixed, one explained, one waiting
  for Word's page count.

Not checked for this release: the release commit itself has been built
and tested on Linux only. The owner built and ran an earlier commit of
this cycle on macOS (the defects of 2026-12-03 were found with it).
Windows has not been tried; the questions of `problems/set05` are
postponed.

## 0.5.0 — 2026-11-25

Decks go to PDF and to Markdown as well as to `.pptx`, every conversion
has an accurate engine, and Markdown can be read from one common
structure.

### What is new

**Decks in `pdf` and `md` too.** `pdf` and `md` now take a deck — a legacy
`.ppt` (also `.pps`, `.pot`) or a modern `.pptx` — as well as a document.

- `pptx`: the deck is rebuilt as positioned shapes — text boxes, tables
  and shape geometry kept, groups stay groups, pictures byte for byte. A
  deck the reader refuses (25 of the 147 Apache POI decks: fuzzer-corrupted
  files, PowerPoint 95-era files, password-protected ones) is read by a
  lenient reader instead, which keeps the content but not the layout; the
  file's note says `salvaged`, and a strict run fails it.
- `pdf`: by default one content-level page per visible slide. With
  `--accurate-mode` each slide is rendered as it looks on screen — a
  picture under a layer of selectable text, CJK included — at `--pdf-dpi`
  (150 by default, about 0.4 MB a page).
- `md`: by default a list of the deck's text. With `--ir-mode`, one
  section per slide (below).

**`--accurate-mode`: a second engine that keeps the page.** The default
engines are named by `--fast-mode`.

| Target | `--fast-mode` (default) | `--accurate-mode` |
|---|---|---|
| `docx` | Text, tables, pictures and notes; the page is not rebuilt | Sections keep their size and orientation, text boxes keep their anchors, footnotes, headers and fields stay; a flattened table of contents is rebuilt |
| `xlsx` | Values, formulas, column widths, pictures | 2.8 times as many bordered and 5 times as many filled cells, about 17 times faster; no column widths, comments, pictures or hyperlinks |
| `pptx` | deckcraft, a refused deck salvaged | The same file for every deck deckcraft reads; a refused deck fails |
| `pdf` of a deck | content-level pages | rendered slides |

In accurate mode a file the engine refuses fails with its reason. The
default engines are never used as a fallback.

**`md --ir-mode`: Markdown from one common IR.** The document is read
into one representation — text, sheets and slides alike — and the Markdown
is derived from it. The IR is written beside each file as JSON
(`<stem>.json`: `{"source": …, "ir": …}`): every block has an id, text
keeps its hints (bold, colour, size), a table keeps its spans, and
whatever the reader could not carry is listed under `ir.losses` and in a
comment on the first line of the Markdown. This is the output for text
that a program reads: retrieval, LLM and agent corpora.

- **Word (`.docx`)** keeps what the default Markdown loses: section
  numbers on headings (`## 2.1 Scope`), the label of each list item as
  Word counts it (`a)`, `（一）`), stacked table headers folded into one,
  a cell merged over rows, comments, footnotes, math, page headers and
  footers.
- **Workbooks** (`.xls`, `.xlsx`, `.xlsm`, `.xltx`, `.xltm`, `.xlsb`,
  `.ods`): every sheet, every row, as the application shows the grid —
  column letters, row numbers, so that every value has its address. A
  cell shows its value, then its formula: `6 $=SUM(B2:B3)$`.
- **Decks** (legacy and modern alike): the slide's number and title as the
  heading, the slide itself as a picture (`--dpi`, 96 by default), then
  its shapes in natural reading order — top to bottom, then left to
  right — a chart as a table of its data, and the speaker notes under
  their own heading.

**Large workbooks are written row by row.** Through a task pool with a
bounded number of rows in flight: a row is never dropped, the output is
the same bytes whatever `--nthread` is, and a workbook that would not fit
its share of `--mem-limit` fails with the reason. A million rows of three
cells take about 6 s with 8 threads.

**Logging.** Warnings only by default. `-v` adds progress and the report
of each conversion that was slow, stepped down or did not end well; `-vv`
every batch and every file's note; `-vvv` each batch's way through the
pool. `--log-file FILE` writes every event from `--log-level` up (debug
by default) with its time and module. The conversions worth talking about
(5 s or more, a batch size stepped down, a failure) are also reported in
a `streamed` section of the end-of-run summary, and every file's note is
in `.timing.csv`.

### The new flags

| Flag | Target | What it does |
|---|---|---|
| `--fast-mode` | every one | Names the default engines |
| `--accurate-mode` | every one | The second engine; excludes `--fast-mode` and `--ir-mode` |
| `--ir-mode` | `md` | Markdown from the common IR, with the IR as JSON |
| `--md-comments inline\|end\|both\|off` | `md --ir-mode` | Where comments appear; a quote with the author where they are anchored, by default |
| `--dpi N` | `md --ir-mode` | Resolution of the picture of each slide; 96 by default, `0` for none, 36 to 600 |
| `--pdf-dpi N` | `pdf --accurate-mode` | Resolution of a rendered slide page; 150 by default, 36 to 600 |
| `-v`, `--log-file`, `--log-level` | every one | How much a run says, and where |

Which one to use, with the cases for each: the README's section
*Which one to use*.

### Upgrading from 0.4.0

- **Rust 1.95 or later** (0.4.0 needed 1.88).
- **Build from a checkout**: `cargo build --release`, or
  `cargo install --path .`. The first build fetches deckcraft, wordcraft
  and gridcraft from GitHub, each pinned to one commit; later builds work
  offline. xxun is not on crates.io in this form: cargo cannot publish a
  crate with git dependencies.
- **`ppt → pptx` writes a different file than 0.4.0**: the reader changed.
  Over 117 Apache POI decks it keeps 212,258 characters of slide text
  against 203,578 before, and a master's text box no longer becomes a
  trailing "Slide Master" slide.
- **A directory walk takes `.pptx` now**, and `pdf` and `md` take decks:
  a directory that holds decks gives more output than with 0.4.0.
- **A failed conversion leaves nothing behind.** The partial output it may
  have written is removed, so a resumed run converts the file again
  instead of skipping it as done.
- **Document PDFs are the same pages.** The PDF backend is now a locally
  patched copy of typst-pdf (the accurate engines need it); over 242 real
  Word files every one of the 943 pages is pixel-identical to before.

### Not carried

- **Default engines**: xls charts, conditional formatting and comments;
  the page setup of a `.doc`; header and footer text that a deck's master
  defines but the deck does not display.
- **Accurate mode, Word**: some tables come apart (on one real document 72
  of 79 had the wrong rows and cells), and the borders and widths of some
  tables. The file's note counts the tables the two engines read
  differently — check it on documents with complex tables.
- **Accurate mode, spreadsheets**: column widths, freeze panes, comments,
  charts, pictures and hyperlinks.
- **`--ir-mode`**: from a legacy `.xls`, comments, pictures, hyperlinks
  and charts; from a legacy `.ppt`, comments, hyperlinks, animations and
  transitions; a diagram drawn with shapes. The first line of each file
  says so.

### How it was checked

- 161 tests, every mode, on public and Apache POI fixtures; they pass on
  macOS arm64 and on Linux x86-64 (Rust 1.95).
- The Apache POI corpora (readers that share no code with xxun: xlrd,
  openpyxl, python-docx, python-pptx), 8 threads, default settings:

| Run | Fast mode | Accurate mode |
|---|---|---|
| 147 `.ppt` → PDF (150 dpi) | 132 converted | 120 converted, 903 pages |
| 418 `.xls` → `.xlsx` | 407 converted, 24.3 s | 391 converted, 1.4 s |
| 159 `.doc` → `.docx` | 153 converted | 149 converted |
| 147 `.ppt` → `.pptx` | 133 converted, 11 salvaged | 122 converted |

- The Markdown of `--ir-mode` against what the applications show of the
  same files: headings, list labels, tables, each cell's shown value and
  formula, and the reading order of a slide's shapes.
- On Linux x86-64, from scratch (20 cores): the build takes 276 s and the
  same 161 tests pass. Over 115 decks and 360 workbooks of the Apache POI
  corpus: 90 decks to `.pptx` with the default engines and 78 with the
  accurate one, 76 to rendered PDF; 339 workbooks to `.xlsx` with the
  default engines and 313 with the accurate one; `md --ir-mode` writes
  314 workbooks and 79 decks to Markdown. Every file refused says why —
  password-protected, fuzzer-corrupted, PowerPoint 95-era, no workbook
  stream.

## Earlier versions

- **0.4.0** (2026-11-23) — renamed to xxun; Apache-2.0 only.
- **0.3.0** (2026-11-23) — `xlsx` and `pptx` targets: legacy spreadsheets
  and decks join the batch.
- **0.2.0** (2026-11-20) — first public release: `doc → docx`,
  `doc/docx → pdf`, `doc/docx → markdown`, batch machinery, memory
  governance.

Each in full: [CHANGELOG.md](CHANGELOG.md).
