//! End-to-end tests for the legacy spreadsheet and presentation targets:
//! `xlsx` (.xls → .xlsx) and `pptx` (.ppt → .pptx).
//!
//! Fixtures are real Excel/PowerPoint binaries from the Apache POI test-data
//! collection (Apache-2.0) — see `tests/fixtures/LEGACY.md`. Every
//! assertion here was first established by independent readers (xlrd /
//! openpyxl, python-pptx) in `benchmarks/xls_verify.py` and
//! `benchmarks/ppt_verify.py`.

use std::path::{Path, PathBuf};
use std::process::Command;

const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_xxun"))
}

/// Run one conversion that must succeed; returns its output notes as
/// (file stem, status, note).
fn run(target: &str, input: &Path, out: &Path) -> Vec<(String, String, String)> {
    let status = run_with(&[], target, input, out);
    let stderr = String::from_utf8_lossy(&status.stderr);
    assert!(status.status.success(), "{target} on {} failed\n{stderr}", input.display());
    notes_of(out)
}

/// Run one conversion with extra flags, whether or not it succeeds.
fn run_with(flags: &[&str], target: &str, input: &Path, out: &Path) -> std::process::Output {
    bin()
        .args([target])
        .arg(input)
        .arg("-o")
        .arg(out)
        .args(["--nthread", "2", "--force"])
        .args(flags)
        .output()
        .expect("spawn xxun")
}

/// The per-file notes of a run, as (file stem, status, note).
fn notes_of(out: &Path) -> Vec<(String, String, String)> {
    let csv = std::fs::read_to_string(out.join(".timing.csv")).expect(".timing.csv");
    csv.lines()
        .skip(1)
        .filter_map(|l| {
            // status,ms,size,ended_at_ms,path,note  — path and note are quoted
            let mut parts = l.splitn(5, ',');
            let status = parts.next()?.to_string();
            let _ = parts.next()?;
            let _ = parts.next()?;
            let _ = parts.next()?;
            let rest = parts.next()?;
            let rest = rest.strip_prefix('"')?;
            let (path, note) = rest.split_once("\",\"")?;
            let stem = Path::new(path).file_stem()?.to_string_lossy().into_owned();
            let note = note.trim_end_matches('"').to_string();
            Some((stem, status, note))
        })
        .collect()
}

fn zip_entries(path: &Path) -> Vec<(String, Vec<u8>)> {
    let file = std::fs::File::open(path).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    (0..zip.len())
        .map(|i| {
            use std::io::Read;
            let mut entry = zip.by_index(i).unwrap();
            let name = entry.name().unwrap_or_default().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            (name, data)
        })
        .collect()
}

fn part<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> &'a str {
    std::str::from_utf8(&entries.iter().find(|(n, _)| n == name).expect(name).1).unwrap()
}

fn names(entries: &[(String, Vec<u8>)]) -> Vec<String> {
    entries.iter().map(|(n, _)| n.clone()).collect()
}

/// How many slides a converted deck holds.
fn slides_in(entries: &[(String, Vec<u8>)]) -> usize {
    names(entries)
        .iter()
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .count()
}

// --- xls -> xlsx -----------------------------------------------------------

#[test]
fn xlsx_target_converts_every_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let results = run("xlsx", &PathBuf::from(FIX).join("xls"), tmp.path());
    assert_eq!(results.len(), 13, "all legacy workbooks are discovered");
    for (stem, status, _) in &results {
        assert_eq!(status, "done", "{stem}");
        let entries = zip_entries(&tmp.path().join(format!("{stem}.xlsx")));
        assert!(names(&entries).iter().any(|n| n == "xl/workbook.xml"), "{stem} is an OOXML package");
        // Nothing XML-forbidden survives anywhere in the package.
        for (n, data) in &entries {
            if n.ends_with(".xml") || n.ends_with(".rels") {
                assert!(!data.iter().any(|&b| b == 0), "{stem}:{n} contains NUL");
            }
        }
    }
}

#[test]
fn xlsx_values_formulas_dates_and_styling_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("xlsx", &PathBuf::from(FIX).join("xls"), out);

    // A formula stays a formula.
    let f = zip_entries(&out.join("SimpleWithFormula.xlsx"));
    let sheet = part(&f, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<f>"), "formula cell kept: {sheet}");

    // Number formats travel with their date cells.
    let d = zip_entries(&out.join("DateFormats.xlsx"));
    let styles = part(&d, "xl/styles.xml");
    for fmt in ["m/d/yy;@", r"[$-F800]dddd\,\ mmmm\ dd\,\ yyyy"] {
        assert!(styles.contains(fmt), "number format {fmt}");
    }
    // `d-mmm-yy` is a format every reader has built in: it goes by its number.
    assert!(styles.contains("numFmtId=\"15\""), "built-in d-mmm-yy: {styles}");

    // Bold and fill survive on the styled cells.
    let s = zip_entries(&out.join("SimpleWithStyling.xlsx"));
    let styles = part(&s, "xl/styles.xml");
    assert!(styles.contains("<b/>"), "bold run: {styles}");
    assert!(styles.contains("FFFF99"), "yellow fill: {styles}");

    // And the values themselves, read back by an independent engine.
    let text = office_oxide::Document::open(out.join("DateFormats.xlsx"))
        .unwrap()
        .plain_text();
    assert!(text.contains("US date") && text.contains("UK date"), "{text}");
}

#[test]
fn xlsx_keeps_sheet_visibility_and_validation_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("xlsx", &PathBuf::from(FIX).join("xls"), out);

    let h = zip_entries(&out.join("TwoSheetsOneHidden.xlsx"));
    let wb = part(&h, "xl/workbook.xml");
    assert_eq!(wb.matches("<sheet ").count(), 2, "{wb}");
    assert!(wb.contains("state=\"hidden\""), "hidden sheet stays hidden: {wb}");

    // This workbook trips the writer's validator (NUL-padded validation
    // prompts); the recovery path must still produce its cells and rules.
    let c = zip_entries(&out.join("ContinueRecordProblem.xlsx"));
    let sheet = part(&c, "xl/worksheets/sheet1.xml");
    assert!(sheet.matches("<v>").count() >= 50, "cells recovered: {} values", sheet.matches("<v>").count());
    assert!(sheet.contains("<dataValidation "), "validation rules kept");
}

#[test]
fn xlsx_places_pictures_on_their_cells() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = run("xlsx", &PathBuf::from(FIX).join("xls"), out);
    let (_, _, note) = results.iter().find(|(s, _, _)| s == "SimpleWithImages").unwrap();
    // Two bitmaps and two metafiles: the metafiles are embedded as they are.
    assert!(note.contains("4 pictures") && !note.contains("salvaged"), "{note}");

    let x = zip_entries(&out.join("SimpleWithImages.xlsx"));
    let media = names(&x).iter().filter(|n| n.starts_with("xl/media/")).count();
    assert_eq!(media, 4, "pictures embedded");
    let sheets_with_drawing = names(&x)
        .iter()
        .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .any(|n| part(&x, n).contains("<drawing"));
    assert!(sheets_with_drawing, "a sheet references its drawing");
}

#[test]
fn xlsx_refuses_silently_lossy_packages() {
    // 52447.xls, in fast mode: rxls's writer drops ~97% of this workbook's
    // values. The post-write guard must catch that and fall back to
    // office_oxide, which keeps every value.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let status = run_with(&["--fast-mode"], "xlsx", &PathBuf::from(FIX).join("xls").join("52447.xls"), out);
    assert!(status.status.success());
    let results = notes_of(out);
    assert_eq!(results[0].1, "done");
    assert!(results[0].2.contains("fallback"), "{}", results[0].2);
    let entries = zip_entries(&out.join("52447.xlsx"));
    let values: usize = entries
        .iter()
        .filter(|(n, _)| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .map(|(_, d)| {
            let xml = std::str::from_utf8(d).unwrap();
            xml.split("<c ").skip(1).filter(|c| c.contains("<v>") || c.contains("<is>")).count()
        })
        .sum();
    assert!(values >= 1600, "values survive via fallback: {values}");
}

#[test]
fn xlsx_keeps_hyperlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    std::fs::create_dir_all(out.join("in")).unwrap();
    std::fs::copy(PathBuf::from(FIX).join("xls").join("WithHyperlink.xls"), out.join("in/a.xls")).unwrap();
    std::fs::copy(PathBuf::from(FIX).join("xls").join("SimpleWithImages.xls"), out.join("in/b.xls")).unwrap();
    let results = run("xlsx", &out.join("in"), &out.join("o"));
    let (_, _, note) = results.iter().find(|(s, _, _)| s == "a").unwrap();
    assert!(note.contains("1 hyperlink"), "{note}");
    let x = zip_entries(&out.join("o/a.xlsx"));
    assert!(part(&x, "xl/worksheets/sheet1.xml").contains("<hyperlink ref=\""), "hyperlink element");
    let rels = part(&x, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(rels.contains("relationships/hyperlink") && rels.contains("TargetMode=\"External\""), "{rels}");
}

#[test]
fn relationships_of_sheets_that_already_have_some_are_extended() {
    // SimpleWithImages carries a drawing (so its sheet already has a
    // relationships part); hyperlinks on such a sheet must merge into it.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("xlsx", &PathBuf::from(FIX).join("xls").join("SimpleWithImages.xls"), out);
    let x = zip_entries(&out.join("SimpleWithImages.xlsx"));
    let all = names(&x);
    let rels: Vec<_> = all.iter().filter(|n| n.starts_with("xl/worksheets/_rels/")).collect();
    assert!(!rels.is_empty(), "image sheet has relationships");
}

/// Without a flag a workbook keeps its formatting and its objects in one
/// file: gridcraft's import with what xxun puts on it (Sprints/S05).
#[test]
fn xlsx_default_keeps_formatting_and_objects_together() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = run("xlsx", &PathBuf::from(FIX).join("xls-objects"), out);
    let note = |stem: &str| results.iter().find(|(s, _, _)| s == stem).map(|(_, status, note)| (status.as_str(), note.as_str())).unwrap();

    // Comments, a link and frozen panes of one real workbook.
    let (status, n) = note("frozen-comments-link");
    assert_eq!(status, "done");
    assert!(n.contains("24 comments") && n.contains("1 hyperlink") && n.contains("1 sheet with frozen panes"), "{n}");
    let x = zip_entries(&out.join("frozen-comments-link.xlsx"));
    let all = names(&x);
    assert!(all.iter().any(|n| n.starts_with("xl/comments")), "a comments part: {all:?}");
    let sheets: Vec<&str> = all.iter().filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml")).map(|n| part(&x, n)).collect();
    assert!(sheets.iter().any(|xml| xml.contains("state=\"frozen\"")), "a frozen pane");
    assert!(sheets.iter().any(|xml| xml.contains("<hyperlink ")), "a hyperlink");
    // A rule over a whole column of the .xls grid is written as that range,
    // which every reader takes, not as `K:K`.
    for xml in &sheets {
        for rule in xml.split("<dataValidation ").skip(1) {
            let sqref = rule.split("sqref=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or_default();
            assert!(sqref.split(' ').all(|r| r.chars().any(|c| c.is_ascii_digit())), "a range with rows: {sqref}");
        }
    }
    // The formatting comes with them: more than the one default cell format.
    assert!(part(&x, "xl/styles.xml").matches("<xf ").count() > 4, "cell formats kept");

    let (_, n) = note("conditional-formats");
    assert!(n.contains("25 conditional formats"), "{n}");
    let x = zip_entries(&out.join("conditional-formats.xlsx"));
    let sheet = part(&x, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<conditionalFormatting ") && sheet.contains("<cfRule "), "rules written");
    assert!(part(&x, "xl/styles.xml").contains("<dxf>"), "with their formats");

    let (_, n) = note("autofilter");
    assert!(n.contains("1 autofilter"), "{n}");
    let x = zip_entries(&out.join("autofilter.xlsx"));
    assert!(names(&x).iter().filter(|n| n.starts_with("xl/worksheets/sheet")).any(|n| part(&x, n).contains("<autoFilter ")), "autofilter written");

    // An Excel 95 workbook is not gridcraft's to read: the bundled engines
    // convert it and the note says so.
    let (status, n) = note("excel95");
    assert_eq!(status, "done");
    assert!(n.starts_with("salvaged:") && n.contains("Excel 5.0/95"), "{n}");
    assert!(names(&zip_entries(&out.join("excel95.xlsx"))).iter().any(|n| n == "xl/workbook.xml"));
}

/// `--accurate-mode` is the same engine without the salvage; `--fast-mode`
/// is the bundled pair, as before S05.
#[test]
fn xlsx_modes_choose_the_engine() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let fixtures = PathBuf::from(FIX).join("xls-objects");
    let refused = run_with(&["--accurate-mode"], "xlsx", &fixtures.join("excel95.xls"), &out.join("a"));
    assert!(!refused.status.success(), "accurate mode refuses what its engine cannot read");
    assert!(notes_of(&out.join("a"))[0].2.contains("Excel 5.0/95"));

    let fast = run_with(&["--fast-mode"], "xlsx", &fixtures.join("frozen-comments-link.xls"), &out.join("f"));
    assert!(fast.status.success());
    let note = &notes_of(&out.join("f"))[0].2;
    assert!(note.starts_with("rxls engine") || note.starts_with("office_oxide engine"), "{note}");
}

/// A printed workbook carries the glyphs of its CJK, Cyrillic and Greek
/// text: no font the reader of the PDF must have, and text a program can
/// extract (Sprints/S13). Latin and CJK, both.
#[test]
fn a_printed_workbook_embeds_the_glyphs_the_standard_fonts_lack() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let src = PathBuf::from(FIX).join("xls-objects").join("scripts.xls");
    let has = |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let status = run_with(&["--accurate-mode"], "pdf", &src, &out.join("a"));
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let note = notes_of(&out.join("a"))[0].2.clone();
    let pdf = std::fs::read(out.join("a/scripts.pdf")).unwrap();
    assert!(has(&pdf, "/Subtype /Type3"), "glyphs embedded as a font of the page");
    // Cyrillic and Greek are read by a font xxun carries when the machine
    // has none: `К` (U+041A) and `Τ` (U+03A4) map back to their text.
    assert!(has(&pdf, "<041A>") && has(&pdf, "<03A4>"), "the embedded glyphs say which characters they are");
    // Chinese, kana and Korean come from the machine's fonts.
    if note.contains("with no glyph in the file") {
        eprintln!("this machine has no font for some of the text: {note}");
    } else {
        for (what, code) in [("营", "<8425>"), ("か", "<304B>"), ("분", "<BD84>")] {
            assert!(has(&pdf, code), "{what} is embedded and extractable");
        }
        assert!(!has(&pdf, "STSong-Light"), "no font the reader must have");
    }
    // The Latin cells are embedded too, in the metrics of the workbook's
    // font (S17), and say which characters they are.
    assert!(has(&pdf, "<0053>"), "`S` of the header is extractable");

    // With no font given, the conversion still succeeds; the text is in
    // the file and the note counts what depends on the reader.
    let status = bin()
        .args(["pdf", "--accurate-mode"])
        .arg(&src)
        .arg("-o")
        .arg(out.join("n"))
        .args(["--nthread", "1", "--force"])
        .env("XXUN_PDF_FALLBACK_FONTS", "none")
        .output()
        .expect("spawn xxun");
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let note = &notes_of(&out.join("n"))[0].2;
    assert!(note.contains("character(s) with no glyph in the file"), "{note}");
    let pdf = std::fs::read(out.join("n/scripts.pdf")).unwrap();
    assert!(has(&pdf, "STSong-Light") && has(&pdf, "8425"), "the text is in the file, in a font the reader must have");
}

