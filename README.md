# xxun

> **About this repository.** This is xxun's published source. Its development records and
> measuring tools — the folders `Sprints/`, `problems/`, `harness/`, `benchmarks/`, `scripts/`
> and `tools/` that comments and documents here refer to — are kept apart and are not part of it.
> Everything needed to build, test and use xxun is here.

Batch conversion of legacy and modern Office documents — **doc→docx,
xls→xlsx, ppt→pptx, doc/docx/xls/ppt/pptx→pdf, doc/docx/ppt/pptx→markdown(+media)**
— in pure Rust. No LibreOffice, no Java, no OCR, no LLM. Converted
documents keep their pictures byte for byte. Spreadsheets and decks go to
Markdown too, with `md --ir-mode`. Experimental: the files WPS Office
names its own way (`.wps`, `.et`, `.dps`) and OpenDocument ones (`.odt`,
`.ods`, `.odp`) convert too.

Named after 许逊 (Xu Xun, 239–374) — the Daoist patriarch 许旌阳, one of the Four Great Celestial Masters (道教四大天师之一), remembered for the legend of 点石成金; "un" for
unstructured data.

Current version: **0.6.0** — [release notes](RELEASE_NOTES.md), and every
change in the [changelog](CHANGELOG.md).

> The full development environment (benchmark pipeline, verification
> scripts, reports) lives in the repository this crate is developed in;
> see `benchmarks/` on the project's source checkout.

## Two modes

There are two families of engines, and three ways to choose between them:

| | no flag | `--fast-mode` | `--accurate-mode` |
|---|---|---|---|
| Word (`docx`, `pdf`) | wordcraft; a file it refuses is salvaged by the bundled engine | bundled (office_oxide, the typeset PDF) | wordcraft; a file it refuses fails |
| Decks (`pptx`) | deckcraft; a deck it refuses is salvaged by the bundled reader | the same as no flag | deckcraft; a deck it refuses fails |
| Decks (`pdf`) | rendered slide by slide by deckcraft; a deck it refuses is salvaged as typeset pages | typeset, content-level pages | rendered by deckcraft; a deck it refuses fails |
| Workbooks (`xlsx`) | gridcraft, with the workbook's comments, pictures, links and rules put on it; a file it refuses is salvaged by the bundled engines | bundled (rxls, then office_oxide) | gridcraft; a file it refuses fails |
| Workbooks (`pdf`) | printed sheet by sheet by gridcraft; a workbook it refuses is salvaged as a typeset table | typeset: each sheet one table | printed by gridcraft; a workbook it refuses fails |
| Aim | the result a person expects, and never failing on a file some reader can open | throughput with bounded memory | the layout kept, or the run stops |

The storytold engines (wordcraft, gridcraft, deckcraft) keep shapes,
tables and figures in their position and formatting. The bundled ones
(office_oxide, rxls, anydoc, the typeset PDF) keep the content and are the
fastest. A salvaged file says `salvaged` in its note; a strict run
(`--profile safe`) fails it instead. `md` has a mode of its own,
`--ir-mode`.

## Which one to use

Without a flag each kind of file takes the engine that gives the result a
person expects, and falls back where another reader can still open the
file. Say `--fast-mode` when throughput matters more than the page, and
`--accurate-mode` when a file that cannot be kept faithfully should stop
the run. What each choice gives, and when to use it:

