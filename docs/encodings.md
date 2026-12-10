# Old files and their code pages

Read this if a converted file shows rows of accented Latin letters where
Chinese, Japanese, Korean, Russian, Greek, Thai or another non-Western
text should be.

## The short answer

```sh
xxun pdf  old.doc -o out/ --codepage gbk        # Simplified Chinese
xxun docx old.doc -o out/ --codepage big5       # Traditional Chinese
xxun md   old.doc -o out/ --ir-mode --codepage shift_jis
xxun pdf  archive/ -o out/ --codepage 1251      # a whole folder of Russian files
```

`--codepage` says which code page to read text in **when the file itself
does not say**. It never changes text the file does label, so it is safe
to give for a whole folder.

## Why a file may not say

Before Unicode, Office stored text as one or two bytes per character, and
the same bytes mean different characters in different code pages. Most
old files say which one: each font names its character set, each run its
language. When they do not, the bytes meant "whatever this Windows is set
to" — the author's Windows, which is not in the file. Word on a Chinese
Windows shows such a file correctly; Word on a French one shows `ÖÐÎÄ`.

xxun cannot know either. So:

1. If you give `--codepage`, unlabelled text is read in that code page.
2. If you do not, xxun **guesses** from the bytes when there are enough of
   them (a dozen non-ASCII bytes or more), and reads the text as Western
   (Windows-1252) when there are not or when the guess is Western.
3. Either way the file's note says what happened.

## How to tell that a file needs it

**The note.** Every run writes `.timing.csv` in the output folder, one
line per file, and prints failures. A file with unlabelled text says one
of:

```
code page 936 (Simplified Chinese (GBK)) as asked, for 412 bytes the file does not label
code page 936 (Simplified Chinese (GBK)) guessed, for 412 bytes the file does not label; --codepage to say otherwise
```

A file that labels all of its text — nearly every file — says nothing
about code pages. A guess is a guess: check the output of a file whose
note says `guessed`, and give `--codepage` if it is wrong.

**The look of the output.** The same text read as Western:

| The text was | It comes out like | Give |
|---|---|---|
| Simplified Chinese `中文文档` | `ÖÐÎÄÎÄµµ` | `--codepage gbk` (936) |
| Traditional Chinese `中文文件` | `¤¤¤å¤å¥ó` | `--codepage big5` (950) |
| Japanese `日本語の文書` | `“ú–{Œê‚Ì•¶…‘` | `--codepage shift_jis` (932) |
| Korean `한국어 문서` | `ÇÑ±¹¾î ¹®¼­` | `--codepage euc-kr` (949) |
| Russian `Русский текст` | `Ðóññêèé òåêñò` | `--codepage 1251` |
| Greek `Ελληνικά` | `ÅëëçíéêÜ` | `--codepage 1253` |
| Czech `Příliš žluťoučký` | `Pøíliš žlu…ouèký` | `--codepage 1250` |
| Thai `ภาษาไทย` | `ÀÒÉÒä·Â` | `--codepage 874` |

Short text is where the guess gives up: a title of four characters is too
little to tell Chinese from accented French, and is read as Western.

## The names accepted

A number, bare or after `cp` or `windows-` (`936`, `cp936`,
`windows-1251`), or a name. Names are not case-sensitive.

| Code page | Script | Names |
|---|---|---|
| 936 | Simplified Chinese (GBK) | `gbk`, `gb2312`, `chinese`, `zh-cn` |
| 950 | Traditional Chinese (Big5) | `big5`, `zh-tw`, `zh-hk` |
| 932 | Japanese (Shift-JIS) | `shift_jis`, `shift-jis`, `sjis`, `japanese`, `ja` |
| 949 | Korean (UHC) | `euc-kr`, `uhc`, `korean`, `ko` |
| 1250 | Central European | |
| 1251 | Cyrillic | `cyrillic` |
| 1252 | Western European | `latin1`, `ansi`, `western` |
| 1253 | Greek | `greek` |
| 1254 | Turkish | `turkish` |
| 1255 | Hebrew | `hebrew` |
| 1256 | Arabic | `arabic` |
| 1257 | Baltic | `baltic` |
| 1258 | Vietnamese | `vietnamese` |
| 874 | Thai | `thai` |

`--codepage 1252` turns the guess off: unlabelled text is read as Western,
as xxun did before it guessed.

Anything else is refused before a file is read, with this list.

## What it applies to, and what it does not

| File | Does `--codepage` matter? |
|---|---|
| Word 6.0 and Word 95 `.doc` | **Yes.** The body is 8-bit text; fonts usually label it, and when they do not, this decides. |
| Word 97–2003 `.doc` | No. The format stores text as Unicode (or Western, by its own rule). |
| `.docx`, `.xlsx`, `.pptx` | No. They are Unicode. |
| Excel 97–2003 `.xls`, PowerPoint 97–2003 `.ppt` | No for cell and slide text (Unicode). |
| Excel 5.0/95 `.xls`, PowerPoint 95 `.ppt` | Not yet: these are read by the bundled engines, which take no hint. |
| RTF | No. An RTF file names its code page (`\ansicpg`) and each font its character set, and they are used. A file that names neither is read as Western. |
| Text, CSV | Not read by xxun. |

Limits to know:

- **`--fast-mode`** and the **default Markdown** (`md` without
  `--ir-mode`) use the bundled readers, which take no hint — and the
  default Markdown does not open Word 6.0/95 files at all. Use `docx`,
  `pdf` or `md --ir-mode` for such files.
- **A salvage** (a file the main engine refused, converted by a bundled
  one; the note says `salvaged`) did not use the hint and does not claim a
  code page.
- **One code page per run.** A folder that mixes unlabelled Chinese and
  unlabelled Russian needs two runs, or the guess.
- **Text the file labels wrongly** is read as labelled. xxun does not
  second-guess a file.
- **GB18030** four-byte characters are outside code page 936 and are not
  read from 8-bit text; files of that era did not hold them.

## How the code pages are checked

The decoders are held against Microsoft's own mapping tables
(`tests/fixtures/codepages/CP932.TXT`, `CP936`, `CP949`, `CP950`; 60,642
entries; `tests/codepages.rs`). One entry differs from the web's Big5 and
is read as Windows reads it.