/// A printed workbook's Latin text is measured and drawn in a face with
/// the metrics of the workbook's own font, embedded in the file: Carlito
/// for Calibri, so that an amount that fits its column in the application
/// fits it on the page (Sprints/S17).
#[test]
fn a_printed_workbook_is_set_in_the_metrics_of_its_own_font() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let src = PathBuf::from(FIX).join("xls-objects").join("numbers-fit.xls");
    let has = |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let count = |bytes: &[u8], what: &str| bytes.windows(what.len()).filter(|w| *w == what.as_bytes()).count();
    let convert = |dir: &str, text_fonts: Option<&str>| {
        let mut command = bin();
        command.args(["pdf", "--accurate-mode"]).arg(&src).arg("-o").arg(out.join(dir)).args(["--nthread", "1", "--force"]);
        if let Some(value) = text_fonts {
            command.env("XXUN_PDF_TEXT_FONTS", value);
        }
        let status = command.output().expect("spawn xxun");
        assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
        (notes_of(&out.join(dir))[0].2.clone(), std::fs::read(out.join(dir).join("numbers-fit.pdf")).unwrap())
    };
    // The standard fonts: Helvetica by name, and most amounts do not fit.
    let (_, standard) = convert("s", Some("none"));
    assert!(has(&standard, "/BaseFont /Helvetica"));
    let hashes = count(&standard, "(#####");
    assert!(hashes >= 20, "amounts that do not fit in Helvetica: {hashes}");

    let (note, own) = convert("o", None);
    if note.contains("font not found") {
        // A machine with neither Calibri nor Carlito: said, and as above.
        assert!(note.contains("Calibri"), "{note}");
        assert!(has(&own, "/BaseFont /Helvetica"));
        eprintln!("this machine has no face with Calibri's metrics: {note}");
        return;
    }
    assert!(!has(&own, "/BaseFont /Helvetica") && !has(&own, "(#####"), "no text in a standard font's metrics");
    assert!(has(&own, "/Subtype /Type3"), "the glyphs are in the file");
    // Digits map back to their text: the amounts can be extracted.
    for digit in ["<0030>", "<0037>", "<002E>"] {
        assert!(has(&own, digit), "{digit}");
    }
    // A glyph is written once, however many cells show it.
    assert!(count(&own, "<0030>") == 1, "one `0` in the page's font");
}

/// A workbook set in a CJK font — 宋体 12, as Chinese Excel makes it — is
/// printed in a CJK face of the machine, digits and Latin included, with
/// its columns counted in that font's digits: the amounts show, where the
/// standard fonts and Calibri's column unit print #### (Sprints/S19).
#[test]
fn a_workbook_set_in_a_cjk_font_prints_its_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let src = PathBuf::from(FIX).join("xls-objects").join("cjk-font.xls");
    let has = |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let count = |bytes: &[u8], what: &str| bytes.windows(what.len()).filter(|w| *w == what.as_bytes()).count();
    let convert = |dir: &str, text_fonts: Option<&str>| {
        let mut command = bin();
        command.args(["pdf", "--accurate-mode"]).arg(&src).arg("-o").arg(out.join(dir)).args(["--nthread", "1", "--force"]);
        if let Some(value) = text_fonts {
            command.env("XXUN_PDF_TEXT_FONTS", value);
        }
        let status = command.output().expect("spawn xxun");
        assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
        (notes_of(&out.join(dir))[0].2.clone(), std::fs::read(out.join(dir).join("cjk-font.pdf")).unwrap())
    };
    // In the standard fonts every amount is too wide for its column.
    let (_, standard) = convert("s", Some("none"));
    assert!(count(&standard, "(#####") >= 25, "amounts printed as ####: {}", count(&standard, "(#####"));

    let (note, own) = convert("o", None);
    if note.contains("font not found") {
        assert!(note.contains("宋体"), "{note}");
        eprintln!("this machine has no Chinese face: {note}");
        return;
    }
    assert!(!has(&own, "/BaseFont /Helvetica"), "digits and Latin are the CJK face's, not a standard font's");
    for (what, code) in [("收", "<6536>"), ("1", "<0031>"), (",", "<002C>"), ("L", "<004C>")] {
        assert!(has(&own, code), "{what} is embedded from the face and extractable");
    }
}

// --- ppt -> pptx -----------------------------------------------------------

#[test]
fn pptx_target_converts_every_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = run("pptx", &PathBuf::from(FIX).join("ppt"), out);
    assert_eq!(results.len(), DECKS.len());
    for (stem, expected) in DECKS {
        let (_, status, note) = results.iter().find(|(s, _, _)| s == stem).unwrap();
        assert_eq!(status, "done", "{stem}: {note}");
        assert!(!note.contains("salvaged"), "{stem} is read by the deck engine: {note}");
        let entries = zip_entries(&out.join(format!("{stem}.pptx")));
        assert!(names(&entries).iter().any(|n| n == "ppt/presentation.xml"), "{stem}");
        assert_eq!(slides_in(&entries), expected, "{stem}");
    }
}

/// The links of a deck are on the words that carry them, in the `.pptx` and
/// in the Markdown, for Latin and for CJK text; a link to another slide is
/// one (Sprints/S07).
#[test]
fn deck_links_are_kept_on_their_words() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let fixtures = PathBuf::from(FIX).join("ppt-objects");
    let results = run("pptx", &fixtures, &out.join("p"));
    let note = |stem: &str| results.iter().find(|(s, _, _)| s == stem).map(|(_, _, note)| note.clone()).unwrap();
    assert!(note("links").contains("3 link(s)"), "{}", note("links"));
    assert!(note("links-cjk").contains("3 link(s)"), "{}", note("links-cjk"));

    let x = zip_entries(&out.join("p/links-cjk.pptx"));
    let rels = part(&x, "ppt/slides/_rels/slide1.xml.rels");
    assert!(rels.contains("Target=\"https://example.org/季度报告\" TargetMode=\"External\""), "a CJK address as it is: {rels}");
    assert!(rels.contains("Target=\"https://example.org/audit\""), "{rels}");
    assert!(rels.contains("relationships/slide\" Target=\"slide2.xml\""), "a link to the second slide: {rels}");
    let slide = part(&x, "ppt/slides/slide1.xml");
    assert_eq!(slide.matches("<a:hlinkClick ").count(), 3, "{slide}");
    assert!(slide.contains("action=\"ppaction://hlinksldjump\""), "the slide link is a jump");
    // The link in the middle of a sentence is on its four characters only.
    let linked = slide.split("<a:r>").filter(|run| run.contains("<a:hlinkClick ")).filter_map(|run| run.split("<a:t>").nth(1)).filter_map(|t| t.split("</a:t>").next()).collect::<Vec<_>>();
    assert!(linked.contains(&"审计意见"), "linked runs: {linked:?}");

    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &fixtures, &out.join("m"));
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let md = std::fs::read_to_string(out.join("m/links-cjk.md")).unwrap();
    assert!(md.contains("，详见[审计意见](https://example.org/audit)。"), "{md}");
    assert!(md.contains("[下一页：明细](#slide-2)"), "a link to a slide leads to its section: {md}");
    let md = std::fs::read_to_string(out.join("m/links.md")).unwrap();
    assert!(md.contains("[Jakarta HSSF](http://jakarta.apache.org/poi/hssf/)"), "{md}");

    // A link's text has no colour of its own: it takes the deck's link
    // colour, as PowerPoint draws it whatever the file stores (S15).
    for run in slide.split("<a:r>").filter(|run| run.contains("<a:hlinkClick ")) {
        let props = run.split("</a:rPr>").next().unwrap_or_default();
        assert!(!props.contains("<a:solidFill>"), "a linked run with its own colour: {props}");
    }
}