| Choice | What you get | Use it when |
|---|---|---|
| `docx` (default) | Word read by wordcraft: sections keep their size and orientation, text boxes keep their anchors, formatting, footnotes, headers and fields stay, tables keep their merged cells and the tables inside their cells, headings numbered through their style keep their numbers, comments keep their text, author and place; a flattened table of contents is rebuilt. A file wordcraft refuses (Word 2, some Word 6/95 files, a damaged header) is salvaged by the bundled engine and says so | The default for Word |
| `docx --fast-mode` | `.doc` read by the bundled engine: text, tables, pictures and notes. No formatting and no page: size and orientation are lost, positioned text boxes flow inline, fields become plain text | A first pass over many documents, where only the content matters |
| `docx --accurate-mode` | The same file as the default for every document wordcraft reads; one it refuses fails. The tables of Word 6/95 files still come apart: the file's note counts the tables the two engines read differently | Every document must keep its page or the run must stop |
| `xlsx` (default) | Read by gridcraft: values, types and formulas, fonts, fills, borders, number formats, merged cells, column widths, row heights, hidden sheets, validation, defined names — and, put on the workbook by xxun, comments, pictures on their cells, hyperlinks, frozen panes, the autofilter, conditional formats ("cell is" and "formula is") and the page setup. Charts are not carried, and the note says so. An Excel 5/95 or damaged workbook is salvaged by the bundled engines (the note says `salvaged`) | The default for spreadsheets |
| `xlsx --fast-mode` | The bundled engines (rxls, with office_oxide when it cannot write the file): values, formulas, formatting where rxls reads it, pictures, hyperlinks. No comments, conditional formats or autofilter; on real workbooks less than half of the fills and borders. About eight times slower over a mixed corpus: one workbook can take seconds | Reproducing a result from before this default; a workbook the default reads wrongly |
| `xlsx --accurate-mode` | The same file as the default for every workbook gridcraft reads; one it refuses (Excel 5/95, encrypted, damaged) fails with its reason | Every workbook must keep its formatting or the run must stop |
| `pptx` (default) | Every deck read by deckcraft, with its links on the words that carry them (web, mail, another slide); a chart stays the picture the file draws, and the note says so; a deck it refuses is salvaged by the lenient reader, which keeps the content but not the layout (the note says `salvaged`) | The default for decks |
| `pptx --accurate-mode` | The same file as the default for every deck deckcraft reads; a deck it refuses fails | Every deck must be faithful or the run must stop |
| `pdf` of documents (default) | `.doc` and `.docx` laid out by wordcraft as the document is: each section's page size, orientation, margins and columns, headers and footers with their page numbers, fonts, sizes and colours as set, tables on their grid, the contents with their leaders — and text that can be selected. The final text: hidden text and tracked deletions are left out, as Word prints. Line breaks follow the fonts of the machine, and the file's note names the fonts it lacks and what each was drawn in. Chinese, Japanese and Korean text is set in a CJK font of the machine: the font the document names when installed, else a face of the same script and kind (`宋体` in a Song or Hei face, `ＭＳ ゴシック` in a Japanese gothic), chosen by the script the document is written in. A file wordcraft refuses is typeset instead, and says so A font the machine lacks is drawn in a stand-in, and where xxun knows the font's metrics — every font Office ships: Cambria, Verdana, Tahoma, Georgia, Consolas, Aptos, 宋体, 黑体, 微软雅黑, ＭＳ 明朝, 맑은 고딕 and some two hundred more — the text is laid out in those metrics, so lines break and pages end where the document's own font would put them; the note says which (`Cambria (drawn in Caladea at Cambria's widths)`) | The default for Word: a contract, a filing, a report to print |
| `pdf --fast-mode` (documents) | Typeset afresh by the in-process engine, on A4 with the template's fonts and margins, whatever the document's sections say. Hidden text and tracked deletions are printed. About three times the throughput on one-page documents; slower than the default on very long ones | A printable copy of very many documents, where the exact page does not matter |
| `pdf --accurate-mode` (documents) | The same file as the default for every document wordcraft reads; one it refuses fails | Every page must be the document's or the run must stop |
| `pdf` of workbooks (default) | Printed as the application would print: each visible sheet on its own paper and orientation, cells with their widths, fills, borders and number formats, merged cells, pages broken where the page setup breaks them, headers and footers; fast and light (20,000 rows in a second). A row the file gives no height — a workbook written by a program — is fitted to its tallest font and its wrapped text, as the application does on opening it (the note counts them); no row is taller than Excel's 409.5 pt, and a wrapped text taller than its cell shows its first lines. A text that is not wrapped runs over the empty cells to its right and is printed up to the paper's edge, as Excel prints it; the note counts the cells whose text is past the edge (a sheet that prints its gridlines or its column letters, is centred on the page, or has a print area keeps its page, and the note says so too). A formula without a stored result — what a workbook written by a program has — is calculated before the sheet is laid out; a stored result is printed as stored, and the note counts what was calculated. Text is measured and drawn in a face with the metrics of the workbook's own font, embedded in the file — the font itself when the machine has it, else Carlito for Calibri, Liberation Sans for Arial, and so on — so numbers fit the columns they fit in the application; Chinese, Japanese, Korean, Cyrillic and Greek text is drawn with glyphs embedded from a font of the machine. The text shows in any reader and can be copied and extracted. The note names a font with no such face on the machine, and counts characters no font has. Charts of an `.xls` are not printed. At most 2,000 pages A workbook the print engine refuses (Excel 5/95, a damaged file) is typeset as a table instead, and its note says `salvaged` | The sheet must look like the sheet, in Latin or CJK; the default |
| `pdf --fast-mode` (workbooks) | Each sheet typeset as one long table on A4: the values, with every font embedded. No column widths, fills, number formats or page setup, and a large sheet is typeset in one piece — 20,000 rows take gigabytes and ten times as long. The default up to 0.5.0 | Every value in full where the printed sheet would clip it or print `####`; reproducing an earlier result |
| `pdf --accurate-mode` (workbooks) | The same file as the default for every workbook gridcraft reads; one it refuses fails with its reason | Every page must be the sheet's or the run must stop |
| `pdf` of decks (default) | Rendered as in PowerPoint: one page per slide at the slide's size, a picture under a layer of selectable text, at `--pdf-dpi` (150 by default, about 0.4 MB a page — some fifteen times the typeset PDF). Hidden slides are skipped; notes are never rendered. A deck the slide engine refuses (PowerPoint 95, a damaged file) is typeset instead and its note says `salvaged` | The deck must look as it does on screen; the default |
| `pdf --fast-mode` (decks) | Content-level pages: one per visible slide, the content flowing; a long slide continues on the next page. Small, sharp at any zoom, ten times faster. The default up to 0.5.0 | Small files where the text and its order matter more than the look |
| `pdf --accurate-mode` (decks) | The same file as the default for every deck deckcraft reads; one it refuses fails with its reason | Every page must be the slide or the run must stop |
| `md` (default) | One reader for every format: text, headings, lists, tables and media. Word loses section numbers and some table structure; a workbook shows values without formulas; a deck is a list of its text with no slide boundary | A quick look at a file, or when this output is the one already in use |
| `md --ir-mode` | The Markdown derived from one common IR, with the IR written beside it as JSON. Word — `.doc` and `.docx` alike, each by the reader `docx` and `pdf` use — keeps section numbers, list labels, merged table cells, comments, footnotes and the anchors of a table of contents; a workbook keeps every row with each cell's address and its formula, and shows the result of a formula the file stores none for, calculated (a stored result is shown as stored); a deck keeps each slide as a section with its picture, its shapes in reading order and its speaker notes apart. A file the reader cannot open falls back to the default reader | The best practice for text read by a program: retrieval, LLM and agent corpora, data extraction. Whatever must keep its structure |

Options that change what the Markdown holds (`md --ir-mode`):

