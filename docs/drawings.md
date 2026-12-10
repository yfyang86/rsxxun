# Drawings: `xxun pdf file.svg`

```sh
xxun pdf logo.svg -o out/                     # out/logo.pdf
xxun pdf chart.svg figure.svgz -o out/        # several, compressed ones too
xxun pdf --input-file drawings.txt -o out/    # a list, one path a line
xxun pdf report.svg -o out/ --outside-pictures
```

An SVG becomes **one PDF page of the drawing's size** (its `width` and
`height`, or its `viewBox`, in points). Shapes stay vectors, text stays
text you can select and search, a filter (a blur, a shadow) becomes a
picture at 144 dots an inch.

## What to know

**Give drawings by name.** `xxun pdf folder/` converts the documents in
a folder and does not pick up its SVGs: a folder of documents usually
holds icons nobody asked to convert. Name the files, or list them in an
`--input-file`.

**PDF only.** `docx`, `xlsx`, `pptx` and `md` skip an SVG and say that
`pdf` is its route.

**One drawing cannot take the run with it.** Each drawing is read in a
process of its own with a time limit of 20 seconds (set
`XXUN_VECTOR_SECONDS` to change it). A drawing that crashes the reader
— one whose clip paths or patterns refer to themselves — or one that
never ends fails with a reason, and the other files convert.

**Pictures outside the drawing's folder are not read**, unless you say
`--outside-pictures`. See below.

## Pictures a drawing names

A drawing can hold a picture inside itself (a `data:` URL) or name one
by path.

| The drawing names | Without the flag | With `--outside-pictures` |
|---|---|---|
| a picture inside itself | drawn | drawn |
| `photo.png`, `images/photo.png` (its own folder or below) | drawn | drawn |
| `../shared/logo.png`, `/home/me/logo.png` (anywhere else) | **left out**; the note counts it | drawn |
| `https://…` | never fetched | never fetched |

Why the default: a drawing is often someone else's file. One that names
`../../private/scan.png` would put that picture into the PDF you then
send on. When the drawings are your own and keep their pictures in a
shared folder, give the flag.

When a picture was left out, the file's note says so:

```
1 page, 100 x 100 pt, 1 picture(s) outside the drawing's folder not read (--outside-pictures to read them)
```

Notes are in `.timing.csv` in the output folder, one line a file.

## Fonts

- A font the drawing names and the machine has is used.
- One the machine lacks takes the stand-in the same name takes in a
  Word file (SimSun → a Song or Hei face that is installed, Arial →
  Liberation Sans, …), and the note says which:
  `fonts not found: MS Gothic (drawn in IPAGothic)`.
- `sans-serif`, `serif` and `monospace` point at the first installed of
  Arial / Liberation Sans / …, Times New Roman / Liberation Serif / …,
  Courier New / Liberation Mono / ….
- A character the chosen font lacks is drawn in a face of its script:
  kana in a Japanese face, Hangul in a Korean one, a Chinese character
  in a face of the language the drawing's text is in. A bitmap face
  (Unifont) is used only when no outline face has the character.

**One limit:** when a line mixes Latin and CJK and the CJK face has all
of its characters, the whole line is drawn in the CJK face, Latin
letters included. It reads correctly and looks uniform; it is not the
Latin font the drawing named.

## What is not kept or not done

- Animation and scripts: a PDF page is still.
- Text on a path, vertical text and SVG fonts are drawn as shapes: they
  look right and cannot be selected.
- EPS, AI, WMF and EMF files are not read; other tools convert those.
- SVG to Markdown, or an SVG taken apart into the IR.

## How it is measured

On the resvg test suite (1,817 files): 1,804 convert; likeness to the
reference pictures 98.05 with outside pictures allowed (the suite keeps
its pictures in a shared folder), 97.64 without, where the reference
renderer itself scores 98.44. `harness/svg/` holds the tools;
`Sprints/S34-svg-measure` and `S35-svg-pdf` hold the record.