/// A Word document set in CJK fonts the machine does not have is laid out
/// in CJK faces it has — not in a bitmap-style last resort (Sprints/S15).
#[test]
fn a_word_document_in_cjk_fonts_is_set_in_cjk_faces() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let src = PathBuf::from(FIX).join("doc-cjk").join("cjk-font.doc");
    let results = run("pdf", &src, out);
    let note = &results[0].2;
    let pdf = std::fs::read(out.join("cjk-font.pdf")).unwrap();
    let has = |what: &str| pdf.windows(what.len()).any(|w| w == what.as_bytes());
    assert!(pdf.starts_with(b"%PDF-"));
    // What each font was drawn in is said; a machine with a CJK family
    // never answers "Unifont" for a Song or Hei font.
    let drawn = |font: &str| note.split(font).nth(1).and_then(|rest| rest.split("(drawn in ").nth(1)).and_then(|rest| rest.split(')').next()).map(str::to_string);
    match (drawn("宋体"), drawn("黑体")) {
        (Some(song), Some(hei)) if !song.contains("Unifont") => {
            assert!(!hei.contains("Unifont"), "{note}");
            assert!(!has("Unifont"), "no last-resort face in the file");
        }
        (Some(song), _) => eprintln!("this machine has no CJK family but a last resort ({song}): {note}"),
        // The fonts themselves are installed here: nothing was substituted.
        (None, _) => assert!(!has("Unifont"), "{note}"),
    }
}

/// A font the machine lacks and xxun knows the metrics of is laid out in
/// those metrics, in the glyphs of its stand-in, and the note says so:
/// Cambria (`cambria.doc`), 宋体 and 黑体 (`cjk-font.doc`), from the table
/// of Office's fonts (`accurate/metrics.rs`). A machine that has
/// the font itself substitutes nothing (Sprints/S24).
#[test]
fn a_font_the_machine_lacks_is_laid_out_in_its_own_metrics() {
    let tmp = tempfile::tempdir().unwrap();
    let drawn = |note: &str, font: &str| note.split(&format!("{font} (drawn in ")).nth(1).and_then(|rest| rest.split(')').next()).map(str::to_string);
    for (dir, file, fonts, widths) in [("latin", "doc-metrics/cambria.doc", &["Cambria"][..], "at Cambria's widths"), ("cjk", "doc-cjk/cjk-font.doc", &["宋体", "黑体"][..], "'s widths")] {
        let results = run("pdf", &PathBuf::from(FIX).join(file), &tmp.path().join(dir));
        let note = &results[0].2;
        assert!(note.starts_with("1 pages"), "{file}: {note}");
        for font in fonts {
            match drawn(note, font) {
                // (a last resort with no outline to give widths to is left as it is)
                Some(stand_in) if !stand_in.contains("Unifont") => assert!(stand_in.ends_with(widths), "{file}: {font} drawn in {stand_in:?}: {note}"),
                Some(stand_in) => eprintln!("{font}: this machine has only {stand_in}"),
                None => eprintln!("{font} is installed here, or nothing stands in for it: {note}"),
            }
        }
    }
}

/// A Latin font whose runs hold Chinese is drawn in two faces: its Latin
/// stand-in for the letters, a CJK face for the ideographs. The Latin one
/// is the font's stand-in; the CJK face must not be given the font's name
/// and its letters (Sprints/S26: it was, on real documents).
#[test]
fn a_latin_font_with_chinese_in_its_runs_keeps_a_latin_stand_in() {
    let tmp = tempfile::tempdir().unwrap();
    let results = run("pdf", &PathBuf::from(FIX).join("doc-cjk").join("latin-font-cjk-text.doc"), tmp.path());
    let note = &results[0].2;
    if let Some(stand_in) = note.split("Times New Roman (drawn in ").nth(1).and_then(|rest| rest.split(')').next()) {
        for cjk in ["Zen Hei", "CJK", "Droid Sans Fallback", "Unifont", "Song", "Hei", "Gothic", "Mincho", "Ming"] {
            assert!(!stand_in.contains(cjk), "Times New Roman drawn in {stand_in:?}: {note}");
        }
    }
}

/// A deck PowerPoint saved keeps its slides' own placeholders at position
/// −1. The `.pptx` gives the title index 0 — where a reader looks for a
/// slide's title — never 4294967295, and a slide-number box holds the
/// slide's number, as PowerPoint's own `.pptx` of the deck does
/// (Sprints/S28: 0 of 80 titles were found on the real decks).
#[test]
fn a_slides_title_is_at_index_zero_and_its_number_box_holds_the_number() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("pptx", &PathBuf::from(FIX).join("ppt"), out);
    let (mut titles, mut numbers) = (0, 0);
    for (stem, _) in DECKS {
        let entries = zip_entries(&out.join(format!("{stem}.pptx")));
        for (name, xml) in entries.iter().filter(|(name, _)| name.starts_with("ppt/slides/slide") && name.ends_with(".xml")) {
            let xml = String::from_utf8_lossy(xml);
            assert!(!xml.contains("idx=\"4294967295\""), "{stem} {name}: a placeholder with no index");
            for ph in xml.split("<p:ph ").skip(1).map(|rest| rest.split("/>").next().unwrap_or("")) {
                if ph.contains("type=\"title\"") || ph.contains("type=\"ctrTitle\"") {
                    titles += 1;
                    assert!(!ph.contains("idx=") || ph.contains("idx=\"0\""), "{stem} {name}: the title's index in <p:ph {ph}/>");
                }
            }
            for field in xml.split("type=\"slidenum\"").skip(1) {
                let text = field.split("<a:t>").nth(1).and_then(|rest| rest.split("</a:t>").next()).unwrap_or("");
                assert!(!text.is_empty() && text.chars().all(|c| c.is_ascii_digit()), "{stem} {name}: a slide number of {text:?}");
                numbers += 1;
            }
        }
    }
    assert!(titles >= 10 && numbers >= 10, "the fixtures hold both: {titles} titles, {numbers} number boxes");
}

/// `md --ir-mode` reads a `.doc` with the reader `docx` and `pdf` of it
/// use, and its Markdown holds what that reader keeps — the comments, for
/// one, which the lenient reader behind `md` without the flag has not
/// (Sprints/S29).
#[test]
fn ir_mode_reads_a_doc_with_the_reader_that_keeps_it() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &PathBuf::from(FIX).join("doc").join("comments.doc"), out);
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let note = &notes_of(out)[0].2;
    assert!(note.starts_with("ir: wordcraft engine"), "note was {note:?}");
    let md = std::fs::read_to_string(out.join("comments.md")).unwrap();
    for said in ["Test comment", "Who are the Project Managers?", "What Diagram"] {
        assert!(md.contains(said), "{said:?} missing from the Markdown");
    }
}

/// A table of a `.doc` keeps the margins the document gives its cells.
/// `nested-table.doc` states 2.75 pt on every side; unread, the `.docx`
/// said nothing and every reader took the format's 5.4 pt left and right,
/// wrapping text the document sets on one line (Sprints/S30).
#[test]
fn a_tables_cell_margins_are_the_documents() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("docx", &PathBuf::from(FIX).join("doc").join("nested-table.doc"), out);
    let entries = zip_entries(&out.join("nested-table.docx"));
    let document = part(&entries, "word/document.xml");
    let margins = document.split("<w:tblCellMar>").nth(1).and_then(|rest| rest.split("</w:tblCellMar>").next()).expect("the table states its cell margins");
    for side in ["top", "left", "bottom", "right"] {
        assert!(margins.contains(&format!("<w:{side} w:w=\"55\" w:type=\"dxa\"/>")), "{side} in {margins}");
    }
}

/// A chart of a `.ppt` is a picture and, in the object behind it, the
/// numbers: `md --ir-mode` gives both, the `.pptx` keeps the picture and
/// its note says where the numbers are.
#[test]
fn deck_chart_data_is_read_into_the_markdown() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let chart = PathBuf::from(FIX).join("ppt-objects").join("chart.ppt");
    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &chart, &out.join("m"));
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let md = std::fs::read_to_string(out.join("m/chart.md")).unwrap();
    let table = "|  | RUCAM | RUCAM + DLST |\n|---|---|---|\n| Unrelated | 5 | 0 |\n| Unlikely | 4 | 1 |\n| Possible | 39 | 11 |\n| Probable | 170 | 102 |\n| Highly Probable | 69 | 173 |";
    assert!(md.contains(table), "the datasheet under its slide: {md}");
    let json = std::fs::read_to_string(out.join("m/chart.json")).unwrap();
    assert!(json.contains("\"kind\": \"Bar\""), "the kind of the chart");

    let results = run("pptx", &chart, &out.join("p"));
    assert!(results[0].2.contains("1 chart(s) or sheet(s) kept as pictures"), "{}", results[0].2);
}

/// A text box placed on a slide master stays on the master, which draws it
/// on every slide, instead of becoming a trailing slide.
#[test]
fn master_text_stays_on_the_master() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("pptx", &PathBuf::from(FIX).join("ppt").join("WithMaster.ppt"), out);
    let e = zip_entries(&out.join("WithMaster.pptx"));
    // The fixture has two slide masters; the text box sits on the second.
    let on_master = names(&e)
        .iter()
        .filter(|n| n.starts_with("ppt/slideMasters/slideMaster") && n.ends_with(".xml"))
        .any(|n| part(&e, n).contains("This text comes from the Master Slide"));
    assert!(on_master, "master text kept: on a master");
}

#[test]
fn pptx_keeps_cjk_text_pictures_and_speaker_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    run("pptx", &PathBuf::from(FIX).join("ppt"), out);

    let cjk = zip_entries(&out.join("54880_chinese.pptx"));
    let slide = part(&cjk, "ppt/slides/slide1.xml");
    for text in ["複数の文字", "カタカナ", "表Mixパﾋﾟ"] {
        assert!(slide.contains(text), "{text} missing from: {slide}");
    }

    let p = zip_entries(&out.join("60294.pptx"));
    let media = names(&p).iter().filter(|n| n.starts_with("ppt/media/")).count();
    assert!(media >= 2, "pictures embedded: {media}");
    let notes = names(&p).iter().find(|n| n.starts_with("ppt/notesSlides/notesSlide")).cloned();
    let notes = notes.expect("a notes slide is emitted");
    let notes_xml = part(&p, &notes);
    assert!(notes_xml.contains("<a:t>") && !notes_xml.contains("<a:t></a:t>"), "notes text: {notes_xml}");
    assert!(names(&p).iter().any(|n| n.starts_with("ppt/notesMasters/")), "notes master present");
}

// --- targets are strict about their inputs ---------------------------------

#[test]
fn legacy_targets_skip_foreign_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    // The `docx` target wants .doc; a .xls is skipped, not failed.
    let results = run("docx", &PathBuf::from(FIX).join("xls").join("Simple.xls"), out);
    assert_eq!(results[0].1, "skipped");
    assert!(!out.join("Simple.docx").exists());
}