| Option | What it does | Use it when |
|---|---|---|
| `--md-comments inline` (default) | A comment is a quote with its author, after the paragraph it is anchored in | Reading or reviewing a document with its comments in context |
| `--md-comments end` | All comments in a section at the end of the file | Splitting the text into chunks: an inline quote breaks the paragraph it sits in |
| `--md-comments off` | No comments in the Markdown (the JSON keeps them) | Clean text for indexing |
| `--dpi N` (default 96) | The resolution of the picture of each slide of a deck; `0` writes none. A 16:9 slide is 1280 × 720 pixels at 96 (about 140 KB a slide on average over public decks, up to about 1 MB) | Keep 96 for a person or a vision model to read a slide; raise it when small text or a fine diagram must be legible; `0` when the text is enough and the corpus is large. Deck pages under `pdf` have their own flag, `--pdf-dpi` |

Options that change how a run goes (every target):

| Option | What it does | Use it when |
|---|---|---|
| `--profile single` | One file at a time, one thread, tight limits | Debugging one file |
| `--profile safe` | Two threads, small chunks, strict: a partial result is an error | Untrusted input |
| `--profile balanced` (default) | Threads = cores (8 at most), 4 GB budget | Most runs |
| `--profile fast` | All cores, larger chunks, 8 GB budget | A trusted corpus on a large machine |
| `--nthread`, `--mem-limit` | Set the threads and the memory budget directly; each worker gets an equal share of the budget | Tuning one of the profiles. A single large workbook that does not fit its share is refused with the memory it needs: raise `--mem-limit` or lower `--nthread` |
| `--force` | Convert again even when the output exists (the default skips it, so an interrupted batch resumes) | The converter changed, or the outputs are stale |
| `--input-file FILE` | A list of inputs, one path a line | The file list comes from elsewhere |
| `-v`, `-vv`, `-vvv`, `--log-file`, `--log-level` | Say more while running: warnings only by default; then progress and a report per conversion; every batch; and a file with every event | A long run, or one file that is slow or fails |

In short:

```sh
# A corpus that a program will read (retrieval, an agent): structure kept, comments apart from the text
xxun md corpus/ -o out/md --ir-mode --md-comments end

# An archive of Office files
xxun docx docs/   -o out/
xxun xlsx books/  -o out/
xxun pptx decks/  -o out/

# A deck as it looks on screen, and the same deck as text for a program
xxun pdf  deck.ppt -o out/pdf --accurate-mode
xxun md   deck.ppt -o out/md  --ir-mode
```

## Build

```sh
cargo build --release
# binary: target/release/xxun
```

Requires Rust ≥ 1.95 (edition 2024). The first build fetches the
accurate-mode engines from GitHub — deckcraft, wordcraft, gridcraft and
their shared libraries, each pinned to one commit; later builds work
offline. No runtime dependencies; system fonts are picked up automatically
(CJK is set in the machine's CJK fonts: install a Noto CJK, Source Han or
WenQuanYi family on a server that converts Chinese, Japanese or Korean
documents).

### From crates.io

```sh
cargo install --locked xxun
```

(From 0.6.0 on, once that release is published; crates.io has 0.4.0
today. `--locked` builds with the versions xxun was tested with.)

crates.io takes a crate only when everything it depends on is on
crates.io too, and xxun's engines are git repositories. So a release
publishes them as well, each as a crate named `xxun-…`: upstream's
source untouched, a manifest of xxun's, and an `UPSTREAM.md` that says
whose code it is. They exist so that xxun installs; they are not those
projects' releases, and nothing else should depend on them. The
repository itself keeps its git pins — the redirection happens at
release time, by a tool kept with the development records
(`tools/crates_release.py`; its runbook is `tools/RELEASING.md`).

From a checkout: `cargo install --path .`.

### xxun's own crates

There is no `vendor/` directory. Where xxun needed to change an upstream
crate — a reader that dropped something, a PDF writer that left
something out — and upstream is not asked to take the change, the crate
is **forked into `crates/` under xxun's own name**, and xxun depends on
it like on any crate of its own. Upstream's repositories are never
touched.

