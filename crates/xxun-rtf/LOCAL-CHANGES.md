# Local changes to craft-rtf

> Since Sprints/S42 this crate is xxun's own, at `crates/xxun-rtf`, and no longer a copy
> under `vendor/`. Where it came from and at which commit: `UPSTREAM.md`. Every
> changed line: `OURS.diff`. Below: why, sprint by sprint, as written at the time.

storytold/craft-libs at `b436ae99` (the commit wordcraft pins),
`crates/rtf`, copied whole in Sprints/S40. `wordcraft-formats` calls it
for every RTF xxun reads. The sibling crates are upstream's at the same
commit. No upstream pull requests, by the owner's decision, so these
stay until upstream does the same. Every change is marked
`LOCAL CHANGE (xxun S40)`.

## Lists (`doc/styles.rs`, `para_props`)

- **A paragraph says which list it is in.** `ListInfo::list` was left 0
  ("not stated"), so consecutive items of different `\ls` were one list
  and a list resumed after a plain paragraph began again at 1. It is the
  `\ls` number now (when the file defines that list).
- **A level that shows nothing is no list.** `\levelnfc255` with an
  empty `\leveltext` is how LibreOffice writes the outline its headings
  sit in. Read as a list, every heading got a bullet and joined the list
  after it (`problems/defects-2026-12-03.md`, 2).

One upstream test's expectation changes with the first point
(`a_list_level_without_level_text_or_start_keeps_its_old_reading`:
`list: 1` where it had the default); marked there.

## Math (`doc/mathrtf.rs`, new; `doc/parse.rs`, `doc/text.rs`, `doc.rs`)

`\mmath` was read past and `\*\moMath` skipped as an unknown starred
destination: an equation vanished, and a display equation took its
paragraph with it (defect 1). RTF math is OMML in control words;
`mathrtf` turns a `\mmath` group back into OMML text, `craft-math`
(added as a dependency of the `doc` feature) reads it, and the flow gets
`Inline::Equation` — inline, or one per `oMath` of an `oMathPara`,
displayed. The fallback picture (`\mmathPict`) and formatting groups are
read past. Markup that gives no `oMath` keeps the characters of its runs
as text and is counted (`doc::take_math_not_read`, per thread).

Limits: the flow carries an equation as linear text, so what the linear
form does not hold is lost on the way to the document — seen: the
parentheses of `sin(θ)` written as a delimiter object; `\mnor` text is
set as math.

## Character spacing and scale (`doc/word.rs`)

`\expnd`, `\expndtw` and `\charscalex` were not read. They go into the
format's extra character properties (`spacing` in points, `scale` in
percent). A report converted from a PDF tightens about 2,500 runs by a
twip or two; without it lines wrapped that should not (defect 3: 18
pages to 16, Word 13).

## An empty paragraph's mark (`doc/reader.rs`, `end_para`) — S41

Marked `LOCAL CHANGE (xxun S41)`. An empty paragraph is as tall as its
mark, and the mark has the character formatting in effect at `\par`.
The reader gave the paragraph no mark formatting, so every empty
paragraph was the default size. The flow paragraph's `mark` now carries
the size and font, for an empty normal paragraph only. On the report
made from a PDF (defect 3), whose pages are spaced with empty paragraphs
of 1 pt to 24 pt, each page began about 10 pt low: 16 pages become 12,
page for page as Word's except that Word runs one section over.

## Tests

`doc/tests_xxun.rs` (four tests). The crate is a member of xxun's
workspace: `cargo test --release -p craft-rtf --features doc` — 175
tests, 171 of them upstream's.