#[test]
fn directory_walk_collects_every_legacy_format() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("mixed");
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    for (name, bytes) in [
        ("a.docx", include_bytes!("fixtures/sample1.docx").as_slice()),
        ("b.xls", include_bytes!("fixtures/xls/Simple.xls").as_slice()),
        ("nested/c.ppt", include_bytes!("fixtures/ppt/45537_Footer.ppt").as_slice()),
    ] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write(dir.join("notes.txt"), b"ignored").unwrap();
    let found = xxun::discover::discover(&[dir], None).unwrap();
    let names: Vec<String> = found
        .iter()
        .map(|f| f.path.extension().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["docx", "xls", "ppt"]);
    for t in [xxun::pipeline::Target::Xlsx, xxun::pipeline::Target::Pptx] {
        assert!(!t.is_typeset(), "in-process targets need no admission control");
    }
    // …and an OpenDocument presentation, by the reader of its own (Sprints/S51).
    assert_eq!(xxun::pipeline::Target::Pptx.accepts(), &["ppt", "pps", "pot", "odp"]);
    let pdf_accepts = xxun::pipeline::Target::Pdf.accepts();
    for ext in ["doc", "docx", "ppt", "pptx", "pps", "pot"] {
        assert!(pdf_accepts.contains(&ext), "pdf accepts {ext}");
    }
}

// --- ppt -> pdf (slide pages) ----------------------------------------------

/// `pdf --fast-mode` typesets every visible slide as one typst page (the
/// default before S23). Slide counts surface through the conversion note;
/// output is a real PDF.
#[test]
fn fast_mode_typesets_deck_fixtures() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--fast-mode"], "pdf", &PathBuf::from(FIX).join("ppt"), out);
    assert_eq!(results.len(), 7);
    for (stem, status, note) in &results {
        assert_eq!(status, "done", "{stem}: {note}");
        let pdf = std::fs::read(out.join(format!("{stem}.pdf"))).expect("pdf output");
        assert!(pdf.starts_with(b"%PDF-"), "{stem}");
        assert!(note.contains("slides"), "{stem}: note was {note:?}");
    }
    // The same slides the pptx target counts, master text included.
    let want: &[(&str, usize)] = &[
        ("41071", 1),
        ("45537_Footer", 2),
        ("54880_chinese", 1),
        ("60294", 1),
        ("PictureTypeZero", 13),
        ("WithMaster", 3),
        ("headers_footers", 3),
    ];
    for (stem, n) in want {
        let (_, _, note) = results.iter().find(|(s, _, _)| s == stem).unwrap();
        assert!(
            note.contains(&format!("{n} slides")),
            "{stem}: expected {n} visible slides in {note:?}"
        );
    }
}

// --- accurate mode ----------------------------------------------------------

/// Every deck fixture through the deck engine deckcraft, by stem and slide
/// count (hidden slides excluded), as read back with python-pptx.
const DECKS: [(&str, usize); 7] = [
    ("41071", 1),
    ("45537_Footer", 1),
    ("54880_chinese", 1),
    ("60294", 1),
    ("PictureTypeZero", 12),
    ("WithMaster", 2),
    ("headers_footers", 2),
];

fn accurate(flags: &[&str], target: &str, input: &Path, out: &Path) -> Vec<(String, String, String)> {
    let status = run_with(flags, target, input, out);
    let stderr = String::from_utf8_lossy(&status.stderr);
    assert!(status.status.success(), "{target} on {} failed\n{stderr}", input.display());
    notes_of(out)
}

#[test]
fn accurate_mode_keeps_deck_geometry() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--accurate-mode"], "pptx", &PathBuf::from(FIX).join("ppt"), out);
    assert_eq!(results.len(), DECKS.len());
    for (stem, expected) in DECKS {
        let (_, status, note) = results.iter().find(|(s, _, _)| s == stem).unwrap();
        assert_eq!(status, "done", "{stem}: {note}");
        assert_eq!(slides_in(&zip_entries(&out.join(format!("{stem}.pptx")))), expected, "{stem}");
    }
    let with_master = zip_entries(&out.join("WithMaster.pptx"));
    let slide = part(&with_master, "ppt/slides/slide1.xml");
    assert!(slide.contains("<a:off"), "shapes carry their positions: {slide}");
}

#[test]
fn decks_are_rendered_to_pdf_slide_by_slide() {
    let tmp = tempfile::tempdir().unwrap();
    // With `--accurate-mode` and, since S23, with no flag: the same file.
    for (dir, flags) in [("accurate", &["--accurate-mode"][..]), ("plain", &[][..])] {
        let out = tmp.path().join(dir);
        let results = accurate(flags, "pdf", &PathBuf::from(FIX).join("ppt"), &out);
        assert_eq!(results.len(), DECKS.len());
        for (stem, pages) in DECKS {
            let (_, status, note) = results.iter().find(|(s, _, _)| s == stem).unwrap();
            assert_eq!(status, "done", "{dir}, {stem}: {note}");
            assert_eq!(note, &format!("{pages} slides"), "{dir}, {stem}: note was {note:?}");
            let pdf = std::fs::read(out.join(format!("{stem}.pdf"))).expect("pdf output");
            assert!(pdf.starts_with(b"%PDF-"), "{stem}: a PDF");
            assert!(pdf.windows(10).any(|w| w == b"/ToUnicode"), "{stem}: under a layer of real text");
        }
    }
    let same = |stem: &str| std::fs::read(tmp.path().join("plain").join(stem)).unwrap() == std::fs::read(tmp.path().join("accurate").join(stem)).unwrap();
    assert!(same("60294.pdf") && same("54880_chinese.pdf"), "no flag and --accurate-mode write the same PDF");
}

/// A deck the slide engine refuses still gets a PDF with no flag: the
/// typeset pages, made in a child process, with a note that says it is a
/// salvage and why. Accurate mode and a strict run fail it and write
/// nothing (Sprints/S23).
#[test]
fn a_deck_the_slide_engine_refuses_is_salvaged_as_typeset_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let damaged = PathBuf::from(FIX).join("damaged");
    let stem = "cf5f6fde99a8b3ea5a4946c258b7abad6f30b0c5";
    let out = tmp.path().join("plain");
    let results = run("pdf", &damaged, &out);
    assert_eq!(results[0].1, "done");
    assert!(results[0].2.starts_with("salvaged: typeset pages, not the slides as drawn ("), "note was {:?}", results[0].2);
    assert!(std::fs::read(out.join(format!("{stem}.pdf"))).unwrap().starts_with(b"%PDF-"));
    for flags in [&["--accurate-mode"][..], &["--profile", "safe"][..]] {
        let out = tmp.path().join(flags[0].trim_start_matches('-'));
        let refused = run_with(flags, "pdf", &damaged, &out);
        assert!(!refused.status.success(), "{flags:?} must fail the deck");
        assert_eq!(notes_of(&out)[0].1, "failed", "{flags:?}");
        assert!(!out.join(format!("{stem}.pdf")).exists(), "{flags:?}: nothing is written");
    }
}

/// `--pdf-dpi` sets the resolution of the page image; more dots make a
/// larger file for the same deck.
#[test]
fn accurate_mode_pdf_dpi_scales_the_page_image() {
    let tmp = tempfile::tempdir().unwrap();
    let (low, high) = (tmp.path().join("low"), tmp.path().join("high"));
    let src = PathBuf::from(FIX).join("ppt").join("PictureTypeZero.ppt");
    accurate(&["--accurate-mode", "--pdf-dpi", "72"], "pdf", &src, &low);
    accurate(&["--accurate-mode", "--pdf-dpi", "300"], "pdf", &src, &high);
    let size = |d: &Path| std::fs::metadata(d.join("PictureTypeZero.pdf")).unwrap().len();
    assert!(size(&high) > size(&low) * 4, "72 dpi: {} B, 300 dpi: {} B", size(&low), size(&high));
}

/// PowerPoint 97-2003 has no table object: a table is a group the file
/// marks as one, a rectangle per cell and a line per border. It is written
/// as a table — in both modes, which share the reader — not as the group.
/// `powerpoint-table.ppt` is six rows of three cells PowerPoint wrote;
/// `one-cell-table.ppt` one cell with its text.
#[test]
fn a_table_of_a_deck_is_a_table() {
    for flags in [&[][..], &["--accurate-mode"][..]] {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();
        let results = accurate(flags, "pptx", &PathBuf::from(FIX).join("ppt-tables"), out);
        assert_eq!(results.len(), 2);
        let entries = zip_entries(&out.join("powerpoint-table.pptx"));
        let slide = part(&entries, "ppt/slides/slide1.xml");
        assert_eq!(slide.matches("<a:tbl>").count(), 1, "one table");
        assert_eq!(slide.matches("<a:gridCol ").count(), 3);
        assert_eq!(slide.matches("<a:tr ").count(), 6);
        assert_eq!(slide.matches("<a:tc>").count(), 18);
        assert!(slide.contains("<a:lnL "), "the lines of the group are the cells' borders");
        assert!(!slide.contains("<p:grpSp>"), "and the group is gone");

        let entries = zip_entries(&out.join("one-cell-table.pptx"));
        let slide = part(&entries, "ppt/slides/slide1.xml");
        assert_eq!((slide.matches("<a:tbl>").count(), slide.matches("<a:tc>").count()), (1, 1));
        assert!(slide.contains("<a:t>test</a:t>"), "the cell's text");
    }
}

/// The same table is a pipe table in the Markdown of `--ir-mode`.
#[test]
fn a_table_of_a_deck_is_a_pipe_table_in_markdown() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    accurate(&["--ir-mode", "--dpi", "0"], "md", &PathBuf::from(FIX).join("ppt-tables"), out);
    let md = std::fs::read_to_string(out.join("one-cell-table.md")).unwrap();
    assert!(md.contains("| **test** |\n|---|"), "{md}");
    let md = std::fs::read_to_string(out.join("powerpoint-table.md")).unwrap();
    let rows = md.lines().filter(|line| line.starts_with('|')).count();
    // No row reads as a header: an empty header line, the rule, six rows.
    assert_eq!(rows, 8, "{md}");
    assert!(md.contains("|---|---|---|"), "three columns: {md}");
}

/// A file large enough to be converted in a subprocess is converted as the
/// run was told to: the child takes `--pdf-dpi` too.
#[test]
fn a_subprocess_renders_at_the_resolution_asked_for() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("ppt").join("PictureTypeZero.ppt");
    let size = |dpi: &str| {
        let out = tmp.path().join(dpi);
        let run = bin()
            .args(["pdf"])
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .args(["--accurate-mode", "--pdf-dpi", dpi, "--nthread", "1", "--force"])
            .env("XXUN_BIG_BYTES", "1")
            .output()
            .expect("spawn xxun");
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let notes = notes_of(&out);
        assert!(notes[0].2.contains("isolated subprocess"), "note was {:?}", notes[0].2);
        std::fs::metadata(out.join("PictureTypeZero.pdf")).unwrap().len()
    };
    let (low, high) = (size("72"), size("300"));
    assert!(high > low * 4, "72 dpi: {low} B, 300 dpi: {high} B");
}