| Crate | Forked from | What xxun changed |
|---|---|---|
| `crates/xxun-docbin` | `craft-doc-binary` (storytold/craft-libs) | the Word 97-2003 and 6.0/95 reader: tables, cell margins, East Asian text, the code-page hint |
| `crates/xxun-rtf` | `craft-rtf` (storytold/craft-libs) | the RTF reader: lists, math, character spacing, an empty paragraph's mark |
| `crates/xxun-ppt` | `deckcraft-ppt` (storytold/deckcraft) | the PowerPoint 97-2003 reader: tables, links, titles, text outside a drawing |
| `crates/xxun-deck-pdf` | `deckcraft-pdf` (storytold/deckcraft) | list marks in the text under a slide |
| `crates/xxun-typst-pdf` | `typst-pdf` 0.15.1 (crates.io) | four edits, to build against the `krilla` fork deckcraft needs |
| `crates/xxun-sheet-pdf` | `gridcraft-pdf` (storytold/gridcraft) | embedded glyphs and text faces for a printed workbook |
| `crates/xxun-fonts` | – (xxun's from the start) | font names, stand-ins, Office font metrics |

In each fork:

- `UPSTREAM.md`: the repository, the commit, the licence, and how to
  move to a newer upstream.
- `OURS.diff`: every line xxun changed against that commit, and nothing
  else (about 3,300 lines in all, in some 45,000 of upstream's). It
  applies to pristine upstream and gives the crate's source.
- `LOCAL-CHANGES.md`: why, sprint by sprint.

`tools/fork_diff.py` writes the first two; `tools/fork_diff.py --check`
fails when a committed `OURS.diff` is no longer what the sources give.

One fork keeps upstream's package name: `crates/xxun-sheet-pdf` is
still `gridcraft-pdf`, substituted by a `[patch]` entry, because
upstream's `gridcraft-engine` — not xxun — is what calls it to print a
workbook. Its `UPSTREAM.md` says so. The only other `[patch]` points
`krilla` at storytold's own fork, as deckcraft requires.

The forks keep the tests they came with, beside the tests of xxun's
changes: `cargo test --release -p xxun-docbin`, `-p xxun-rtf --features
doc`, `-p xxun-ppt`, `-p xxun-deck-pdf`, `-p gridcraft-pdf`, `-p
xxun-typst-pdf`.

## Quick start

```sh
xxun docx letters/  -o out/                        # .doc  → .docx
xxun docx memo.rtf  -o out/                        # .rtf  → .docx (and pdf, md --ir-mode)
xxun xlsx ledgers/  -o out/                        # .xls  → .xlsx
xxun pptx decks/    -o out/                        # .ppt  → .pptx
xxun pdf  docs/     -o out/pdf                     # .doc/.docx → PDF, on the document's own pages
xxun pdf  docs/     -o out/pdf --fast-mode         # .doc/.docx → PDF, typeset afresh: the fastest
xxun md   reports/  -o out/md --media-path out/media  # → Markdown + media
xxun md   ledgers/  -o out/md --ir-mode               # workbooks → Markdown + the IR as JSON
xxun md   decks/    -o out/md --ir-mode               # decks → Markdown + the IR as JSON

xxun docx letters/  -o out/ --fast-mode            # the content only, at the highest throughput
xxun docx letters/  -o out/ --accurate-mode        # keep the page, and fail a file that cannot keep it
xxun xlsx ledgers/  -o out/ --accurate-mode        # the default's engine, and fail a workbook it cannot read
xxun pptx decks/    -o out/ --accurate-mode        # keep shape geometry
xxun pdf  decks/    -o out/pdf                     # rendered slides under selectable text
xxun pdf  decks/    -o out/pdf --fast-mode         # typeset pages: small, the content in reading order
xxun pdf  ledgers/  -o out/pdf                     # workbooks printed sheet by sheet, CJK glyphs embedded
xxun pdf  ledgers/  -o out/pdf --fast-mode         # each sheet as one typeset table: every value in full

xxun md   reports/  -o out/md --ir-mode             # Markdown through the common IR, + the IR as JSON

xxun pdf  logo.svg chart.svgz -o out/pdf           # a drawing → one PDF page of its size, text selectable
xxun pdf  report.svg -o out/pdf --outside-pictures # … and let it read pictures outside its own folder
```

Inputs are files or directories (walked recursively). `--input-file` takes
a manifest with one path per line (`#` comments, also inline ` # …`;
relative paths resolve against the manifest's directory). Full flag
reference and troubleshooting: `xxun --help`.

**RTF.** A `.rtf` file goes where a `.doc` goes: `docx`, `pdf` and
`md --ir-mode` read it with the engine that reads Word files and keep
its headings, lists, tables, pictures, footnotes, comments, links,
headers and footers. A table inside a table's cell is not kept as a
table (its text is). `--fast-mode` reads RTF for `pdf` and `md` with
the bundled engine and does not make a `.docx` of one.

**Drawings.** `xxun pdf` takes an `.svg` or `.svgz` *given by name* (or
in an `--input-file` list): shapes stay vectors, text stays text. A
folder walk does not pick drawings up — a folder of documents usually
holds icons nobody asked for. Each drawing is read in a process of its
own with a 20 s limit (`XXUN_VECTOR_SECONDS`), so one that crashes or
hangs the reader fails alone, with a reason. A font the machine lacks
takes the stand-in the same name takes in a Word file, and the note
says which. A picture the drawing names by a path outside its own
folder is not read unless you give `--outside-pictures`, and the note
counts the ones left out. The other targets (`docx`, `md`, …) skip a
drawing and say `pdf` is its route. All of it, with examples:
[docs/drawings.md](docs/drawings.md).

**Old files in Chinese, Japanese, Korean, Russian or another non-Western
code page** that come out as rows of accented letters (`ÖÐÎÄ`): give
`--codepage gbk` (or `big5`, `shift_jis`, `euc-kr`, `1251` …). What the
option does, how to tell a file needs it and the names it takes are in
[docs/encodings.md](docs/encodings.md).

A directory walk takes `.doc`, `.docx`, `.rtf`, `.xls`, `.ppt`, `.pptx`, `.pps`,
`.pot`, the files WPS Office names its own way (`.wps`, `.et`, `.dps`),
`.ods`, `.odt` and `.odp` — under `pdf` too, where an `.xls` becomes a PDF of its sheets; under `--ir-mode` it takes the other workbooks too (`.xlsx`,
`.xlsm`, `.xlsb`, `.ods`), and any workbook given by name is read.

A file is read by what its bytes are, not only by its name. One that
already is what the target makes — a `.docx` saved as `.doc`, a `.pptx`
as `.ppt`, a PDF as `.docx` — is written as it is, byte for byte, and the
note says `copied as it is`. For a target that converts one family, a file
of another family under that family's name is skipped with what it is
(`… is a PowerPoint presentation (.pptx), not a Word document`). A `.docx`
saved as `.ppt` prints its page; `md` gives what the file's true name
would give. A PDF is not an input of `md`: given one, the file is skipped
and said to be a PDF.

**WPS Office files (experimental).** WPS Writer, Spreadsheets and
Presentation save in the Office 97-2003 formats under names of their own:
`.wps`, `.et`, `.dps`. Each target takes them for what they are, as it takes
a `.doc`, an `.xls` or a `.ppt`: `xxun docx a.wps`, `xxun xlsx a.et`,
`xxun pptx a.dps`, and `pdf` and `md` on all three. What WPS keeps in
streams of its own (`WpsCustomData`, `ETExtData`) is not read.

**OpenDocument spreadsheets (experimental).** `xxun xlsx a.ods` and
`xxun pdf a.ods` read the data: every sheet, its values with their types, its
merged cells. A formula is written as the result the file stores (one it
stores none for — an empty text among them, which LibreOffice stores the
same way — is a blank cell, counted in the note), fonts, fills, borders, pictures
and charts are left out, and a number format is kept only for a date, a time,
a percentage or a currency — a date prints as its serial number where the
column is too narrow. The note says so.

**OpenDocument text (experimental).** `xxun docx a.odt` and `xxun pdf a.odt`
read the document as Word is read — its styles, lists, tables and pictures,
laid out by wordcraft on the document's own page — and write what a `.doc`
gives. In `--fast-mode` the PDF is typeset, as a Word document's is.

**OpenDocument presentations (experimental).** `xxun pptx a.odp` and
`xxun pdf a.odp` read the slides as they are drawn — each page a slide of
the page's own size, with its text boxes, pictures, shapes, groups, tables
and speaker notes — and write what a `.ppt` gives; a hidden page is not
printed. The reading is at the content level: what a master page draws
behind a slide, animations, transitions, charts and gradients are not
carried, and the note says so. In `--fast-mode` the PDF is typeset, as a
document's is.

## Fidelity

### Fast mode (`--fast-mode`)

- **xls → xlsx**: cell values and types, formulas, fonts/fills/borders,
  number formats (dates stay dates), merged cells, column widths and row
  heights, hidden sheets, data validation, defined names, pictures
  re-anchored to their cells. Charts, conditional formatting and comments
  are not carried. Not carried either: metafile (EMF/WMF) pictures, grouped
  pictures, and any file whose record layout neither bundled engine accepts
  (those fail loudly rather than producing an empty workbook).
- **ppt → pptx**: deckcraft rebuilds the deck as positioned shapes: groups
  stay groups, gradients and pattern fills carry over, pictures are
  written byte for byte, speaker notes are kept. Links are kept on their
  words — web and mail addresses, links to another slide, the jumps of a
  show — for Latin and CJK text alike (over the POI decks, 44 of the 53
  links LibreOffice keeps; the other nine are in one dual-format file).
  A chart or an embedded sheet stays the picture the deck draws for it;
  its numbers are in `md --ir-mode`. A table is a table — rows,
  columns, merged cells, each cell's text, fill and borders — where
  PowerPoint 97-2003 stores a group of rectangles and lines: over 115 decks
  of the Apache POI corpus, 42 of the 43 tables LibreOffice reads, and
  97.6 % of their cells. Over 117 POI decks:
  212,258 characters of slide text, against 203,578 for office_oxide, the
  reader used before. Not carried: header/footer text a master defines but
  the deck does not display, and text boxes arrive as fixed-size shapes. A
  deck deckcraft refuses (25 of the 147 POI decks: fuzzer-corrupted files,
  PowerPoint 95-era files, password-protected ones) goes to office_oxide's
  lenient reader, which keeps the content but not the layout; the note
  says `salvaged`. A strict run fails it instead.
- **doc → docx** (`--fast-mode`, and the salvage of a file wordcraft
  refuses): text, tables, pictures and notes. The page is not rebuilt:
  section properties are missing, so size and orientation are lost,
  positioned text boxes flow inline and fields become plain text.
- **pdf** (`--fast-mode` for documents): documents are typeset by an in-process typst engine (LaTeX→Typst
  math translation with a verbatim fallback; EMF/WMF pictures are skipped
  with a visible note). Decks render as content-level pages — one per
  visible slide, the rest flowing top to bottom, a long slide continuing
  onto the next page.
- **md**: GitHub-Flavored Markdown with media extracted byte-for-byte.

### IR mode (`md --ir-mode`)

The document is read into one representation, the common IR, and the
Markdown is derived from it. The IR is written beside each file as JSON
(`<stem>.json`: `{"source": {…}, "ir": {…}}`) — every block has an id,
text carries its resolved hints (bold, italic, strike, underline, colour,
size, font, baseline), tables keep their spans and header rows, a list
item keeps the label the source counts for it, and whatever the reader
could not carry is listed under `ir.losses`.

`.docx` is read with wordcraft, workbooks (`.xls`, `.xlsx`, `.xlsm`,
`.xltx`, `.xltm`, `.xlsb`, `.ods`) with gridcraft, decks (`.ppt`, `.pps`,
`.pot`, `.pptx` and the other PowerPoint packages) with deckcraft, every
other format with anydoc; a file its reader cannot open falls back to
anydoc. Media is extracted byte for byte.

**Word.** What the Markdown keeps beyond the default path, measured on
three real Word documents against the files Word saved: section numbers
on headings (`## 2.1 Scope`), the label of each list item as Word counts
it (`a)`, `（一）`, `1.1.`), the bookmark a table of contents points at
(`<a id="…"></a>` on the heading), stacked table headers folded into the
one a pipe table has (`Region<br>North`), a cell merged over rows
holding its column, footnotes, comments, math, page headers and footers,
and a picture's caption as its alt text.

- **Comments** are a quote with the author after the paragraph they are
  anchored in: `> **Comment by Ada**: …`. `--md-comments end` puts them in
  a section at the end instead, `both` does both, `off` leaves them out of
  the Markdown (the JSON keeps them).
- **A list label Markdown cannot count** (`a)`, `（一）`, `1.1.`) is kept as
  text on a bullet: `- a) text`.
- **Page headers and footers** close the file, one entry per distinct
  text, with the sections that show it; a page number is written `{PAGE}`.

**Decks.** Each slide is a section: its picture, its shapes in reading
order, its notes. A link is a Markdown link on its words; a link to
another slide leads to that slide's section. Under a chart or an embedded
sheet of a `.ppt`, after the picture the deck draws for it, comes its data
as a table — the categories, the series, the values of the chart's
datasheet (Microsoft Graph), or the first sheet of an embedded Excel
workbook: over the POI decks, 32 of the 39 such objects that slides show
(the other seven are Excel 5 workbooks, and the note counts them).

**Workbooks.** One file per workbook, one section per sheet in the
workbook's order. A sheet is the grid as the application shows it —
column letters over the table, row numbers down the first column — so
that every value has its address and a formula's `A1` can be found. Every
row is written, however large the sheet:

```markdown
# sales.xlsx

## Summary

|   | A | B | C |
|---|---|---|---|
| 1 | Item | Qty | Price |
| 2 | Apple | 3 | 1.5 |
| 3 | Total | 6 $=SUM(B2:B3)$ | 4.5 |
```

- **A cell shows its value as the application shows it** (number format
  applied: `2026-01-31`, `12.5%`, `#DIV/0!`), then its formula:
  `$=SUM(A1:A2)$` in a cell that shows something, `\[=VLOOKUP(…)\]` in a
  cell that holds nothing else. The formula is verbatim.
- **Empty rows**: one is an empty row, two or more are one `| … |` row.
- **After the table**: comments by address (`- **B3** — Ada: check the
  sum`, each answer under its own), pictures, hidden rows and columns.
  Hidden sheets are marked `(hidden)`; defined names close the file.
- **A link to a cell of the same workbook** leads to that sheet's section.
- **In the JSON, not in the Markdown**: styles (bold, colour, fill,
  borders, number format), column widths, merged ranges, freeze panes,
  validations, conditional formats, print setup.

**Decks.** One file per deck, one section per slide in the deck's order —
a legacy `.ppt` and a `.pptx` alike:

```markdown
<a id="slide-2"></a>

## Slide 2: Regional growth

![Slide 2](media/deck_1a2b3c4d/slide-002.png)

Revenue grew in every region

- North: up 12 %
  1. New offices in two cities
  2. A second office
- South: up 4 %

![Three colour bands](media/deck_1a2b3c4d/img-003.png)

| Region | People |
|---|---|
| North | 12 |

**Chart: Quarterly figures** (Column)

|  | Revenue | Costs |
|---|---|---|
| Q1 | 10 | 8 |

### Speaker notes

Mention the exchange rate before the slide.
```

- **The heading is the slide's number and its title**; a hidden slide is
  marked `(hidden)`.
- **The slide as a picture comes first**: rendered as the application
  shows it — background, master and layout graphics, every shape. PNG at
  `--dpi` (96 by default: 1280 × 720 for a 16:9 slide; `0` writes none).
  It is the one picture that is not the file's own bytes.
- **Then the shapes in natural reading order**, top to bottom, then left
  to right: text boxes (bullets as a list nested by outline level),
  pictures byte for byte with their alt text, tables, a chart as a small
  table of its data, a group's shapes in order inside the group. A shape
  parked whole outside the slide comes last, under `Off the slide`.
- **Speaker notes** close each slide under their own heading; comments
  follow with their author.
- **Masters and layouts close the file**: the text they carry, written
  once.
- **In the JSON, not in the Markdown**: every block's frame, text hints,
  each shape's fill and line, slide size and layout.

Not carried yet: a diagram drawn with shapes (one line in the loss
comment). From an Excel 97-2003 file (`.xls`) the reader does not import
comments, pictures, hyperlinks or charts, and expands shared formulas up
to 262,144 a sheet; from a PowerPoint 97-2003 file (`.ppt`) it does not
read comments, animations or transitions. The file's first
line says so each time, with anything else the reader left out
(animations, ink, text effects).

### What was not carried

In `--ir-mode` the first line of each file is an HTML comment that lists
what the reader could not carry: an agent sees it, a person does not.

### Large sheets, logging and the report

A workbook is written row by row: cells are rendered to Markdown and JSON
in batches on the worker threads, written in order by one writer, with a
bounded number of batches in flight. When memory rises the batches get
smaller — a row is never dropped, and a workbook that would not fit its
share of `--mem-limit` fails with the reason. The output is the same
bytes whatever `--nthread` is. A million rows of three cells: about 5 s
to read and 1 s to write with 8 threads; the reader holds the workbook
in memory, about 2.1 GB for those three million cells.

The terminal shows warnings unless `-v` says more; `--log-file FILE`
takes everything from `--log-level` up, one line per event with the time
and the module. Each level says what the one before did, and more:

| Level | What it says |
|---|---|
| error | a file failed, a batch could not be rendered, the pool stopped |
| warn | a fallback to another reader, a batch size stepped down |
| info | progress every 5 s, and the report of each conversion that took 5 s or more, stepped down, or did not end well |
| debug | every batch once written; a pool started; every file's note |
| trace | each batch's way through the pool: which thread, how long to render, how long the writer waited |

The same report is the file's note in `.timing.csv`, and — for the
conversions worth talking about — a `streamed (written row by row):`
section of the end-of-run summary:

```
ledger.xls: 40,001 rows, 589,831 cells, read in 851.3ms, written in 314.6ms (127,167 rows/s),
  4 thread(s), batches of 256 rows, 16 in flight at most, model +366 MiB, stream +32 MiB,
  waited 49.9ms on renders, stepped down to level 1 at row 3,340, 890.9ms in (the stream grew by 32 MiB over the model)
```

### Accurate mode (`--accurate-mode`; without the flag, the same engines with a salvage)

Measured against the files Word, PowerPoint and Excel themselves make from
the same sources, and over the Apache POI corpora read back with
python-docx, python-pptx and openpyxl (readers that share no code with
xxun).

- **ppt → pptx**: the same deckcraft reader as the default. For a deck it
  reads, both modes write the same file; what the default salvages,
  accurate mode refuses.
- **doc, docx → pdf (wordcraft)**: the document laid out on its own
  pages by wordcraft's layout engine and written with embedded font
  subsets, links, and an outline from the headings. Against LibreOffice's
  PDF of the same files, on the harness's corpus: every page the right
  size, every file the right number of pages, the ink in the same places
  to 91 % (45 % for the typeset PDF). The final text is shown: hidden text
  and tracked deletions are left out, comments are not drawn. Gaps: a
  column that holds a table is widened to fit it, where other layouts
  squeeze the inner table; headers that differ by odd, even and first
  page are partly wrong.
- **decks → pdf (deckcraft)**: one page per visible slide, laid out as in
  PowerPoint — a rendered picture under a layer of selectable text, CJK
  included. About 0.4 MB per page at the default `--pdf-dpi 150`. Hidden
  slides are skipped; speaker notes are never rendered.
- **doc → docx (wordcraft)**: sections keep their size and orientation,
  text boxes keep their anchors, footnotes, headers and fields stay. A
  table of contents that the reader flattens is rebuilt as one paragraph
  per entry. Tables keep their rows however wide they are, merged cells
  their spans, and cells their own borders: over 138 documents of the
  Apache POI corpus, scored against LibreOffice's conversion of the same
  files, 74 % of the merged cells agree (4 % in 0.5.0; the default
  engine: 76 %) and superscripts and subscripts are kept. A table in a
  cell is a table in a cell, and a heading numbered through its style has
  its number. Comments are carried — what each says, who wrote it, where
  it is attached — though not the stretch of text a comment covers, its
  date or its replies. Gap: the tables of Word 6/95 files come apart. The
  file's note counts the comments, and the tables the two engines read
  differently.
- **workbooks → pdf (gridcraft, the default)**: the print path of the engine — print
  areas, scaling and fit to pages, page breaks, headers and footers,
  gridlines — written by its own PDF writer. The page setup of an `.xls`
  (paper, orientation, scale, margins, header and footer, breaks) is read
  by xxun from the file, since the engine's `.xls` reader does not. Against
  LibreOffice Calc's PDF of the same files, on the harness's corpus: 91 %
  of pages the right size and 82 % of files the right number of pages (the
  typeset PDF: 57 % and 36 %). Over 418 Apache POI workbooks, with no flag: 391 printed
  and 6 salvaged as a typeset table in 14 s (5 s without the salvaged
  ones), 21 refused with a reason; the typeset table, the default up to
  0.5.0, was stopped by the system at 13.6 GB on the same folder. Text outside
  Windows-1252 — CJK, Cyrillic, Greek — is drawn with glyphs embedded from
  a font of the machine (a face for each script, chosen once; set
  `XXUN_PDF_FALLBACK_FONTS` to a list of font files to name them, or to
  `none`): of the 26 POI workbooks whose PDF needed a font of the reader
  before, one still does, for one character. Latin text is measured and
  drawn in a face with the metrics of the workbook's font (Carlito for
  Calibri, the Liberation faces for Arial, Times New Roman and Courier
  New; `XXUN_PDF_TEXT_FONTS=none` for the standard PDF fonts): on the
  harness's corpus the words of LibreOffice's page that are on xxun's go
  from 84 % to 94 %. A workbook set in a CJK font (`ＭＳ Ｐゴシック`, `宋体`,
  `新細明體`, `돋움`, by either of their names) is drawn, digits and Latin
  included, in a CJK face of the machine of the same script and kind, and
  its columns are counted in that font's digits, not Calibri's: over the
  20 such workbooks of POI, cells printed as `####` go from 609 to none.
  Gaps: one face for each of sans, serif and mono per workbook; charts of an `.xls` are not imported; adjacent cells' words can run together when the text is
  extracted from the PDF.
- **xls → xlsx (gridcraft, the default)**: over the 409 POI workbooks
  LibreOffice converts, against LibreOffice's own `.xlsx`: 97 % of the
  filled cells and 99.6 % of the bordered ones (the bundled engines: 42 %
  and 59 %), 99 % of the font sizes (38 %), 99.3 % of the values (91 %),
  83 % of the formulas (69 %), and every comment, hyperlink, frozen pane,
  autofilter and conditional format LibreOffice finds (the bundled
  engines: 9 %, 46 %, all, none, none). The whole corpus in 4.3 s, where
  the bundled engines take 36 s. Comments, pictures, conditional formats
  and the autofilter are read by the engine's reader and dropped by its
  adapter; hyperlinks, frozen panes and the page setup are read by
  neither: xxun reads all of them from the file and puts them on the
  workbook (`src/pipeline/xls_objects.rs`, `xls_page_setup.rs`). Not
  carried: charts and chart sheets, pictures inside grouped shapes, data
  bars, colour scales and icon sets. Shared formulas are expanded up to
  262,144 per sheet; past that the cells keep their values. Every loss is
  named in the file's note. Excel 5.0/95 workbooks are refused by this
  engine and converted by the bundled ones.

## Testing

```sh
cargo test        # 222 tests: units, fixture conversions, CLI behavior, every mode
cargo test -p xxun-docbin              # xxun's .doc reader: upstream's tests and xxun's (237)
cargo test -p xxun-rtf --features doc  # the RTF reader (175)
cargo test -p xxun-ppt                 # the .ppt reader (66)
cargo test -p xxun-deck-pdf            # the deck PDF writer (22)
cargo test -p gridcraft-pdf            # the workbook PDF writer, crates/xxun-sheet-pdf (57)
cargo test -p xxun-typst-pdf           # typst's PDF exporter (2)
cargo test -p xxun-fonts               # font names and metrics (11)
python3 harness/same_outputs.py --help # do two builds give the same outputs? (a refactor's acceptance)
```

Fixtures under `tests/fixtures/` are synthetic docx, xlsx and pptx
(red.png, two sample documents, and one of each kind written from plain XML
for `--ir-mode`) and real legacy binaries vendored from the Apache POI
test-data collection (Apache-2.0, see `tests/fixtures/LEGACY.md`).

### How much survives

`cargo test` says that conversions run. The harness says how much of a
document each one keeps:

```sh
python3 harness/run.py --work /tmp/xxun-harness --real tests/fixtures/doc
python3 harness/report.py /tmp/xxun-harness/results.json --gate harness/baseline.json
```

It writes a synthetic corpus with known content, has LibreOffice save it as
Word, Excel and PowerPoint 97-2003, converts those on every route, and
scores what survives — content, structure, formatting, layout — with
readers that share no code with xxun, beside LibreOffice's own conversion
(`harness/README.md`). The gate fails when a change keeps less than the
last accepted one did. Work is planned and recorded sprint by sprint under
`Sprints/`: the loop, the levels, the fidelity matrix and the roadmap.

## Benchmarks

Real-corpus stress testing (522 real `.doc`/`.docx` files — patent
disclosures, IPO filings, power-plant maintenance packs — plus Apache POI
legacy decks and 78 generated multi-page documents; warm runs, wall time
via `/usr/bin/time`, **process-tree peak RSS** sampled at 0.5 s, every
output verified by readers that share no code with the converter).
Apple Silicon (20 cores) and Linux x86-64; full methodology and P50–P99
tables in the reports under `benchmarks/reports/` (v1–v7).

The Word rows below — `.doc` → `.docx` and documents → PDF — were measured
on the bundled engines, which since the accurate engine became the default
for Word are `--fast-mode`. The laid-out PDF of the default takes about
2.8 times as long on one-page documents and less time on very long ones
(`Sprints/S10-word-default/4-test-fix.md`).

| Run | Time | Result |
|---|---|---|
| 100 real `.doc` → `.docx` (8T) | 1.13 s | 0 failures · 0.36 GB RSS |
| 120 real docs → Markdown (8T) | 0.32 s | 0 failures · 0.21 GB RSS |
| 120 real docs → PDF (8T) | 12.0 s | 0 failures · 893 pages · 1.86 GB |
| 600 mixed docs → PDF (12T) | 32.9 s | 9,227 pages · budget held |
| 600 small docs → PDF (12T) | 0.43 s | ~1,400 files/s |

**Memory-budget stress** (48 × 45 MB documents + 552 small, 20 threads):

| `--mem-limit` | Wall | E2E P99 (all files) | Peak tree RSS |
|---|---|---|---|
| 16 GB | 76.9 s | 68.3 s | 2.6 GB |
| 32 GB | 36.1 s | 31.6 s | 5.1 GB |
| 64 GB | 20.5 s | 17.0 s | 8.9 GB |
| 128 GB | 15.8 s | 15.2 s | 9.1 GB |

The budget is a throughput dial: low budgets keep small-file median latency
low (files finish immediately) while big files queue; high budgets compress
the whole batch into one window. 64 GB is the knee for this workload.

**Output volume** (600-document PDF run): **33,264 pages · 72.2M
characters · 11.1M words · 282 MB** of PDFs — up to **2,105 pages/s** at
the 128 GB setting.

**Linux x86-64** (same code, taskset 20 cores): legacy validation on the
Apache POI corpora — 360 `.xls` / 115 `.ppt` converted, rejections by
design only (encrypted, corrupt, foreign payloads); 600 small docs → PDF
in 0.43 s (~1,400 files/s, ~2.5× faster than the Apple Silicon host on
this path).

Notes: threads stop helping once every big file has a subprocess slot (a
single 26.5 s / 20k-row ledger pins the wall clock); small-document
throughput saturates around 1,400 files/s. Reservations bound concurrency,
not exact bytes — expect ≤ ~15 % overshoot under adversarial load.

**Accurate mode** on the Apache POI corpora (Apple Silicon, 8 threads,
default settings):

| Run | Fast mode | Accurate mode |
|---|---|---|
| 147 `.ppt` → PDF (150 dpi) | 132 converted · 0.33 s · 0.84 GB RSS | 120 converted · 9.5 s · 2.6 GB RSS · 903 pages, 358 MB |
| 418 `.xls` → `.xlsx` | 407 converted · 24.3 s · 0.57 GB RSS | 391 converted · 1.4 s · 0.56 GB RSS (the default since: 409 converted, 18 of them salvaged) |
| 159 `.doc` → `.docx` | 153 converted · 0.19 s | 149 converted · 0.24 s |
| 147 `.ppt` → `.pptx` | 133 converted (11 salvaged) · 0.14 s | 122 converted · 0.17 s |

Rendering slides is the heavy step: memory per worker grows with the
square of `--pdf-dpi`, so lower `--nthread` along with a high resolution.

## License

Copyright 2026 Yifan Yang. Licensed under the **Apache License,
Version 2.0** — see [LICENSE](LICENSE).
