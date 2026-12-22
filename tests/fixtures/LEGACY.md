# Legacy-format fixtures

The files under `xls/`, `ppt/`, `doc/` and `damaged/` come from the **Apache
POI** test-data collection (`test-data/spreadsheet`, `test-data/slideshow`,
`test-data/document`) at
<https://github.com/apache/poi>, vendored unchanged. They are distributed
under the **Apache License, Version 2.0** (see the POI repository's LICENSE
and NOTICE files); POI's test data is Copyright The Apache Software
Foundation and contributors.

They are real legacy binaries produced by Excel, PowerPoint and Word (BIFF8
/ PowerPoint 97 / Word 97) and exercise what the readers must survive:
formulas, number formats, merged cells, hidden sheets, comments, data
validation, pictures, CJK text, speaker notes, and master text.

`wrapped/drawings.xls` (from the same collection) is an OOXML package
wrapped in a compound file under an `.xls` name — one of the shapes the POI
corpus has. It sits apart from `xls/` because the accurate `xls → xlsx`
target refuses it: it tests that `md --ir-mode` opens what a file holds,
not what its wrapper or its name says.
`doc/simple-table.doc`, `doc/seven-columns.doc`, `doc/nested-table.doc`
(POI's `innertable.doc`: a table in a cell), `doc/style-numbering.doc`
(`Bug52311.doc`: headings numbered through their styles) and
`doc/word95-tables.doc` (`word95err.doc`: a Word 95 file with four tables)
and `doc/comments.doc` (`MarkAuthorsTable.doc`: three comments) come from
`test-data/document`. `doc/wide-table.doc`
and `doc/merged-cells.doc` are synthetic: cases `d09_sections` and
`d06_table_merged` of `harness/gen_corpus.py`, invented text saved as Word
97-2003 by LibreOffice. The first has a table of eight columns, whose row
properties LibreOffice (as Word does) stores in the Data stream; the second
a band, a tall cell and a block of merged cells. The two decks
`WithMaster.ppt` and `headers_footers.ppt` from `test-data/slideshow`.
`ppt-tables/` holds two decks of `test-data/slideshow` with a table, apart
from `ppt/` because the tests there count its decks: `powerpoint-table.ppt`
(POI's `table_test.ppt`, six rows of three empty cells with their borders)
and `one-cell-table.ppt` (`bug57820-initTableNullRefrenceException.ppt`,
one cell with text).
`refused/word-refused.doc` (POI's `Bug51944.doc`, `test-data/document`) is
a Word file whose header the accurate engine refuses and the bundled one
reads: it tests the salvage, and its refusal in accurate mode and in a
strict run. It sits apart from `damaged/`, which a test walks for decks.
`damaged/` holds one fuzzer-minimized deck (`test-data/slideshow`) whose
compound file is corrupt: the default engine salvages it, the accurate-mode
engine refuses it.

The `.docx` files one directory up are synthetic (`scripts/gen_fixtures.sh`).
So is `ir/sample.docx`: `scripts/gen_ir_fixture.py` writes it from plain XML
strings, with nothing in it that came out of anyone's document. It carries the
shapes the common IR is tested on: a numbered heading with a bookmark and a
contents link to it, a footnote, two comments, a bullet list with a numbered
list inside it, a lettered list, a picture with a caption, a table whose header
is a band of merged cells over a row of column names, and a footer with a
page-number field. `ir/ledger.xlsx` comes from
`scripts/gen_xlsx_fixture.py`, written the same way: values through number
formats, formulas with and without a saved result, a comment, two
hyperlinks, gaps, a hidden column and sheet, an empty sheet, and 3,000 rows
so that more than one batch is written. `ir/deck.pptx` comes from
`scripts/gen_pptx_fixture.py`: a title slide whose bullets come from the
master's own style and that has speaker notes; a slide with two bullet
levels, a picture, a link to the web and one to another slide, and a table; a
hidden slide; and a slide with two boxes side by side, a box parked outside
the slide, a group whose children are written in a space twice the slide's,
and a chart. Its master carries the editor's prompts, which a show never
displays. The legacy decks under `ppt/` are read in `--ir-mode` too.

`xls-objects/` holds four workbooks of POI's `test-data/spreadsheet` under
names that say what they are there for (Sprints/S05):
`frozen-comments-link.xls` (`33082.xls`: 24 comments, a hyperlink, frozen
panes, rules over whole columns), `conditional-formats.xls` (`56482.xls`),
`autofilter.xls` (`SimpleWithAutofilter.xls`) and `excel95.xls`
(`testEXCEL_95.xls`, an Excel 95 workbook: the salvage path). They sit apart
from `xls/` so that the harness's real corpus, and the numbers of its
baseline, stay the same set of files.

`ppt-objects/` (Sprints/S07): `links.ppt` is POI's `WithLinks.ppt` (links
on text, in a list, on part of a sentence) and `chart.ppt` its
`bug61881.ppt` (a Microsoft Graph chart: two series over five categories).
`links-cjk.ppt` is synthetic, case `p14_links_cjk` of
`harness/gen_corpus.py` saved as PowerPoint 97-2003 by LibreOffice: a link
on CJK text, a link on four characters inside a CJK sentence, a link to
the second slide.

`xls-objects/scripts.xls` and `xls-objects/numbers-fit.xls` are synthetic
(cases `x13_scripts` and `x14_numbers_fit` of `harness/gen_corpus.py`,
saved as Excel 97-2003 by LibreOffice): six scripts in one sheet, and
amounts that fill their columns in Calibri and not in a wider font.
`xls-objects/cjk-font.xls` is case `x15_cjk_font`: a sheet set in 宋体 12
whose amounts fill their columns at that font's half-em digits.

`doc-cjk/cjk-font.doc` is synthetic (case `d20_cjk_font`): a document set
in 宋体 with a heading in 黑体 and a table. It sits apart from `doc/` so
that the harness's real corpus stays the same set of files.

`xls-rows/rows-fit.xlsx` and `rows-fit.xls` are case `x16_rows_fit` of the
harness (`harness/gen_corpus.py`): fourteen rows, each named in column A.
The `.xlsx` is as openpyxl writes it, with a height on three rows only;
the `.xls` is that file saved by LibreOffice, which states a height for
every row. Synthetic; the same files are the input of `problems/set02` A.

`doc-metrics/cambria.doc` is case `d01_paragraphs` of the harness: eight
paragraphs in Cambria 11, saved by LibreOffice. Synthetic. Word's own page
of it is `reference/office/d01_paragraphs.pdf`, and
`reference/metrics/office-widths.json` holds the advance widths of every
font the reference PDFs embed, as Office wrote them (thousandths of the
size, per character): where `accurate/metrics.rs` has Cambria's from.

`doc-cjk/latin-font-cjk-text.doc` is two paragraphs of English with
Chinese words, every run in Times New Roman for both scripts, saved by
LibreOffice. Synthetic: the smallest file that shows what `case02` and
`case03` of the real corpus showed (Sprints/S26).

`xls-overflow/overflow.xlsx` is made with openpyxl for Sprints/S48: five
sheets, each one column wide — a long English text alone, a long Chinese
text alone, a text with a cell to its right, a text with room inside the
used range (`Label`, the text, an empty cell, `end`), and a sheet that
prints its gridlines. The text is article 1 of the Universal Declaration
of Human Rights. No wrap, no heights: the smallest file that shows where
a text past the sheet's last column is cut.

`xls-formulas/no-cached-value.xlsx` is written by hand for Sprints/S48
(no generator: the parts are four short XML files): thirteen formulas
with no stored result — a sum with a number format, the four error values
a formula can give, a chain listed total first, two references to other
sheets, two formulas with a text result — and a sheet with two stored
results that differ from what the formulas give. A workbook written by a
program looks like this; Excel stores each result beside its formula.