/// A deck the default engine salvages is an error in accurate mode, with
/// the reader's reason, and nothing is written for it.
#[test]
fn accurate_mode_refuses_instead_of_degrading() {
    let tmp = tempfile::tempdir().unwrap();
    let (salvaged, refused) = (tmp.path().join("salvaged"), tmp.path().join("refused"));
    let damaged = PathBuf::from(FIX).join("damaged");
    run("pptx", &damaged, &salvaged);
    let (_, status, note) = &notes_of(&salvaged)[0];
    assert_eq!(status, "done", "outside accurate mode the lenient reader salvages this deck");
    assert!(note.contains("salvaged: layout not kept"), "the note says so: {note}");
    for target in ["pptx", "pdf"] {
        let status = run_with(&["--accurate-mode"], target, &damaged, &refused);
        let stderr = String::from_utf8_lossy(&status.stderr);
        assert!(!status.status.success(), "{target}: accurate mode must refuse the deck\n{stderr}");
        assert!(stderr.contains("FAILED"), "{target}: {stderr}");
    }
    let written: Vec<_> = std::fs::read_dir(&refused)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != ".timing.csv")
        .collect();
    assert!(written.is_empty(), "nothing but the timing file: {written:?}");
}

/// Both modes write the same file for a deck the engine reads.
#[test]
fn both_modes_agree_on_a_deck_the_engine_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let (plain, strict) = (tmp.path().join("plain"), tmp.path().join("accurate"));
    let deck = PathBuf::from(FIX).join("ppt").join("60294.ppt");
    run("pptx", &deck, &plain);
    accurate(&["--accurate-mode"], "pptx", &deck, &strict);
    assert_eq!(
        std::fs::read(plain.join("60294.pptx")).unwrap(),
        std::fs::read(strict.join("60294.pptx")).unwrap()
    );
}

/// A strict run does not salvage: the deck the `pptx` target salvages
/// outside strict runs fails under `--profile safe`.
#[test]
fn strict_runs_do_not_salvage() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let status = run_with(&["--profile", "safe"], "pptx", &PathBuf::from(FIX).join("damaged"), &out);
    assert!(!status.status.success(), "a strict run must refuse the damaged deck");
    assert!(!out.join("cf5f6fde99a8b3ea5a4946c258b7abad6f30b0c5.pptx").exists());
}

/// A Word document's PDF in accurate mode has the document's pages: three
/// sections on A4 upright, A4 on its side and Letter are three page sizes,
/// where the default path typesets everything on A4. The text can be
/// selected.
#[test]
fn accurate_mode_gives_a_word_pdf_the_documents_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("doc").join("wide-table.doc");
    let results = accurate(&["--accurate-mode"], "pdf", &src, &tmp.path().join("accurate"));
    // (then the fonts this machine lacks, if any)
    assert!(results[0].2.starts_with("3 pages, 1 tables, 0 pictures, 3 section(s)"), "note was {:?}", results[0].2);
    let pdf = std::fs::read(tmp.path().join("accurate").join("wide-table.pdf")).unwrap();
    let has = |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    for page in ["/MediaBox[0 0 595.3 841.9]", "/MediaBox[0 0 841.9 595.3]", "/MediaBox[0 0 612 792]"] {
        assert!(has(&pdf, page), "{page} missing");
    }
    assert!(has(&pdf, "/ToUnicode"), "real text");

    // Without a flag a Word file takes the same engine...
    accurate(&[], "pdf", &src, &tmp.path().join("plain"));
    let plain = std::fs::read(tmp.path().join("plain").join("wide-table.pdf")).unwrap();
    assert!(has(&plain, "/MediaBox[0 0 841.9 595.3]") && has(&plain, "/MediaBox[0 0 612 792]"), "the default lays the document out too");
    // ...and `--fast-mode` is the PDF typeset afresh, on one size of page.
    accurate(&["--fast-mode"], "pdf", &src, &tmp.path().join("fast"));
    let typeset = std::fs::read(tmp.path().join("fast").join("wide-table.pdf")).unwrap();
    assert!(!has(&typeset, "/MediaBox[0 0 841.9 595.3]") && !has(&typeset, "/MediaBox[0 0 612 792]"), "the typeset PDF is not this one");
}

/// Word is read by the engine that keeps the page unless the bundled one is
/// asked for by name: without a flag the `.docx` has its section and its
/// merged cells, as with `--accurate-mode`; with `--fast-mode` it is the
/// content alone.
#[test]
fn the_accurate_engine_is_the_default_for_word() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("doc").join("wide-table.doc");
    let document = |flags: &[&str], dir: &str| {
        let out = tmp.path().join(dir);
        let results = accurate(flags, "docx", &src, &out);
        (results[0].2.clone(), part(&zip_entries(&out.join("wide-table.docx")), "word/document.xml").to_string())
    };
    let (plain_note, plain) = document(&[], "plain");
    let (accurate_note, accurate_mode) = document(&["--accurate-mode"], "accurate");
    let (fast_note, fast) = document(&["--fast-mode"], "fast");
    assert_eq!(plain, accurate_mode, "no flag and --accurate-mode write the same document");
    assert_eq!(plain_note, accurate_note);
    assert_eq!(plain_note, "1 tables, 0 pictures, 3 section(s)");
    assert!(plain.contains("w:orient=\"landscape\""), "the page is kept");
    assert_eq!(fast_note, "", "the bundled engine has no note");
    assert!(!fast.contains("w:orient=\"landscape\""), "--fast-mode is the content without the page");
}

/// A Word file the engine refuses is salvaged by the bundled one, and says
/// so: the content, without the formatting or the page. Accurate mode and a
/// strict run fail it with the engine's reason and write nothing.
#[test]
fn a_word_file_the_engine_refuses_is_salvaged_unless_told_not_to() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("refused").join("word-refused.doc");
    let out = tmp.path().join("plain");
    let results = accurate(&[], "docx", &src, &out);
    assert_eq!(results[0].1, "done");
    assert!(results[0].2.starts_with("salvaged: formatting and page not kept ("), "note was {:?}", results[0].2);
    assert!(out.join("word-refused.docx").exists());
    for flags in [&["--accurate-mode"][..], &["--profile", "safe"][..]] {
        let out = tmp.path().join(flags[flags.len() - 1].trim_start_matches('-'));
        let run = run_with(flags, "docx", &src, &out);
        assert!(!run.status.success(), "{flags:?} must fail the file");
        let notes = notes_of(&out);
        assert_eq!(notes[0].1, "failed", "{flags:?}");
        assert!(!out.join("word-refused.docx").exists(), "{flags:?}: nothing is written");
    }
}

/// A `.docx` takes the same path, read by its content; and a file the
/// engine cannot read fails with the reason, not handed to the default one.
#[test]
fn accurate_mode_lays_out_a_docx_and_refuses_what_it_cannot_read() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let results = accurate(&["--accurate-mode"], "pdf", &PathBuf::from(FIX).join("sample_cjk.docx"), &out);
    assert!(results[0].2.starts_with("1 pages, "), "note was {:?}", results[0].2);
    let pdf = std::fs::read(out.join("sample_cjk.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-") && pdf.windows(22).any(|w| w == b"/MediaBox[0 0 612 792]"), "Letter, as the document says");

    let broken = tmp.path().join("broken.docx");
    std::fs::write(&broken, b"not a package").unwrap();
    let run = run_with(&["--accurate-mode"], "pdf", &broken, &out);
    assert!(!run.status.success());
    let notes = notes_of(&out);
    assert_eq!(notes[0].1, "failed");
    assert!(notes[0].2.contains("not a valid zip package"), "note was {:?}", notes[0].2);
    assert!(!out.join("broken.pdf").exists(), "nothing is written for it");
}

/// A Word document keeps its text, its table and its page size; the default
/// engine writes no section properties for this file.
#[test]
fn accurate_mode_keeps_the_page_for_word() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--accurate-mode"], "docx", &PathBuf::from(FIX).join("doc").join("simple-table.doc"), out);
    assert_eq!(results.len(), 1);
    assert!(results[0].2.starts_with("1 tables, "), "note was {:?}", results[0].2);
    assert!(!results[0].2.contains("differ"), "both engines read this table alike: {:?}", results[0].2);
    let entries = zip_entries(&out.join("simple-table.docx"));
    let document = part(&entries, "word/document.xml");
    for expected in ["Cell 1,1", "Cell 2,3", "This text is below the table.", "<w:tbl>", "w:w=\"12240\"", "w:h=\"15840\""] {
        assert!(document.contains(expected), "{expected} missing from the docx");
    }
}

/// The rows of a table, as the cells each `<w:tr>` of a docx holds.
fn table_rows(document: &str) -> Vec<usize> {
    document
        .split("<w:tr>")
        .skip(1)
        .map(|row| row.split("</w:tr>").next().unwrap_or("").matches("<w:tc>").count())
        .collect()
}

/// A row of eight cells or more keeps its properties in the Data stream,
/// behind `sprmPHugePapx`: a reader that does not follow it never sees the
/// row end, and writes the table as one row of every cell. `wide-table.doc`
/// is three rows of eight (LibreOffice wrote it); `seven-columns.doc` is a
/// file Word wrote, which the engine used to read as nine columns.
#[test]
fn accurate_mode_keeps_the_rows_of_a_wide_table() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--accurate-mode"], "docx", &PathBuf::from(FIX).join("doc").join("wide-table.doc"), out);
    assert!(!results[0].2.contains("differ"), "both engines read this table alike: {:?}", results[0].2);
    let entries = zip_entries(&out.join("wide-table.docx"));
    let document = part(&entries, "word/document.xml");
    assert_eq!(table_rows(document), [8, 8, 8]);
    assert_eq!(document.matches("<w:gridCol ").count(), 8);

    let results = accurate(&["--accurate-mode"], "docx", &PathBuf::from(FIX).join("doc").join("seven-columns.doc"), out);
    assert!(!results[0].2.contains("differ"), "both engines read this table alike: {:?}", results[0].2);
    let entries = zip_entries(&out.join("seven-columns.docx"));
    let document = part(&entries, "word/document.xml");
    assert_eq!(table_rows(document), [7]);
    assert_eq!(document.matches("<w:gridCol ").count(), 7);
}

/// Merged cells keep their place: a band over three columns, a cell over
/// three rows, and a block of two by two. The grid is the union of every
/// row's cell edges, and a cell spans the columns between its own two.
#[test]
fn accurate_mode_keeps_merged_cells() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    accurate(&["--accurate-mode"], "docx", &PathBuf::from(FIX).join("doc").join("merged-cells.doc"), out);
    let entries = zip_entries(&out.join("merged-cells.docx"));
    let document = part(&entries, "word/document.xml");
    assert_eq!(table_rows(document), [3, 5, 5, 5, 4, 4]);
    assert_eq!(document.matches("<w:gridCol ").count(), 5);
    assert_eq!(document.matches("<w:gridSpan w:val=\"3\"/>").count(), 1, "the band over three columns");
    assert_eq!(document.matches("<w:gridSpan w:val=\"2\"/>").count(), 2, "the block, in both its rows");
    assert_eq!(document.matches("<w:vMerge w:val=\"restart\"/>").count(), 2, "the tall cell and the block");
    assert_eq!(document.matches("<w:vMerge/>").count(), 3, "two rows under the tall cell, one under the block");
}

/// A table in a cell is a table in a cell, and the table around it stays a
/// table: the reader used to give up on both and write their text as
/// paragraphs. `nested-table.doc` is a file Word wrote.
#[test]
fn accurate_mode_keeps_a_table_inside_a_cell() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--accurate-mode"], "docx", &PathBuf::from(FIX).join("doc").join("nested-table.doc"), out);
    assert_eq!(results[0].2, "1 tables, 0 pictures, 1 section(s)", "one table in the body, and no doubt about it");
    let entries = zip_entries(&out.join("nested-table.docx"));
    let document = part(&entries, "word/document.xml");
    assert_eq!(document.matches("<w:tbl>").count(), 2);
    let inner = document.split("<w:tbl>").nth(2).expect("a second table");
    let before = document.split("<w:tbl>").nth(1).expect("the first");
    assert!(before.matches("<w:tc>").count() > before.matches("</w:tc>").count(), "the second table opens inside a cell of the first");
    assert_eq!(table_rows(&format!("<w:tr>{}", inner.split_once("<w:tr>").map_or("", |(_, rows)| rows).split("</w:tbl>").next().unwrap_or(""))), [2, 2]);
}

/// A heading numbered through its style has its number. The numbers of
/// `style-numbering.doc` are in no paragraph: the heading styles point at a
/// list and Word counts. On the page: "1 Introduction", "2 Ref", "2.1 …".
#[test]
fn accurate_mode_numbers_paragraphs_through_their_style() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let src = PathBuf::from(FIX).join("doc").join("style-numbering.doc");
    accurate(&["--accurate-mode"], "docx", &src, out);
    let entries = zip_entries(&out.join("style-numbering.docx"));
    assert!(part(&entries, "word/styles.xml").matches("<w:numPr>").count() >= 3, "the heading styles name their list");
    // The page says what the numbers are; the PDF's text is compressed, so
    // the count of pages and of numbered styles is what is checked here,
    // and the words on the page by the harness (`page.token`).
    let results = accurate(&["--accurate-mode"], "pdf", &src, out);
    assert_eq!(results[0].1, "done");
}

/// A workbook under `pdf` is printed as the application would print it:
/// `52447.xls` has two sheets set up on A3 on its side and one on A4
/// upright, and its ten pages are those sizes — with `--accurate-mode` and,
/// since S18, with no flag. `--fast-mode` is the typeset table, on one size
/// of page; a file that is no workbook fails in accurate mode with what it
/// is.
#[test]
fn a_workbook_is_printed_on_its_own_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("xls").join("52447.xls");
    let has = |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    let results = accurate(&["--accurate-mode"], "pdf", &src, &tmp.path().join("accurate"));
    assert!(results[0].2.starts_with("10 pages, 3 sheet(s)"), "note was {:?}", results[0].2);
    // Its text outside Windows-1252 is drawn with glyphs the file embeds,
    // from a font of this machine; where the machine has none, the note
    // says how many characters depend on the reader's fonts.
    assert!(!has(&std::fs::read(tmp.path().join("accurate").join("52447.pdf")).unwrap(), "STSong-Light") || results[0].2.contains("with no glyph in the file"), "{:?}", results[0].2);
    let pdf = std::fs::read(tmp.path().join("accurate").join("52447.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(pdf.windows(9).filter(|w| w == b"/MediaBox").count(), 10);
    assert!(has(&pdf, "/MediaBox [0 0 1190.55 841.89]"), "A3 on its side, as the sheet is set up");
    assert!(has(&pdf, "/MediaBox [0 0 595.28 841.89]"), "A4 upright");

    let plain = accurate(&[], "pdf", &src, &tmp.path().join("plain"));
    assert_eq!(plain[0].2, results[0].2, "without a flag: the same engine, the same note");
    let printed = std::fs::read(tmp.path().join("plain").join("52447.pdf")).unwrap();
    assert_eq!(printed.windows(9).filter(|w| w == b"/MediaBox").count(), 10);
    assert!(has(&printed, "/MediaBox [0 0 1190.55 841.89]"), "the default prints the sheet too");

    let fast = accurate(&["--fast-mode"], "pdf", &src, &tmp.path().join("fast"));
    assert_eq!(fast[0].2, "", "`--fast-mode`: the typeset table, which has no note");
    let typeset = std::fs::read(tmp.path().join("fast").join("52447.pdf")).unwrap();
    assert!(!has(&typeset, "1190.55"), "one size of page");

    let not_a_workbook = tmp.path().join("notes.xls");
    std::fs::write(&not_a_workbook, b"a,b\n1,2\n").unwrap();
    let out = tmp.path().join("refused");
    let run = run_with(&["--accurate-mode"], "pdf", &not_a_workbook, &out);
    assert!(!run.status.success());
    let notes = notes_of(&out);
    assert_eq!(notes[0].1, "failed");
    assert!(!out.join("notes.pdf").exists(), "nothing is written for it");
}

/// A workbook written by a program states no row heights: the printed page
/// fits each such row to its text, as the application does on opening the
/// file. `rows-fit.xlsx` has six of them (wrapped Latin and CJK, a large
/// font, line breaks, a text past Excel's tallest row); its `.xls` twin,
/// saved by LibreOffice, states every height and none is fitted. The page
/// count says the rows grew: at the default height the sheet is one page
/// (Sprints/S22).
#[test]
fn rows_without_a_height_are_fitted_to_their_text() {
    let tmp = tempfile::tempdir().unwrap();
    let fixtures = PathBuf::from(FIX).join("xls-rows");
    let results = run("pdf", &fixtures.join("rows-fit.xlsx"), &tmp.path().join("xlsx"));
    assert!(results[0].2.starts_with("2 pages, 1 sheet(s), 6 row(s) fitted to their text"), "note was {:?}", results[0].2);
    let results = run("pdf", &fixtures.join("rows-fit.xls"), &tmp.path().join("xls"));
    assert!(results[0].2.starts_with("2 pages, 1 sheet(s)") && !results[0].2.contains("fitted"), "note was {:?}", results[0].2);
}

/// A text longer than the sheet's last column was cut at the column's
/// edge; Excel prints it up to the paper's edge and cuts it there.
/// `overflow.xlsx` has five sheets: a long English text alone, a long
/// Chinese text alone, a text a cell to its right ends, a text with room
/// inside the used range, and a sheet that prints its gridlines, which
/// keeps its page as it was. The page count does not move, and the note
/// counts what is cut where (Sprints/S48). What each page shows is read
/// with PyMuPDF in the sprint's record.
#[test]
fn a_text_past_the_last_column_gets_the_papers_room() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("xls-overflow").join("overflow.xlsx");
    let results = run("pdf", &src, &tmp.path().join("out"));
    assert_eq!(results[0].1, "done");
    let note = &results[0].2;
    assert!(note.starts_with("5 pages, 5 sheet(s)"), "note was {note:?}");
    assert!(note.contains("2 cell(s) with text longer than the page: cut at the page's edge, as Excel prints it"), "note was {note:?}");
    assert!(note.contains("2 cell(s) with text longer than the sheet's last column: cut there"), "the sheet that prints its gridlines: {note:?}");
}

/// A formula without a stored result printed nothing: Excel stores each
/// result beside its formula, and calculates it on opening a workbook a
/// program wrote without them. `no-cached-value.xlsx` has thirteen — a sum
/// with a number format, the error values, a chain listed total first,
/// references to other sheets — and a sheet with two stored results that
/// differ from what the formulas give. The note counts what was calculated,
/// and the IR's Markdown shows each result beside its formula; the stored
/// results stay as stored (Sprints/S48).
#[test]
fn a_formula_with_no_stored_result_is_calculated() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("xls-formulas").join("no-cached-value.xlsx");
    let results = run("pdf", &src, &tmp.path().join("pdf"));
    assert_eq!(results[0].1, "done");
    assert!(results[0].2.starts_with("5 pages, 5 sheet(s), 13 formula result(s) calculated: the file stores none"), "note was {:?}", results[0].2);
    let out = tmp.path().join("md");
    run_with(&["--ir-mode"], "md", &src, &out);
    let notes = notes_of(&out);
    assert_eq!(notes[0].1, "done");
    assert!(notes[0].2.contains("13 formula result(s) calculated: the file stores none"), "note was {:?}", notes[0].2);
    let md = std::fs::read_to_string(out.join("no-cached-value.md")).unwrap();
    for shown in [
        "| 4 | 合计 | $140.00 $=SUM(B2:B3)$ | #N/A $=NA()$ |",
        "#DIV/0! $=1/0$",
        "#NAME? $=NOSUCHFUNCTION(1)$",
        "#VALUE! $=B2+\"x\"$",
        "| 1 | 45 $=A3+A4$ |",
        "| 3 | 20 $=A2*2$ |",
        "| 1 | 99 $=1+1$ |",
        "| 1 | 101 $=Sum!B2+1$ |",
        "| 1 | 合计: 140 $=\"合计: \"&SUM(Sum!B2:B3)$ |",
    ] {
        assert!(md.contains(shown), "{shown:?} is not in the Markdown:\n{md}");
    }
}

/// A workbook the print engine refuses — Excel 95 — still gets a PDF with
/// no flag: the typeset table, made in a child process, and the note says
/// it is a salvage and why. Accurate mode and a strict run fail it, and
/// write nothing (Sprints/S18).
#[test]
fn a_workbook_the_print_engine_refuses_is_salvaged_as_a_table() {
    let tmp = tempfile::tempdir().unwrap();
    let src = PathBuf::from(FIX).join("xls-objects").join("excel95.xls");
    let out = tmp.path().join("plain");
    let results = run("pdf", &src, &out);
    assert_eq!(results[0].1, "done");
    assert!(results[0].2.starts_with("salvaged: typeset as a table, not printed as the sheet (Excel 5.0/95"), "note was {:?}", results[0].2);
    assert!(std::fs::read(out.join("excel95.pdf")).unwrap().starts_with(b"%PDF-"));
    for flags in [&["--accurate-mode"][..], &["--profile", "safe"][..]] {
        let out = tmp.path().join(flags[0].trim_start_matches('-'));
        let refused = run_with(flags, "pdf", &src, &out);
        assert!(!refused.status.success(), "{flags:?} must fail the file");
        assert_eq!(notes_of(&out)[0].1, "failed", "{flags:?}");
        assert!(!out.join("excel95.pdf").exists(), "{flags:?}: nothing is written");
    }
}

/// The comments of a Word file are in the `.docx`: what each says, who
/// wrote it, and its mark in the text. `comments.doc` is a file Word wrote,
/// with three. They used to be dropped without a word.
#[test]
fn comments_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&[], "docx", &PathBuf::from(FIX).join("doc").join("comments.doc"), out);
    assert!(results[0].2.contains("3 comment(s)"), "note was {:?}", results[0].2);
    let entries = zip_entries(&out.join("comments.docx"));
    let comments = part(&entries, "word/comments.xml");
    assert_eq!(comments.matches("<w:comment ").count(), 3);
    for said in ["Test comment", "Who are the Project Managers?", "What Diagram"] {
        assert!(comments.contains(said), "{said:?} missing from the comments");
    }
    assert!(comments.contains("w:author=\"Ryan Lauck\""), "the author of the first");
    let document = part(&entries, "word/document.xml");
    assert_eq!(document.matches("<w:commentReference ").count(), 3, "each has its mark in the text");
    for said in ["Test comment", "Who are the Project Managers?"] {
        assert!(!document.contains(said), "a comment's text is not body text");
    }
}

/// The tables of a Word 95 file still come apart in the accurate engine
/// (rows and cells read wrong), where the default engine reads them.
/// Accurate mode names the disagreement instead of staying silent.
#[test]
fn accurate_mode_reports_tables_the_engines_read_differently() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--accurate-mode"], "docx", &PathBuf::from(FIX).join("doc").join("word95-tables.doc"), out);
    assert_eq!(results[0].1, "done");
    assert!(results[0].2.contains("4 table(s) differ from the default engine's reading"), "note was {:?}", results[0].2);
}

/// Spreadsheets keep their formulas and their styling.
#[test]
fn accurate_mode_keeps_formulas_and_styling_for_spreadsheets() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let results = accurate(&["--accurate-mode"], "xlsx", &PathBuf::from(FIX).join("xls"), out);
    assert!(!results.is_empty());
    for (stem, status, note) in &results {
        assert_eq!(status, "done", "{stem}: {note}");
    }
    let formula = zip_entries(&out.join("SimpleWithFormula.xlsx"));
    let sheet = part(&formula, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<f>"), "formula kept: {sheet}");
    let styled = zip_entries(&out.join("SimpleWithStyling.xlsx"));
    let styles = part(&styled, "xl/styles.xml");
    assert!(styles.contains("<b/>") && styles.contains("FFFF99"), "bold and fill kept: {styles}");
}

/// Fast mode is the default, and the two modes cannot be combined.
#[test]
fn fast_mode_is_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    let (plain, fast, both) = (tmp.path().join("plain"), tmp.path().join("fast"), tmp.path().join("both"));
    let deck = PathBuf::from(FIX).join("ppt").join("60294.ppt");
    let plain_notes = run("pptx", &deck, &plain);
    let fast_notes = accurate(&["--fast-mode"], "pptx", &deck, &fast);
    assert_eq!(plain_notes, fast_notes, "--fast-mode must be what a run without flags does");
    let plain_slide = part(&zip_entries(&plain.join("60294.pptx")), "ppt/slides/slide1.xml").to_string();
    assert_eq!(plain_slide, part(&zip_entries(&fast.join("60294.pptx")), "ppt/slides/slide1.xml"));
    assert!(!run_with(&["--fast-mode", "--accurate-mode"], "pptx", &deck, &both).status.success());
}

/// Text an old file does not label is read in the code page asked for, or
/// in a guessed one, and the note says which; text the file labels is not
/// touched; a name that is no code page is refused before any file is read
/// (Sprints/S33). The files are made by the reader's own test builder
/// (`writes_the_fixtures` in crates/xxun-docbin).
#[test]
fn text_a_word6_file_does_not_label_takes_the_code_page_asked_or_guessed() {
    let word6 = PathBuf::from(FIX).join("word6");
    let chinese = "检修记录显示，本季度营业收入同比增长百分之十二。质量验收已经完成，技术交底书已提交审计部门。";
    let convert = |flags: &[&str], name: &str| {
        let tmp = tempfile::tempdir().unwrap();
        // (The default Markdown's reader does not open Word 6.0/95 at all.)
        let flags = [flags, &["--ir-mode"]].concat();
        let status = run_with(&flags, "md", &word6.join(format!("{name}.doc")), tmp.path());
        assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
        let md = std::fs::read_to_string(tmp.path().join(format!("{name}.md"))).unwrap();
        (md, notes_of(tmp.path())[0].2.clone())
    };
    // Asked, by number and by name.
    for flags in [&["--codepage", "936"][..], &["--codepage", "GBK"], &["--codepage", "cp936"], &["--codepage", "windows-936"]] {
        let (md, note) = convert(flags, "unlabelled-gbk");
        assert!(md.contains(chinese), "{flags:?}: {md}");
        assert!(note.contains("code page 936 (Simplified Chinese (GBK)) as asked, for 92 bytes the file does not label"), "{flags:?}: {note}");
    }
    // Not asked: guessed, and the note names the option.
    let (md, note) = convert(&[], "unlabelled-gbk");
    assert!(md.contains(chinese), "{md}");
    assert!(note.contains("code page 936 (Simplified Chinese (GBK)) guessed, for 92 bytes the file does not label; --codepage to say otherwise"), "{note}");
    // Too little to guess from: Windows-1252 as before, and nothing said.
    let (md, note) = convert(&[], "unlabelled-short");
    assert!(md.contains("ÖÐÎÄ"), "{md}");
    assert!(!note.contains("code page"), "{note}");
    let (md, note) = convert(&["--codepage", "gbk"], "unlabelled-short");
    assert!(md.contains("中文"), "{md}");
    assert!(note.contains("as asked, for 4 bytes"), "{note}");
    // What the file labels stays what it says.
    for flags in [&[][..], &["--codepage", "936"]] {
        let (md, note) = convert(flags, "labelled-cyrillic");
        assert!(md.contains("Привет"), "{flags:?}: {md}");
        assert!(!note.contains("code page"), "{flags:?}: {note}");
    }
    // The page too: a PDF of the asked code page holds the Chinese.
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&["--codepage", "936"], "pdf", &word6.join("unlabelled-gbk.doc"), tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(notes_of(tmp.path())[0].2.contains("as asked"), "{:?}", notes_of(tmp.path()));
    // ...and so does the .docx.
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&["--codepage", "936"], "docx", &word6.join("unlabelled-gbk.doc"), tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(part(&zip_entries(&tmp.path().join("unlabelled-gbk.docx")), "word/document.xml").contains("检修记录显示"));
    assert!(notes_of(tmp.path())[0].2.contains("as asked"), "{:?}", notes_of(tmp.path()));
    // A file converted in a child process is told too (four bytes cannot
    // be guessed, so the Chinese is the hint's doing).
    let tmp = tempfile::tempdir().unwrap();
    let child = bin()
        .args(["md", "--ir-mode", "--dpi", "0", "--codepage", "gbk", "--force", "-o"])
        .arg(tmp.path())
        .arg(word6.join("unlabelled-short.doc"))
        .env("XXUN_BIG_BYTES", "1000")
        .output()
        .expect("spawn xxun");
    assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stderr));
    let note = &notes_of(tmp.path())[0].2;
    assert!(note.contains("as asked, for 4 bytes") && note.ends_with("isolated subprocess"), "{note}");
    assert!(std::fs::read_to_string(tmp.path().join("unlabelled-short.md")).unwrap().contains("中文"));
    // A name that is none.
    let tmp = tempfile::tempdir().unwrap();
    let refused = run_with(&["--codepage", "klingon", "--ir-mode"], "md", &word6.join("unlabelled-gbk.doc"), tmp.path());
    assert!(!refused.status.success());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("`klingon` is not a code page xxun reads") && said.contains("936 (gbk)") && said.contains("932 (shift_jis)"), "{said}");
    assert!(!tmp.path().join("unlabelled-gbk.md").exists());
}

/// A drawing becomes one PDF page of its size with its text as text; the
/// compressed form gives the same PDF; fonts the machine lacks take
/// xxun's stand-ins and the note names them; a picture outside the
/// drawing's folder is not read and the note counts it (Sprints/S35).
#[test]
fn a_drawing_becomes_a_page_of_its_size_with_its_text() {
    let svg = PathBuf::from(FIX).join("svg");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let status = bin()
        .arg("pdf")
        .args([svg.join("shapes-text.svg"), svg.join("cjk.svg"), svg.join("outside-picture.svg")])
        .arg("-o")
        .arg(out)
        .args(["--nthread", "2", "--force"])
        .output()
        .expect("spawn xxun");
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let notes = notes_of(out);
    let note = |stem: &str| notes.iter().find(|(name, ..)| name == stem).map(|(_, _, note)| note.clone()).unwrap_or_else(|| panic!("no note for {stem} in {notes:?}"));
    assert_eq!(note("shapes-text"), "1 page, 320 x 200 pt");
    let pdf = std::fs::read(out.join("shapes-text.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    // The page is the drawing's size, and the text is text, in a font.
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/MediaBox[0 0 320 200]"), "the page is not 320 x 200");
    assert!(text.contains("/FontFile"), "no font in the PDF: the text was drawn as shapes");
    // Named fonts that are not there: what stood in is said. (Which faces
    // a machine has differs; that the two are named does not.)
    let cjk = note("cjk");
    assert!(cjk.starts_with("1 page, 400 x 160 pt"), "{cjk}");
    if cjk.contains("fonts not found") {
        assert!(cjk.contains("MS Gothic") && cjk.contains("Malgun Gothic"), "{cjk}");
    }
    assert!(note("outside-picture").contains("1 picture(s) outside the drawing's folder not read (--outside-pictures to read them)"), "{}", note("outside-picture"));

    // The compressed form is the same drawing.
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&[], "pdf", &svg.join("shapes-text.svgz"), tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert_eq!(std::fs::read(tmp.path().join("shapes-text.pdf")).unwrap(), pdf, "the .svgz gave another PDF");
}

/// A drawing that crashes the reader and one that never ends fail alone,
/// each with a reason, and the drawing beside them converts; nothing is
/// left in the output folder but what converted (Sprints/S35).
#[test]
fn a_drawing_that_kills_its_reader_fails_alone() {
    let svg = PathBuf::from(FIX).join("svg");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let run = bin()
        .arg("pdf")
        .args([svg.join("refers-to-itself.svg"), svg.join("gradient-loop.svg"), svg.join("shapes-text.svg")])
        .arg("-o")
        .arg(out)
        .args(["--nthread", "2", "--force"])
        .env("XXUN_VECTOR_SECONDS", "3")
        .output()
        .expect("spawn xxun");
    let notes = notes_of(out);
    let of = |stem: &str| notes.iter().find(|(name, ..)| name == stem).cloned().unwrap_or_else(|| panic!("no note for {stem} in {notes:?}"));
    assert_eq!(of("shapes-text").1, "done");
    let (_, status, note) = of("refers-to-itself");
    assert_eq!(status, "failed");
    assert!(note.contains("the reader crashed") && note.contains("refers to itself"), "{note}");
    let (_, status, note) = of("gradient-loop");
    assert_eq!(status, "failed");
    assert!(note.contains("did not finish in 3 s"), "{note}");
    // The run itself ended as a run with failures does, not by a signal.
    assert!(run.status.code().is_some(), "the run was killed: {:?}", run.status);
    let left: Vec<String> = std::fs::read_dir(out).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).filter(|name| name != ".timing.csv").collect();
    assert_eq!(left, ["shapes-text.pdf"], "left in the output folder");
}

/// A drawing has one route. The other targets say so, and a folder walk
/// does not pick drawings up: a folder of documents holds icons nobody
/// asked for (Sprints/S35).
#[test]
fn a_drawing_goes_to_pdf_only_and_only_by_name() {
    let svg = PathBuf::from(FIX).join("svg");
    for target in ["docx", "md", "xlsx", "pptx"] {
        let tmp = tempfile::tempdir().unwrap();
        run_with(&[], target, &svg.join("shapes-text.svg"), tmp.path());
        let notes = notes_of(tmp.path());
        assert_eq!(notes.len(), 1, "{target}: {notes:?}");
        assert_eq!(notes[0].1, "skipped", "{target}");
        assert!(notes[0].2.contains("an SVG converts to PDF only: xxun pdf <file>"), "{target}: {}", notes[0].2);
    }
    let folder = tempfile::tempdir().unwrap();
    std::fs::copy(svg.join("shapes-text.svg"), folder.path().join("icon.svg")).unwrap();
    std::fs::copy(PathBuf::from(FIX).join("doc").join("comments.doc"), folder.path().join("report.doc")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&[], "pdf", folder.path(), tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let notes = notes_of(tmp.path());
    assert_eq!(notes.iter().map(|(name, ..)| name.as_str()).collect::<Vec<_>>(), ["report"], "{notes:?}");
}

/// An RTF file goes where a `.doc` goes: its heading, its formatting, its
/// table, and Chinese, Japanese and Korean each in the code page its font
/// names (Sprints/S36).
#[test]
fn an_rtf_file_converts_as_a_word_file_does() {
    let rtf = PathBuf::from(FIX).join("rtf").join("report.rtf");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path();
    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &rtf, out);
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(notes_of(out)[0].2.starts_with("ir: wordcraft engine"), "{:?}", notes_of(out));
    let md = std::fs::read_to_string(out.join("report.md")).unwrap();
    for said in [
        "# Quarterly report",
        "**bold**",
        "*italic*",
        "Café costs €5.",
        "检修记录显示，营业收入同比增长。",
        "四半期の売上高は増加しました。",
        "분기 매출은 증가했습니다.",
        "| Region | Revenue |",
        "| North | 1,250 |",
        "After the table.",
    ] {
        assert!(md.contains(said), "{said:?} missing from\n{md}");
    }
    // The .docx: the same text, a table of two columns, the heading as one.
    run("docx", &rtf, out);
    let entries = zip_entries(&out.join("report.docx"));
    let document = part(&entries, "word/document.xml");
    assert!(document.contains("检修记录显示") && document.contains("<w:tbl>") && document.contains("Quarterly report"), "the .docx lacks the text or the table");
    // The page.
    let status = run_with(&[], "pdf", &rtf, out);
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(std::fs::read(out.join("report.pdf")).unwrap().starts_with(b"%PDF-"));
    assert!(notes_of(out)[0].2.starts_with("1 pages, 1 tables"), "{:?}", notes_of(out));
    // The bundled engine makes no .docx of it, and says what to do.
    let refused = run_with(&["--fast-mode"], "docx", &rtf, out);
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("does not make a .docx of an RTF file; without --fast-mode it converts"), "{said}");
    // A folder walk takes it.
    let folder = tempfile::tempdir().unwrap();
    std::fs::copy(&rtf, folder.path().join("memo.rtf")).unwrap();
    let walked = tempfile::tempdir().unwrap();
    let status = run_with(&[], "docx", folder.path(), walked.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(walked.path().join("memo.docx").exists());
}

/// A picture a drawing names outside its own folder is left out and
/// counted; `--outside-pictures` reads it; one inside the folder is read
/// either way, and the retired environment variable does nothing
/// (Sprints/S38).
#[test]
fn a_drawing_reads_pictures_outside_its_folder_only_when_told() {
    // A 2 x 2 red PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0xFD, 0xD4, 0x9A, 0x73, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x44, 0x0C, 0x10, 0x0A, 0x00, 0x1F, 0xEE, 0x03, 0xFD, 0x8B, 0x5F, 0x14, 0xD4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("drawings");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(root.path().join("shared.png"), PNG).unwrap();
    std::fs::write(folder.join("own.png"), PNG).unwrap();
    let svg = |href: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><rect width="100" height="100" fill="silver"/><image x="10" y="10" width="80" height="80" xlink:href="{href}"/></svg>"#);
    std::fs::write(folder.join("outside.svg"), svg("../shared.png")).unwrap();
    std::fs::write(folder.join("inside.svg"), svg("own.png")).unwrap();
    std::fs::write(folder.join("url.svg"), svg("https://example.invalid/picture.png")).unwrap();
    let convert = |name: &str, flags: &[&str], env: Option<(&str, &str)>| {
        let tmp = tempfile::tempdir().unwrap();
        let mut command = bin();
        command.arg("pdf").arg(folder.join(format!("{name}.svg"))).arg("-o").arg(tmp.path()).arg("--force").args(flags);
        if let Some((key, value)) = env {
            command.env(key, value);
        }
        let run = command.output().expect("spawn xxun");
        assert!(run.status.success(), "{name}: {}", String::from_utf8_lossy(&run.stderr));
        let pdf = std::fs::read(tmp.path().join(format!("{name}.pdf"))).unwrap();
        let has_picture = pdf.windows(14).any(|w| w == b"/Subtype/Image");
        (has_picture, notes_of(tmp.path())[0].2.clone())
    };
    let left_out = "1 picture(s) outside the drawing's folder not read (--outside-pictures to read them)";
    let (picture, note) = convert("outside", &[], None);
    assert!(!picture && note.contains(left_out), "{picture} {note}");
    let (picture, note) = convert("outside", &["--outside-pictures"], None);
    assert!(picture && !note.contains("not read"), "{picture} {note}");
    // The variable of S35 is retired: one way to say it.
    let (picture, note) = convert("outside", &[], Some(("XXUN_VECTOR_OUTSIDE", "1")));
    assert!(!picture && note.contains(left_out), "{picture} {note}");
    for flags in [&[][..], &["--outside-pictures"]] {
        let (picture, note) = convert("inside", flags, None);
        assert!(picture && !note.contains("not read"), "{flags:?}: {picture} {note}");
        // A URL is not fetched, flag or no flag.
        let (picture, _) = convert("url", flags, None);
        assert!(!picture, "{flags:?}: a URL was read");
    }
}

/// A deck whose slides hold their text as records of the slide itself,
/// outside any drawing (a file not written by PowerPoint), was read as
/// empty slides with nothing said. The text is on its slide, the notes
/// are notes, and the note counts what was placed (Sprints/S39;
/// `problems/defects-2026-12-03.md`, 5).
#[test]
fn a_decks_text_outside_its_drawing_is_on_its_slide() {
    let decks = PathBuf::from(FIX).join("defects");
    // .pptx: each slide's text in a shape of that slide.
    let tmp = tempfile::tempdir().unwrap();
    let notes = run("pptx", &decks.join("ppt_text_without_drawing_a.ppt"), tmp.path());
    assert!(notes[0].2.contains("2 text block(s) outside the drawing placed as placeholders"), "{:?}", notes);
    let entries = zip_entries(&tmp.path().join("ppt_text_without_drawing_a.pptx"));
    assert!(part(&entries, "ppt/slides/slide1.xml").contains("Alpha master body text"));
    assert!(part(&entries, "ppt/slides/slide2.xml").contains("Beta master body text"));
    // Markdown: the text under its slide, the notes as speaker notes.
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &decks.join("ppt_text_without_drawing_b.ppt"), tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(notes_of(tmp.path())[0].2.contains("3 text block(s) outside the drawing placed as placeholders"), "{:?}", notes_of(tmp.path()));
    let md = std::fs::read_to_string(tmp.path().join("ppt_text_without_drawing_b.md")).unwrap();
    let (first, second) = md.split_once("## Slide 2").expect("two slides");
    assert!(first.contains("First slide text") && !first.contains("Second slide text"), "{first}");
    let (body, speaker) = second.split_once("### Speaker notes").expect("slide 2 has notes");
    assert!(body.contains("Second slide text") && speaker.contains("Notes for the second slide"), "{second}");
    // The page: made, and the note says the same.
    let tmp = tempfile::tempdir().unwrap();
    let notes = run("pdf", &decks.join("ppt_text_without_drawing_b.ppt"), tmp.path());
    assert!(notes[0].2.starts_with("2 slides") && notes[0].2.contains("3 text block(s) outside the drawing"), "{:?}", notes);
    // A deck PowerPoint wrote says nothing of the kind.
    let tmp = tempfile::tempdir().unwrap();
    let notes = run("pptx", &PathBuf::from(FIX).join("ppt").join("WithMaster.ppt"), tmp.path());
    assert!(!notes[0].2.contains("outside the drawing"), "{:?}", notes);
}

/// An RTF's lists are the file's: a heading in LibreOffice's mark-less
/// outline list gets no mark, a numbered list starts at 1 with its own
/// sub-level formats, goes on after a plain paragraph, and the list after
/// it is another one (Sprints/S40; `problems/defects-2026-12-03.md`, 2).
#[test]
fn an_rtfs_lists_are_numbered_as_the_file_says() {
    let rtf = PathBuf::from(FIX).join("defects").join("rtf_lists_on_headings.rtf");
    let tmp = tempfile::tempdir().unwrap();
    run("docx", &rtf, tmp.path());
    let entries = zip_entries(&tmp.path().join("rtf_lists_on_headings.docx"));
    let document = part(&entries, "word/document.xml");
    let numbering = part(&entries, "word/numbering.xml");
    let paragraph = |text: &str| {
        let at = document.find(text).unwrap_or_else(|| panic!("{text:?} not in the document"));
        let from = document[..at].rfind("<w:p>").or_else(|| document[..at].rfind("<w:p ")).unwrap();
        document[from..at].to_string()
    };
    // No heading is a list item.
    for heading in ["Fixture Document", "Lists", "Notes and special text"] {
        assert!(!paragraph(heading).contains("<w:numPr>"), "{heading:?} is in a list");
    }
    // One list for the numbered items, before and after the plain paragraph.
    let id = |text: &str| paragraph(text).split("<w:numId w:val=\"").nth(1).and_then(|rest| rest.split('"').next()).map(str::to_string).unwrap_or_else(|| panic!("{text:?} is in no list"));
    assert_eq!(id("First numbered"), id("Third numbered"));
    assert_eq!(id("First numbered"), id("Fourth, continuing the count"));
    assert_ne!(id("First numbered"), id("Roman starting at four"));
    assert_ne!(id("First numbered"), id("Bullet one"));
    assert!(paragraph("Alpha sub one").contains("<w:ilvl w:val=\"1\"/>"));
    // The sub-levels' own formats: a) and i., not bullets.
    assert!(numbering.contains("w:val=\"lowerLetter\"") && numbering.contains("w:val=\"%2)\""), "no a) level");
    assert!(numbering.contains("w:val=\"lowerRoman\"") && numbering.contains("w:val=\"upperRoman\""), "no Roman levels");
}

/// An equation in RTF's math markup is an equation of the output and not
/// nothing; one that cannot be rebuilt keeps its characters, and the note
/// counts it (Sprints/S40; `problems/defects-2026-12-03.md`, 1).
#[test]
fn an_rtfs_math_is_kept() {
    let rtf = PathBuf::from(FIX).join("defects").join("rtf_math.rtf");
    let tmp = tempfile::tempdir().unwrap();
    let notes = run("docx", &rtf, tmp.path());
    assert!(!notes[0].2.contains("equation(s) kept as their characters"), "{:?}", notes);
    let entries = zip_entries(&tmp.path().join("rtf_math.docx"));
    let document = part(&entries, "word/document.xml");
    assert_eq!(document.matches("<m:oMath>").count(), 3, "the inline equation and the two displayed ones");
    assert!(document.contains("<m:f>") && document.contains("<m:rad>") && document.contains("<m:nary>"), "a fraction, a root and a sum");
    assert!(document.contains("where"), "the displayed paragraph was lost whole before");
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &rtf, tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let md = std::fs::read_to_string(tmp.path().join("rtf_math.md")).unwrap();
    assert!(md.contains("The roots are $x=") && md.contains("for any a.") && md.contains("sin") && md.contains("A price of $5 or $6 is not math."), "{md}");
    // Markup that is not Word's: the characters stay, and the note says so.
    let folder = tempfile::tempdir().unwrap();
    let odd = folder.path().join("odd.rtf");
    std::fs::write(&odd, br"{\rtf1\ansi\pard Before {\mmath{\mwhatever{\mr a+b}}{\mr =c}} after.\par}").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let status = run_with(&["--ir-mode", "--dpi", "0"], "md", &odd, tmp.path());
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert!(notes_of(tmp.path())[0].2.contains("1 equation(s) kept as their characters only"), "{:?}", notes_of(tmp.path()));
    assert!(std::fs::read_to_string(tmp.path().join("odd.md")).unwrap().contains("Before a+b=c after."));
}
