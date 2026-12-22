//! End-to-end tests over the committed fixtures, plus CLI process tests.

use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn fixture(name: &str) -> PathBuf {
    Path::new(FIXTURES).join(name)
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_xxun"))
}

fn run_ok(cmd: &mut Command) -> String {
    run_with_code(cmd, 0)
}

fn run_with_code(cmd: &mut Command, expected: i32) -> String {
    let out = cmd.output().expect("spawn xxun");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        out.status.code() == Some(expected),
        "expected exit {expected}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        stderr
    );
    stderr
}

// --- md target ------------------------------------------------------------

#[test]
fn md_output_structure_and_media_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let media = tmp.path().join("assets");
    let input = fixture("sample1.docx");
    let n = xxun::pipeline::to_md::to_markdown_with_media(&input, &tmp.path().join("sample1.md"), &media, &xxun::discover::format_of(&input).unwrap()).unwrap();
    assert!(n >= 1, "expected at least one image, got {n}");

    let md = std::fs::read_to_string(tmp.path().join("sample1.md")).unwrap();
    assert!(md.contains("# Fixture Sample One"), "{md}");
    assert!(md.contains("**bold text**"), "{md}");
    assert!(md.contains("[^1]:"), "{md}");

    // The link must point at an existing file whose bytes match the docx zip.
    let link = md
        .lines()
        .find_map(|l| l.strip_prefix("![red fixture dot]("))
        .map(|l| l.trim_end_matches(')'))
        .expect("image link in md");
    let media_file = tmp.path().join("sample1.md").parent().unwrap().join(link);
    assert!(media_file.is_file(), "missing {}", media_file.display());
    // Byte-for-byte with the PNG pandoc embedded: re-read the docx media part.
    let docx_bytes = std::fs::read(fixture("sample1.docx")).unwrap();
    let doc = anydoc::to_document(&docx_bytes, anydoc::Format::Docx).unwrap();
    let asset = &doc.assets[0];
    let written = std::fs::read(&media_file).unwrap();
    assert_eq!(written, asset.bytes, "image must be copied as-is");

    // Sub-folder naming scheme: {stem}_{hash8}.
    let parent = media_file.parent().unwrap().file_name().unwrap().to_string_lossy();
    assert!(parent.starts_with("sample1_"), "{parent}");
    assert_eq!(parent.len(), "sample1_".len() + 8);

    // Parses as valid GFM with the expected structure.
    use pulldown_cmark::{Options, Parser, Event, HeadingLevel, Tag, TagEnd};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_TABLES);
    let mut saw_h1 = false;
    let mut saw_table = false;
    for e in Parser::new_ext(&md, opts) {
        match e {
            Event::Start(Tag::Heading { level: HeadingLevel::H1, .. }) => saw_h1 = true,
            Event::Start(Tag::Table(_)) => saw_table = true,
            _ => {}
        }
    }
    assert!(saw_h1 && saw_table);
    let _ = TagEnd::Table;
}

// --- pdf target -----------------------------------------------------------

#[test]
fn pdf_bytes_and_text_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("sample1.pdf");
    let bytes = std::fs::read(fixture("sample1.docx")).unwrap();
    let doc = anydoc::to_document(&bytes, anydoc::Format::Docx).unwrap();
    let env = xxun::pipeline::to_pdf::TypstEnv::shared();
    let pdf = xxun::pipeline::to_pdf::model_to_pdf(&doc, &env).unwrap();
    assert!(pdf.starts_with(b"%PDF"), "not a PDF");
    std::fs::write(&out, &pdf).unwrap();
    assert!(pdf.len() > 10_000);

    // Round trip: extract text from our own PDF and find the structure.
    let md = anydoc::to_markdown_bytes(&pdf, anydoc::Format::Pdf).unwrap();
    assert!(md.contains("Fixture Sample One"), "{md}");
    assert!(md.contains("bullet"), "{md}");
}

#[test]
fn pdf_cjk_text_survives() {
    let bytes = std::fs::read(fixture("sample_cjk.docx")).unwrap();
    let doc = anydoc::to_document(&bytes, anydoc::Format::Docx).unwrap();
    let env = xxun::pipeline::to_pdf::TypstEnv::shared();
    let pdf = xxun::pipeline::to_pdf::model_to_pdf(&doc, &env).unwrap();
    let md = anydoc::to_markdown_bytes(&pdf, anydoc::Format::Pdf).unwrap();
    assert!(md.contains("中文测试文档"), "CJK heading not found in: {md}");
}

// --- docx target ----------------------------------------------------------

#[test]
fn doc_to_docx_via_real_file_when_available() {
    // Committed .doc fixtures need a real Word 97 writer (see
    // scripts/gen_fixtures.sh); when absent, point XXUN_REAL_DOC at
    // any local .doc to exercise this path.
    let candidates: Vec<PathBuf> = [
        Some(fixture("sample1.doc")),
        std::env::var("XXUN_REAL_DOC").ok().map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    .collect();
    let Some(src) = candidates.into_iter().find(|p: &PathBuf| p.is_file()) else {
        eprintln!("skipping: no .doc fixture (set XXUN_REAL_DOC)");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("converted.docx");
    let cfg = xxun::cli::RunConfig {
        nthread: 1,
        batch: 1,
        mem_limit_gb: 1,
        strict: false,
        pdf_dpi: 150.0,
        dpi: 96,
        accurate: false,
        fast: false,
        ir: false,
        comments: Default::default(),
        verbose: 0,
        log_file: None,
        codepage: None,
        outside_pictures: false,
    };
    xxun::pipeline::to_docx::doc_to_docx(&src, &out, &cfg).unwrap();
    assert!(out.is_file());
    // The result opens as a docx and keeps recognizable text.
    let bytes = std::fs::read(&out).unwrap();
    let parsed = anydoc::to_document(&bytes, anydoc::Format::Docx).unwrap();
    let all_text: String = anydoc::model::inlines_to_plain_text(
        &parsed.blocks.iter().flat_map(collect_inlines).collect::<Vec<_>>(),
    );
    assert!(!all_text.trim().is_empty(), "converted docx has no text");
}

fn collect_inlines(b: &anydoc::model::Block) -> Vec<anydoc::model::Inline> {
    use anydoc::model::Block;
    match b {
        Block::Heading { content, .. } | Block::Paragraph(content) => content.clone(),
        _ => Vec::new(),
    }
}

// --- CLI process behavior ---------------------------------------------------

#[test]
fn cli_batch_resume_and_exit_codes() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let mut inputs = vec![fixture("sample1.docx"), fixture("sample_cjk.docx")];
    // A corrupted docx must fail alone, not sink the batch.
    let corrupt = tmp.path().join("corrupt.docx");
    std::fs::write(&corrupt, b"PK\x03\x04garbage-not-a-zip").unwrap();
    inputs.push(corrupt);

    let stderr = run_with_code(
        bin().args([
            "md",
            inputs[0].to_str().unwrap(),
            inputs[1].to_str().unwrap(),
            inputs[2].to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--nthread",
            "2",
            "--batch",
            "2",
        ]),
        1, // the corrupt file fails the run's exit status; the rest succeed
    );
    assert!(stderr.contains("2 done"), "{stderr}");
    assert!(stderr.contains("1 failed"), "{stderr}");
    assert!(out.join("sample1.md").is_file());
    assert!(out.join("sample_cjk.md").is_file());

    // Second run over the same output: everything skipped (resumable).
    let stderr2 = run_ok(bin().args([
        "md",
        inputs[0].to_str().unwrap(),
        inputs[1].to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ]));
    assert!(stderr2.contains("2 skipped"), "{stderr2}");

    // --force reconverts.
    let stderr3 = run_ok(bin().args([
        "md",
        inputs[0].to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--force",
    ]));
    assert!(stderr3.contains("1 done"), "{stderr3}");

    // docx target refuses docx inputs (skip, not fail).
    let stderr4 = run_ok(bin().args([
        "docx",
        inputs[0].to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ]));
    assert!(stderr4.contains("1 skipped"), "{stderr4}");
}

#[test]
fn cli_manifest_and_media_root() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let media = tmp.path().join("shared-media");
    let manifest = tmp.path().join("list.txt");
    let rel = fixture("sample1.docx");
    std::fs::write(&manifest, format!("# comment\n{}\n", rel.display())).unwrap();

    let stderr = run_ok(bin().args([
        "md",
        "--input-file",
        manifest.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--media-path",
        media.to_str().unwrap(),
    ]));
    assert!(stderr.contains("1 done"), "{stderr}");
    let md = std::fs::read_to_string(out.join("sample1.md")).unwrap();
    let link = md.lines().find_map(|l| l.strip_prefix("![red fixture dot](")).unwrap();
    let target = out.join(link.trim_end_matches(')')).canonicalize().unwrap();
    assert!(target.is_file(), "media link {} must resolve", target.display());
    assert!(
        target.starts_with(media.canonicalize().unwrap()),
        "media must live under --media-path: {}",
        target.display()
    );
}

#[test]
fn cli_collision_same_stem_different_content() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("docs");
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::create_dir_all(dir.join("b")).unwrap();
    std::fs::copy(fixture("sample1.docx"), dir.join("a/report.docx")).unwrap();
    std::fs::copy(fixture("sample_cjk.docx"), dir.join("b/report.docx")).unwrap();

    let out = tmp.path().join("out");
    let stderr = run_ok(bin().args(["md", dir.to_str().unwrap(), "-o", out.to_str().unwrap()]));
    assert!(stderr.contains("2 done"), "{stderr}");
    let mut outputs: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        // skip run artifacts like .timing.csv
        .filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    outputs.sort();
    let names: Vec<String> = outputs
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names[0], "report.md", "{names:?}");
    assert!(
        names[1].starts_with("report_") && names[1].ends_with(".md"),
        "collision gets hash suffix: {names:?}"
    );
}

/// Two files with one stem, each converted in a child process (as a large
/// file is): the child names its output by the stem, so the second child
/// used to write over the first one's finished output, which the rename to
/// the second's own name then carried off. "2 done", one file.
#[test]
fn cli_collision_same_stem_in_child_processes_keeps_both() {
    for threads in ["1", "2"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("docs");
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        std::fs::copy(fixture("sample1.docx"), dir.join("a/report.docx")).unwrap();
        std::fs::copy(fixture("sample_cjk.docx"), dir.join("b/report.docx")).unwrap();

        let out = tmp.path().join("out");
        let stderr = run_ok(bin().env("XXUN_BIG_BYTES", "1").args(["md", dir.to_str().unwrap(), "-o", out.to_str().unwrap(), "--nthread", threads]));
        assert!(stderr.contains("2 done"), "{stderr}");
        let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
        assert!(timing.contains("isolated subprocess"), "the test must take the child route: {timing}");
        let mut names: Vec<String> = std::fs::read_dir(&out)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "both outputs stand ({threads} thread(s)): {names:?}");
        assert_eq!(names[0], "report.md");
        assert!(names[1].starts_with("report_") && names[1].ends_with(".md"), "{names:?}");
        // Each is its own document, not one written twice.
        let plain = std::fs::read_to_string(out.join(&names[0])).unwrap();
        let hashed = std::fs::read_to_string(out.join(&names[1])).unwrap();
        assert_ne!(plain, hashed);
    }
}

// --- md target, IR mode -------------------------------------------------------

/// What `xxun md --ir-mode` wrote for the synthetic IR fixture.
struct IrRun {
    /// Keeps the output directory alive.
    _tmp: tempfile::TempDir,
    out: PathBuf,
    md: String,
    json: serde_json::Value,
}

fn ir_mode(extra_args: &[&str]) -> IrRun {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("ir/sample.docx");
    let mut args = vec!["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"];
    args.extend(extra_args);
    let stderr = run_ok(bin().args(args));
    assert!(stderr.contains("1 done"), "{stderr}");
    let md = std::fs::read_to_string(out.join("sample.md")).unwrap();
    let json = serde_json::from_slice(&std::fs::read(out.join("sample.json")).unwrap()).unwrap();
    IrRun { _tmp: tmp, out, md, json }
}

/// The blocks of the IR's main flow with the given kind.
fn body_of<'a>(json: &'a serde_json::Value, kind: &str) -> Vec<&'a serde_json::Value> {
    json["ir"]["kind"]["Text"]["body"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["kind"]["kind"] == kind)
        .collect()
}

#[test]
fn ir_mode_renders_markdown_from_the_ir_and_writes_the_ir_beside_it() {
    let run = ir_mode(&[]);
    let (md, json, out) = (&run.md, &run.json, &run.out);
    for expected in [
        "[1 Scope](#_Toc1)",
        "<a id=\"_Toc1\"></a>\n\n# 1 Scope",
        "> **Comment by Ada Reviewer**: What is in scope?",
        "A paragraph with a footnote[^1], a **bold** and *italic* word.\n\n> **Comment by Bob Editor**: A source would help here.",
        "- first bullet\n- second bullet\n  1. nested one\n  2. nested two",
        "- a) first lettered\n- b) second lettered",
        "![Figure 1: A red dot.](",
        "| Group A<br>a1 | Group A<br>a2 | Group B<br>b1 | Group B<br>b2 |\n|---|---|---|---|\n| x | y | 1 | 2 |\n|  | z | 3 | 4 |",
        "[^1]: The note body.",
        "**Footer:** Page {PAGE} of the document",
    ] {
        assert!(md.contains(expected), "missing {expected:?} in\n{md}");
    }
    assert!(!md.contains("did not carry"), "{md}");
    // It parses as GFM: one heading, one table of four columns, a footnote.
    use pulldown_cmark::{Options, Parser, Tag, TagEnd};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_TABLES);
    let mut headings = 0;
    let mut table_cells = 0;
    let mut notes = 0;
    for event in Parser::new_ext(md, opts) {
        match event {
            pulldown_cmark::Event::Start(Tag::Heading { .. }) => headings += 1,
            pulldown_cmark::Event::Start(Tag::TableCell) => table_cells += 1,
            pulldown_cmark::Event::Start(Tag::FootnoteDefinition(_)) => notes += 1,
            _ => {}
        }
    }
    let _ = TagEnd::TableCell;
    // The heading and "Page headers and footers"; three rows of four cells
    // under a header row, which the parser counts as the table's head.
    assert_eq!((headings, table_cells, notes), (2, 12, 1));

    // The IR says where it came from and what it saw.
    assert_eq!(json["source"]["engine"], "wordcraft");
    assert_eq!(json["source"]["mode"], "ir");
    assert_eq!(json["source"]["format"], "docx");
    let headings = body_of(json, "heading");
    let [heading] = headings[..] else { panic!("one heading in {json}") };
    assert_eq!(heading["kind"]["number"], "1");
    let tables = body_of(json, "table");
    let [table] = tables[..] else { panic!("one table in {json}") };
    assert_eq!(table["kind"]["col_count"], 4);
    assert_eq!(table["kind"]["header_rows"], 2);
    // The band cell split in two by the source reads as one cell over two columns.
    assert_eq!(table["kind"]["rows"][0]["cells"].as_array().unwrap().len(), 2);
    assert_eq!(table["kind"]["rows"][0]["cells"][0]["col_span"], 2);
    assert_eq!(table["kind"]["rows"][2]["cells"][0]["row_span"], 2);
    let comments = json["ir"]["kind"]["Text"]["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0]["author"], "Ada Reviewer");
    assert_eq!(comments[0]["date"], "2026-11-24T10:00:00Z");
    assert_eq!(json["ir"]["losses"], serde_json::json!([]));

    // The picture is written as it was: byte for byte with the PNG in the docx.
    let link = md.lines().find_map(|l| l.strip_prefix("![Figure 1: A red dot.](")).unwrap();
    let media = out.join(link.trim_end_matches(')'));
    assert_eq!(std::fs::read(&media).unwrap(), std::fs::read(fixture("src/red.png")).unwrap());
    assert_eq!(json["ir"]["resources"][0]["bytes"], 74);

    // The per-file log says which reader produced it.
    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(timing.contains("ir: wordcraft engine"), "{timing}");
}

#[test]
fn md_comments_say_where_comments_go() {
    let run = ir_mode(&["--md-comments", "end"]);
    let md = &run.md;
    assert!(md.contains("## Comments\n\n- **Comment by Ada Reviewer** (2026-11-24T10:00:00Z): What is in scope?"), "{md}");
    assert!(!md.contains("> **Comment"), "{md}");
    let off = ir_mode(&["--md-comments", "off"]);
    assert!(!off.md.contains("Comment by"), "{}", off.md);
    // Not shown is not dropped: the IR keeps them.
    assert_eq!(off.json["ir"]["kind"]["Text"]["comments"].as_array().unwrap().len(), 2);
}

/// A `.doc` in IR mode is read by wordcraft, as `docx` and `pdf` of it are
/// (Sprints/S29; it went through the lenient reader before).
#[test]
fn a_doc_goes_through_the_reader_that_keeps_it() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("simple-table.md");
    let cfg = xxun::cli::RunConfig {
        nthread: 1,
        batch: 1,
        mem_limit_gb: 1,
        strict: false,
        pdf_dpi: 150.0,
        dpi: 96,
        accurate: false,
        fast: false,
        ir: true,
        comments: Default::default(),
        verbose: 0,
        log_file: None,
        codepage: None,
        outside_pictures: false,
    };
    let input = fixture("doc/simple-table.doc");
    let report = xxun::pipeline::to_md::to_markdown_via_ir(&input, &out, &tmp.path().join("media"), &cfg, &xxun::discover::format_of(&input).unwrap()).unwrap();
    assert_eq!(report.engine, "wordcraft");
    assert!(report.blocks > 1, "{report}");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.with_extension("json")).unwrap()).unwrap();
    assert_eq!(json["source"]["engine"], "wordcraft");
    assert!(json["ir"]["kind"]["Text"]["body"].is_array(), "{json}");
    let md = std::fs::read_to_string(&out).unwrap();
    assert!(md.contains("| Cell 1,1 | Cell 1,2 | Cell 1,3 |"), "{md}");
}

#[test]
fn ir_mode_is_a_mode_of_its_own() {
    let input = fixture("ir/sample.docx");
    for other in ["--accurate-mode", "--fast-mode"] {
        let stderr = run_with_code(bin().args(["md", input.to_str().unwrap(), "--ir-mode", other]), 2);
        assert!(stderr.contains("cannot be used with"), "{stderr}");
    }
    // The default path writes Markdown and no IR.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    run_ok(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap()]));
    assert!(out.join("sample.md").is_file());
    assert!(!out.join("sample.json").exists());
}

// --- md target, IR mode: a workbook -------------------------------------------

/// Runs `xxun md` on the workbook fixture with the given extra flags;
/// returns the output directory (kept alive) and stderr.
fn workbook(extra: &[&str]) -> (tempfile::TempDir, PathBuf, String) {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("ir/ledger.xlsx");
    let mut args = vec!["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"];
    args.extend(extra);
    let stderr = run_ok(bin().args(args));
    (tmp, out, stderr)
}

/// The cell of a sheet of the IR's JSON at (row, column), 0-based.
fn cell(json: &serde_json::Value, sheet: usize, row: u64, col: u64) -> Option<&serde_json::Value> {
    json["ir"]["kind"]["Sheets"]["sheets"][sheet]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| cell[0].as_u64() == Some(row) && cell[1].as_u64() == Some(col))
        .map(|cell| &cell[2])
}

#[test]
fn ir_mode_writes_a_workbook_row_by_row_with_what_each_cell_shows() {
    let (_tmp, out, stderr) = workbook(&[]);
    assert!(stderr.contains("1 done"), "{stderr}");
    assert!(!stderr.contains("streamed"), "a workbook written in milliseconds is in the per-file log, not the summary:\n{stderr}");
    // Staged, then in its place: nothing half-written is left.
    assert!(out.join("ledger.md").is_file() && out.join("ledger.json").is_file());
    assert!(std::fs::read_dir(&out).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));

    let md = std::fs::read_to_string(out.join("ledger.md")).unwrap();
    for expected in [
        // Nothing was lost, so the file does not open on a loss.
        "# ledger.xlsx\n\n## Sales\n",
        "|  | A | B | C | D | E | F | G | H | I |\n|---|---|---|---|---|---|---|---|---|---|\n| 1 | Item | Qty | Price |",
        "| 2 | Apple | 3 | 1.5 |  |  |  | 12.5% | 2023-03-15 | ¥1,234.50 |",
        "| 3 | [Pear](https://example.com/pear) | 4 | 0.8 |",
        "| 4 | Total | 7 $=SUM(B2:B3)$ | 7.7 $=SUMPRODUCT(B2:B3,C2:C3)$ | #DIV/0! $=1/0$ | Total: 7.70 $=CONCATENATE(\"Total: \",TEXT(C4,\"0.00\"))$ | #N/A $=VLOOKUP(\"x\",A2:C3,2,FALSE)$ |",
        // A row with nothing in it is an empty row; two or more are a gap. A
        // link to a cell of another sheet leads to that sheet's section.
        "| 5 |  |  |  |  |  |  |  |  |  |\n| 6 | after one gap |",
        "| … |  |  |  |  |  |  |  |  |  |\n| 9 | [after a gap of two](#bulk) |",
        "- **B4** — Ada: check the sum\n\nMerged cells: A1:C1. Hidden columns: K.\n",
        "## Bulk\n\n|  | A | B | C |\n|---|---|---|---|\n| 1 | 1 | 10 | 100 |",
        "| 3000 | 3000 | 30000 | 300000 |",
        "## Hidden (hidden)\n\n|  | A |\n|---|---|\n| 1 | far |",
        "## Empty\n\n_(empty)_\n",
        "## Defined names\n\n- **Total**: Sales!$C$4\n",
    ] {
        assert!(md.contains(expected), "missing {expected:?} in\n{md}");
    }

    // The IR: every cell where it sits, with what it holds and what it shows.
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("ledger.json")).unwrap()).unwrap();
    assert_eq!(json["source"]["engine"], "gridcraft");
    assert_eq!(json["ir"]["losses"], serde_json::json!([]));
    let sheets = json["ir"]["kind"]["Sheets"]["sheets"].as_array().unwrap();
    assert_eq!(sheets.len(), 4);
    assert_eq!((sheets[0]["name"].as_str(), sheets[2]["name"].as_str(), sheets[2]["visibility"].as_str()), (Some("Sales"), Some("Hidden"), Some("Hidden")));
    assert_eq!(sheets[0]["merged"][0], serde_json::json!({"start": [0, 0], "end": [0, 2]}));
    // A column five characters wide is 35 pixels, 26.25 points.
    assert_eq!(sheets[0]["cols"][0], serde_json::json!({"index": 10, "width": 26.25, "hidden": true}));
    assert_eq!(sheets[0]["cells"].as_array().unwrap().len(), 20, "only cells with something in them");
    assert_eq!(sheets[1]["cells"].as_array().unwrap().len(), 9_000, "every row of the long sheet");
    assert_eq!(sheets[3]["cells"], serde_json::json!([]));
    let apple = cell(&json, 0, 1, 1).unwrap();
    assert_eq!((apple["value"]["Number"].as_f64(), apple["shown"].as_str()), (Some(3.0), Some("3")));
    assert_eq!(cell(&json, 0, 1, 6).unwrap()["shown"], "12.5%");
    let date = cell(&json, 0, 1, 7).unwrap();
    assert_eq!((date["value"]["Date"].as_f64(), date["shown"].as_str()), (Some(45_000.0), Some("2023-03-15")));
    assert_eq!(cell(&json, 0, 1, 8).unwrap()["shown"], "¥1,234.50");
    let sum = cell(&json, 0, 3, 1).unwrap();
    assert_eq!((sum["formula"]["text"].as_str(), sum["value"]["Number"].as_f64(), sum["shown"].as_str()), (Some("SUM(B2:B3)"), Some(7.0), Some("7")));
    assert_eq!(sum["comment"]["author"], "Ada");
    let failed = cell(&json, 0, 3, 3).unwrap();
    assert_eq!((failed["value"]["Error"].as_str(), failed["shown"].as_str()), (Some("#DIV/0!"), Some("#DIV/0!")));
    assert_eq!(cell(&json, 0, 3, 4).unwrap()["value"]["Text"], "Total: 7.70");
    // The file stores no result for this one: it is calculated before the IR
    // is made, and `#N/A` is what the application shows (Sprints/S48).
    let calculated = cell(&json, 0, 3, 5).unwrap();
    assert_eq!((calculated["value"]["Error"].as_str(), calculated["shown"].as_str()), (Some("#N/A"), Some("#N/A")));
    assert_eq!(calculated["formula"]["text"].as_str(), Some("VLOOKUP(\"x\",A2:C3,2,FALSE)"));
    assert_eq!(cell(&json, 0, 2, 0).unwrap()["hyperlink"]["External"], "https://example.com/pear");
    // The file says `#Bulk!A1` as a relationship; the IR knows it for a place in this workbook.
    assert_eq!(cell(&json, 0, 8, 0).unwrap()["hyperlink"], serde_json::json!({"Anchor": "Bulk!A1"}));
    assert_eq!(cell(&json, 1, 2999, 2).unwrap()["shown"], "300000");
    assert_eq!(json["ir"]["names"][0]["refers_to"], "Sales!$C$4");
    // The styles the cells use, in order of first use: the default, the bold
    // header, the three number formats. A cell's style is the one that formats it.
    let styles = json["ir"]["styles"]["cell"].as_array().unwrap();
    let formats: Vec<Option<&str>> = styles.iter().map(|style| style["number_format"].as_str()).collect();
    assert_eq!(formats, [None, None, Some("0.0%"), Some("yyyy-mm-dd"), Some("\"¥\"#,##0.00")]);
    let bold: Vec<usize> = (0..styles.len()).filter(|&i| styles[i]["props"]["bold"] == true).collect();
    assert_eq!(bold, [1], "the header's style");
    assert_eq!(json["ir"]["kind"]["Sheets"]["sheets"][0]["cells"].as_array().unwrap()[0][2]["style"], 1, "A1 is the bold header");
    let style_of = |row: u64, col: u64| cell(&json, 0, row, col).unwrap()["style"].as_u64().unwrap() as usize;
    assert_eq!((styles[style_of(1, 6)]["number_format"].as_str(), styles[style_of(1, 7)]["number_format"].as_str(), styles[style_of(1, 8)]["number_format"].as_str()), (Some("0.0%"), Some("yyyy-mm-dd"), Some("\"¥\"#,##0.00")));

    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(timing.contains("ir: gridcraft engine, 4 sheet(s), 3,010 row(s), 9,021 cell(s), 5 formula(s);"), "{timing}");
    assert!(timing.contains("1 formula result(s) calculated: the file stores none"), "{timing}");
}

#[test]
fn a_workbook_is_written_the_same_whatever_the_thread_count() {
    // One thread slices one way, eight another: not one row may depend on it.
    let outputs: Vec<(String, Vec<u8>)> = [1, 3, 8]
        .iter()
        .map(|threads| {
            let (_tmp, out, _) = workbook(&["--nthread", &threads.to_string()]);
            (std::fs::read_to_string(out.join("ledger.md")).unwrap(), std::fs::read(out.join("ledger.json")).unwrap())
        })
        .collect();
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[1], outputs[2]);
}

#[test]
fn a_workbook_that_cannot_be_written_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    // Where the staged Markdown would go sits a directory: it cannot be written.
    std::fs::create_dir_all(out.join("ledger.md.part")).unwrap();
    let input = fixture("ir/ledger.xlsx");
    let stderr = run_with_code(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]), 1);
    assert!(stderr.contains("FAILED"), "{stderr}");
    let left: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "ledger.md.part" && name != ".timing.csv")
        .collect();
    assert!(left.is_empty(), "no Markdown, no IR beside it: {left:?}");
}

#[test]
fn a_file_that_is_no_workbook_is_refused_with_what_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    // A text file and a picture, each under a workbook's name.
    let picture = tmp.path().join("picture.xlsx");
    std::fs::copy(fixture("src/red.png"), &picture).unwrap();
    let text = tmp.path().join("notes.xlsx");
    std::fs::write(&text, "name,qty\napple,3\n").unwrap();
    let cases = [(picture, "not a workbook: neither an OOXML package"), (text, "a text file, not a workbook")];
    for (input, why) in cases {
        let out = tmp.path().join(format!("out-{}", input.file_stem().unwrap().to_string_lossy()));
        let stderr = run_with_code(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]), 1);
        assert!(stderr.contains(why), "{why:?} not in\n{stderr}");
        // The run's timing log is the run's; no Markdown or IR was written for the file.
        let left: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|name| name != ".timing.csv").collect();
        assert!(left.is_empty(), "nothing written for {}: {left:?}", input.display());
    }
    // A legacy deck under a workbook's name is the deck it is, by its bytes
    // (Sprints/S48): it was refused as a workbook that could not be read.
    let deck = tmp.path().join("deck.xlsx");
    std::fs::copy(fixture("ppt/WithMaster.ppt"), &deck).unwrap();
    let out = tmp.path().join("out-deck");
    run_ok(bin().args(["md", deck.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]));
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("deck.json")).unwrap()).unwrap();
    assert!(json["ir"]["kind"]["Slides"].is_object(), "a deck in the IR: {}", json["ir"]["kind"]);
}

/// Runs `xxun md` on the deck fixture with the given extra flags; returns the
/// output directory (kept alive) and stderr.
fn deck(extra: &[&str]) -> (tempfile::TempDir, PathBuf, String) {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("ir/deck.pptx");
    let mut args = vec!["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"];
    args.extend(extra);
    let stderr = run_ok(bin().args(args));
    (tmp, out, stderr)
}

/// The pixel size a PNG's header states.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    let side = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (side(16), side(20))
}

/// The one media folder of a deck's output, and the Markdown with its name
/// replaced by a fixed one.
fn media_of(out: &Path) -> (PathBuf, String) {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(out.join("media")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(folders.len(), 1, "one folder for the one deck");
    let folder = folders.remove(0);
    let name = folder.file_name().unwrap().to_string_lossy().into_owned();
    let md = std::fs::read_to_string(out.join("deck.md")).unwrap().replace(&name, "deck_00000000");
    (folder, md)
}

#[test]
fn ir_mode_reads_a_deck_slide_by_slide_in_reading_order() {
    let (_tmp, out, stderr) = deck(&[]);
    assert!(stderr.contains("1 done") && !stderr.contains("FAILED"), "{stderr}");
    // The file's note says what read it and how much.
    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(timing.contains("ir: deckcraft engine, 4 slide(s)") && timing.contains("5 media"), "{timing}");
    let (media, md) = media_of(&out);
    assert_eq!(
        md,
        concat!(
            "# deck.pptx\n\n<a id=\"slide-1\"></a>\n\n## Slide 1: Quarterly review\n\n![Slide 1](media/deck_00000000/slide-001.png)\n\n",
            // Bullets the master's own style gives the body.
            "- Revenue grew in every region\n- Costs held\n\n### Speaker notes\n\nWelcome everyone.\n\n- Mention the exchange rate.\n\n",
            "<a id=\"slide-2\"></a>\n\n## Slide 2: Regional growth\n\n![Slide 2](media/deck_00000000/slide-002.png)\n\n",
            // A bullet, then a count nested in it.
            "- Revenue grew in every region\n  1. New offices in two cities\n  2. A second office\n- South: up 4 %\n\n",
            "![A red square](media/deck_00000000/img-002.png)\n\n",
            // A link to the web, and one to another slide.
            "Details in the [public report](https://example.com/report) and on [the backup slide](#slide-3)\n\n",
            "| Region | People |\n|---|---|\n| North | 12 |\n| South | 9 |\n\n",
            "<a id=\"slide-3\"></a>\n\n## Slide 3: Backup plan (hidden)\n\n![Slide 3](media/deck_00000000/slide-003.png)\n\nFreeze hiring\n\n",
            "<a id=\"slide-4\"></a>\n\n## Slide 4: Two columns\n\n![Slide 4](media/deck_00000000/slide-004.png)\n\n",
            // Left, then right, although the right one sits four points higher.
            "Left box: read first\n\nRight box: read second\n\n",
            // A chart is its data.
            "**Chart: Quarterly figures** (Column)\n\n|  | Revenue | Costs |\n|---|---|---|\n| Q1 | 10 | 8 |\n| Q2 | 12 | 9 |\n| Q3 | 15 | 11 |\n\n",
            // The shapes of a group, in reading order inside it.
            "First\n\nSecond\n\n### Off the slide\n\nParked outside the slide\n"
        )
    );
    // The picture is the file's own bytes; each slide's picture is 1280 x 720 at 96 dpi.
    let mut written: Vec<String> = std::fs::read_dir(&media).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    written.sort();
    assert_eq!(written, ["img-002.png", "slide-001.png", "slide-002.png", "slide-003.png", "slide-004.png"]);
    assert_eq!(std::fs::read(media.join("img-002.png")).unwrap(), include_bytes!("fixtures/src/red.png"));
    let slide = std::fs::read(media.join("slide-001.png")).unwrap();
    assert_eq!(png_size(&slide), (1280, 720));

    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("deck.json")).unwrap()).unwrap();
    assert_eq!(json["source"]["engine"], "deckcraft");
    let doc = &json["ir"]["kind"]["Slides"];
    assert_eq!(doc["size"]["width"].as_f64().unwrap().round(), 960.0);
    assert_eq!(json["ir"]["losses"], serde_json::json!([]));
    // The masters hold the editor's prompts only: there is nothing of them to say.
    assert!(doc.get("backdrops").is_none(), "{doc}");
    let slides = doc["slides"].as_array().unwrap();
    assert_eq!(slides.len(), 4);
    assert_eq!((slides[0]["number"].as_u64(), slides[0]["hidden"].as_bool(), slides[0]["layout"].as_str()), (Some(1), Some(false), Some("Title and Content")));
    assert_eq!((slides[2]["hidden"].as_bool(), slides[2]["picture"].as_u64()), (Some(true), Some(3)));
    // The heading shows the first paragraph of the title; it is not said twice.
    assert_eq!(slides[0]["title"], "b1");
    assert_eq!(slides[0]["blocks"][0]["id"], "b1");
    assert_eq!(slides[0]["blocks"][0]["frame"]["y"].as_f64().unwrap().round(), 22.0);
    assert_eq!(slides[0]["notes"].as_array().unwrap().len(), 2);
    assert!(slides[1].get("title").is_some() && slides[3].get("title").is_some());
    // Slide 4, in reading order: the title, the left box, the right one (4 points higher), the chart, the group, the parked box last.
    let blocks = slides[3]["blocks"].as_array().unwrap();
    let at = |block: &serde_json::Value| (block["frame"]["x"].as_f64().unwrap().round() as i64, block["frame"]["y"].as_f64().unwrap().round() as i64);
    let kinds: Vec<&str> = blocks.iter().map(|b| b["kind"]["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["paragraph", "paragraph", "paragraph", "figure", "group", "paragraph"]);
    assert_eq!((at(&blocks[1]), at(&blocks[2])), ((36, 144), (468, 140)));
    assert_eq!(at(&blocks[5]), (-144, 288));
    let chart = &blocks[3]["kind"]["media"]["Chart"];
    assert_eq!((chart["categories"].as_array().unwrap().len(), chart["series"][1]["name"].as_str()), (3, Some("Costs")));
    // The group's children are written in a space twice the slide's: mapped into the slide's.
    let group = blocks[4]["kind"]["children"].as_array().unwrap();
    assert_eq!((at(&group[0]), at(&group[1])), ((504, 230), (619, 230)));
    // A link to another slide leads to that slide's anchor.
    let links = serde_json::to_string(&slides[1]["blocks"]).unwrap();
    assert!(links.contains(r#"{"Anchor":"slide-3"}"#) && links.contains(r#"{"External":"https://example.com/report"}"#), "{links}");
    let names: Vec<&str> = json["ir"]["resources"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["slide-001.png", "image1.png", "slide-002.png", "slide-003.png", "slide-004.png"]);
}

#[test]
fn the_slide_picture_comes_at_the_resolution_asked_for_and_not_at_all_at_zero() {
    let (_tmp, out, _) = deck(&["--dpi", "144"]);
    let (media, _) = media_of(&out);
    let slide = std::fs::read(media.join("slide-001.png")).unwrap();
    assert_eq!(png_size(&slide), (1920, 1080));
    let (_tmp, out, _) = deck(&["--dpi", "0"]);
    let (media, md) = media_of(&out);
    assert!(!md.contains("![Slide"), "{md}");
    let left: Vec<String> = std::fs::read_dir(&media).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["img-001.png"], "the deck's own picture is still written");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("deck.json")).unwrap()).unwrap();
    assert!(json["ir"]["kind"]["Slides"]["slides"][0].get("picture").is_none());
    // Not a resolution.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("ir/deck.pptx");
    let stderr = run_with_code(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode", "--dpi", "12"]), 2);
    assert!(stderr.contains("dots per inch must be 0 (no picture) or between 36 and 600"), "{stderr}");
}

#[test]
fn a_legacy_deck_says_what_its_reader_does_not_read() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("ppt/WithMaster.ppt");
    let stderr = run_ok(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]));
    assert!(stderr.contains("1 done") && !stderr.contains("FAILED"), "{stderr}");
    let md = std::fs::read_to_string(out.join("WithMaster.md")).unwrap();
    for expected in [
        "## Slide 1: First page title\n",
        "## Slide 2\n",
        "## Masters and layouts\n\n### Master: Imported\n\nThis text comes from the Master Slide\n",
    ] {
        assert!(md.contains(expected), "missing {expected:?} in\n{md}");
    }
    // The editor's prompts are not text; the legacy reader's limits are said.
    assert!(!md.contains("Click to edit"), "{md}");
    assert!(md.starts_with("<!-- xxun did not carry: the reader's notice (1): Imported from a PowerPoint 97-2003 deck: comments, animations and slide transitions are not read from it. -->"), "{md}");
}

#[test]
fn a_deck_no_reader_opens_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    // Damaged: the legacy reader cannot open it, and anydoc cannot either. Both say why.
    let input = fixture("damaged/cf5f6fde99a8b3ea5a4946c258b7abad6f30b0c5.ppt");
    let stderr = run_with_code(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]), 1);
    assert!(stderr.contains("the storytold reader could not read it: a compound file with no PowerPoint 97-2003 presentation in it") && stderr.contains("anydoc could not either"), "{stderr}");
    // Not a presentation at all.
    let fake = tmp.path().join("fake.pptx");
    std::fs::write(&fake, b"not a presentation, whatever the name says").unwrap();
    let stderr = run_with_code(bin().args(["md", fake.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]), 1);
    assert!(stderr.contains("the storytold reader could not read it") && stderr.contains("anydoc could not either"), "{stderr}");
    assert!(!out.join("fake.json").exists() && !out.join("fake.md").exists());
}

#[test]
fn a_zip_package_wrapped_in_a_compound_file_is_read_as_the_workbook_it_holds() {
    // Some writers wrap an OOXML package in a compound file under an `.xls`
    // name: the sniffer sees a compound file with no workbook stream, and
    // the OOXML reader opens what is inside. (One workbook of the POI
    // corpus; a refusal that named only the wrapper lost it.)
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("wrapped/drawings.xls");
    let stderr = run_ok(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]));
    assert!(stderr.contains("1 done") && !stderr.contains("FAILED"), "{stderr}");
    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(timing.contains("ir: gridcraft engine, 3 sheet(s)") && timing.contains("29 cell(s)"), "{timing}");
    let md = std::fs::read_to_string(out.join("drawings.md")).unwrap();
    assert!(md.starts_with("# drawings.xls\n\n## Sheet1\n"), "{md}");
    assert!(!md.contains("legacy import"), "it was read as the OOXML package it holds, not as a legacy workbook:\n{md}");
}

#[test]
fn the_default_markdown_leaves_a_folder_of_workbooks_alone_and_ir_mode_reads_them() {
    let tmp = tempfile::tempdir().unwrap();
    let docs = tmp.path().join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::copy(fixture("ir/ledger.xlsx"), docs.join("ledger.xlsx")).unwrap();
    let out = tmp.path().join("out");
    // The default Markdown does not take a workbook from a directory walk.
    let stderr = run_with_code(bin().args(["md", docs.to_str().unwrap(), "-o", out.to_str().unwrap()]), 2);
    assert!(stderr.contains("no input files found"), "{stderr}");
    run_ok(bin().args(["md", docs.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode"]));
    assert!(out.join("ledger.md").is_file() && out.join("ledger.json").is_file());
}

#[test]
fn the_log_says_more_the_more_it_is_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let log = tmp.path().join("xxun.log");
    let input = fixture("ir/ledger.xlsx");
    // The file gets every batch, with its time; the terminal, by default, none of it.
    let stderr = run_ok(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode", "--log-file", log.to_str().unwrap()]));
    assert!(!stderr.contains("[DEBUG]") && !stderr.contains("[INFO]"), "{stderr}");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains(" DEBUG xxun::tasks: ledger.xlsx: pool started") && text.contains("ir: gridcraft engine"), "{text}");
    assert!(text.lines().filter(|line| !line.is_empty()).all(|line| line.starts_with("20") && line.contains('T') && line.contains("Z ")), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&log).unwrap().permissions().mode() & 0o777, 0o600, "a log names every file of the run");
    }
    // Twice, to the terminal.
    let out2 = tmp.path().join("out2");
    let stderr = run_ok(bin().args(["md", input.to_str().unwrap(), "-o", out2.to_str().unwrap(), "--ir-mode", "-vv"]));
    assert!(stderr.contains("[DEBUG] ledger.xlsx: pool started") && stderr.contains("[DEBUG] ledger.xlsx: model loaded"), "{stderr}");
    // Each level says what the one before did, and more: a batch a line at
    // debug, its way through the pool at trace. The ledger is five batches
    // (Sales; Bulk's 3,000 rows over 1,024-row batches; Hidden; the empty
    // sheet is none), small enough for each to be rendered inline.
    let log_at = |level: &str| {
        let (out, log) = (tmp.path().join(format!("out-{level}")), tmp.path().join(format!("{level}.log")));
        run_ok(bin().args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode", "--log-level", level, "--log-file", log.to_str().unwrap()]));
        std::fs::read_to_string(&log).unwrap()
    };
    let (info, debug, trace) = (log_at("info"), log_at("debug"), log_at("trace"));
    let saying = |text: &str, part: &str| text.lines().filter(|line| line.contains(part)).count();
    let written = saying(&debug, " DEBUG xxun::tasks: ledger.xlsx: batch ");
    let rendered = saying(&trace, " TRACE xxun::tasks: ledger.xlsx: batch ");
    assert_eq!((written, rendered), (5, 5), "a line per batch at debug, its rendering at trace\ndebug:\n{debug}\ntrace:\n{trace}");
    assert!(debug.contains("batch 5 written: 1 rows, 1 cells") && trace.contains("batch 5 rendered inline in"), "{debug}\n{trace}");
    assert!(saying(&info, " DEBUG ") == 0 && saying(&info, " TRACE ") == 0 && saying(&debug, " TRACE ") == 0, "info:\n{info}\ndebug:\n{debug}");
    // A bad level is refused before anything is converted.
    let out3 = tmp.path().join("out3");
    let stderr = run_with_code(bin().args(["md", input.to_str().unwrap(), "-o", out3.to_str().unwrap(), "--ir-mode", "--log-level", "chatty"]), 2);
    assert!(stderr.contains("--log-level takes error, warn, info, debug or trace"), "{stderr}");
}

#[test]
fn a_big_file_in_a_subprocess_converts_as_the_run_was_told() {
    // Every file is "big" here, so each goes through a child process: the
    // child must be told the mode, or it would write the default Markdown.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let input = fixture("ir/sample.docx");
    let stderr = run_ok(bin().env("XXUN_BIG_BYTES", "1").args(["md", input.to_str().unwrap(), "-o", out.to_str().unwrap(), "--ir-mode", "--md-comments", "end"]));
    assert!(stderr.contains("1 done"), "{stderr}");
    let timing = std::fs::read_to_string(out.join(".timing.csv")).unwrap();
    assert!(timing.contains("ir: wordcraft engine") && timing.contains("isolated subprocess"), "{timing}");
    let md = std::fs::read_to_string(out.join("sample.md")).unwrap();
    assert!(md.contains("<a id=\"_Toc1\"></a>") && md.contains("## Comments") && !md.contains("> **Comment"), "{md}");
    // The IR is beside it, as in the parent.
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("sample.json")).unwrap()).unwrap();
    assert_eq!(json["source"]["mode"], "ir");
}

// --- a name that lies ------------------------------------------------------

/// Read a run's notes as (file stem, status, note), from `.timing.csv`.
fn notes_of(out: &Path) -> Vec<(String, String, String)> {
    let csv = std::fs::read_to_string(out.join(".timing.csv")).expect(".timing.csv");
    csv.lines()
        .skip(1)
        .filter_map(|l| {
            let mut parts = l.splitn(5, ',');
            let status = parts.next()?.to_string();
            let _ = parts.next()?;
            let _ = parts.next()?;
            let _ = parts.next()?;
            let rest = parts.next()?.strip_prefix('"')?;
            let (path, note) = rest.split_once("\",\"")?;
            let stem = Path::new(path).file_stem()?.to_string_lossy().into_owned();
            Some((stem, status, note.trim_end_matches('"').to_string()))
        })
        .collect()
}

/// `xxun TARGET FILE -o OUT --force`, with flags: the notes of the run.
fn convert(target: &str, file: &Path, out: &Path, flags: &[&str]) -> Vec<(String, String, String)> {
    let run = bin().args([target]).arg(file).arg("-o").arg(out).arg("--force").args(flags).output().expect("spawn xxun");
    assert!(run.status.success(), "{target} on {} failed\n{}", file.display(), String::from_utf8_lossy(&run.stderr));
    notes_of(out)
}

/// The pages of a PDF: its page objects.
fn pages_of(pdf: &[u8]) -> usize {
    pdf.windows(12).filter(|w| w.starts_with(b"/Type /Page") && w[11] != b's').count()
}

/// A file whose extension lies was refused, failed or rebuilt from its
/// text. One that already is what the target makes is written as it is,
/// byte for byte; the others are read by what their bytes are on every
/// target (Sprints/S48). The fixtures are copies of files of the
/// repository under a false extension.
#[test]
fn a_file_whose_name_lies_is_read_by_its_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let original = |name: &str| std::fs::read(fixture(name)).unwrap();
    let as_named = |name: &str, false_name: &str| {
        let copy = tmp.path().join(false_name);
        std::fs::copy(fixture(name), &copy).unwrap();
        copy
    };
    let docx = as_named("ir/sample.docx", "letter.doc");
    let deck = as_named("ir/deck.pptx", "show.ppt");
    let letter = as_named("ir/sample.docx", "letter.pdf");
    let page = as_named("reference/office/d01_paragraphs.pdf", "page.docx");

    // Already what the target makes: the file itself.
    let out = tmp.path().join("docx");
    let notes = convert("docx", &docx, &out, &[]);
    assert_eq!(notes[0].1, "done");
    assert!(notes[0].2.starts_with("copied as it is: a Word document (.docx) named .doc"), "note was {:?}", notes[0].2);
    assert_eq!(std::fs::read(out.join("letter.docx")).unwrap(), original("ir/sample.docx"));
    let out = tmp.path().join("pptx");
    let notes = convert("pptx", &deck, &out, &[]);
    assert!(notes[0].2.starts_with("copied as it is: a PowerPoint presentation (.pptx) named .ppt"), "note was {:?}", notes[0].2);
    assert_eq!(std::fs::read(out.join("show.pptx")).unwrap(), original("ir/deck.pptx"));
    let out = tmp.path().join("pdf-from-pdf");
    let notes = convert("pdf", &page, &out, &[]);
    assert!(notes[0].2.starts_with("copied as it is: a PDF named .docx"), "note was {:?}", notes[0].2);
    assert_eq!(std::fs::read(out.join("page.pdf")).unwrap(), original("reference/office/d01_paragraphs.pdf"));

    // A `.docx` named `.pdf`: the page the Word engine lays out, and the `.docx` itself.
    let out = tmp.path().join("pdf");
    let notes = convert("pdf", &letter, &out, &[]);
    assert_eq!(notes[0].1, "done", "{:?}", notes[0].2);
    assert!(notes[0].2.starts_with("1 pages, 1 tables, 1 pictures"), "note was {:?}", notes[0].2);
    let truth = tmp.path().join("truth");
    convert("pdf", &fixture("ir/sample.docx"), &truth, &[]);
    let printed = std::fs::read(out.join("letter.pdf")).unwrap();
    assert_eq!(pages_of(&printed), pages_of(&std::fs::read(truth.join("sample.pdf")).unwrap()), "as many pages as under its own name");
    let out = tmp.path().join("docx-from-pdf");
    convert("docx", &letter, &out, &[]);
    assert_eq!(std::fs::read(out.join("letter.docx")).unwrap(), original("ir/sample.docx"));

    // The Markdown target, which read by the name alone: what the true name
    // gives (the same stem, since the media folder is named after it).
    let out = tmp.path().join("md-doc");
    convert("md", &docx, &out, &[]);
    convert("md", &as_named("ir/sample.docx", "letter.docx"), &truth.join("md"), &[]);
    assert_eq!(std::fs::read(out.join("letter.md")).unwrap(), std::fs::read(truth.join("md").join("letter.md")).unwrap());
    let out = tmp.path().join("md-ppt");
    convert("md", &deck, &out, &[]);
    convert("md", &as_named("ir/deck.pptx", "show.pptx"), &truth.join("md"), &[]);
    assert_eq!(std::fs::read(out.join("show.md")).unwrap(), std::fs::read(truth.join("md").join("show.md")).unwrap());

    // A PDF is no input of the Markdown target: skipped, and said to be one.
    let out = tmp.path().join("md-pdf");
    let notes = convert("md", &page, &out, &[]);
    assert_eq!(notes[0].1, "skipped");
    assert!(notes[0].2.ends_with("page.docx is a PDF: this target reads documents, workbooks and decks"), "note was {:?}", notes[0].2);
    assert!(!out.join("page.md").exists());
}

/// What the bytes say a file is, where its name says otherwise
/// (`discover::format_of`); a file whose name agrees with its signature is
/// not opened beyond its first page.
#[test]
fn the_format_is_what_the_bytes_say() {
    use xxun::discover::format_of;
    let tmp = tempfile::tempdir().unwrap();
    let named = |name: &str, false_name: &str| {
        let copy = tmp.path().join(false_name);
        std::fs::copy(fixture(name), &copy).unwrap();
        copy
    };
    assert_eq!(format_of(&fixture("ir/sample.docx")).unwrap(), "docx");
    assert_eq!(format_of(&fixture("ir/deck.pptx")).unwrap(), "pptx");
    assert_eq!(format_of(&named("ir/sample.docx", "letter.doc")).unwrap(), "docx");
    assert_eq!(format_of(&named("ir/deck.pptx", "show.ppt")).unwrap(), "pptx");
    assert_eq!(format_of(&named("ir/sample.docx", "letter.pdf")).unwrap(), "docx");
    assert_eq!(format_of(&named("reference/office/d01_paragraphs.pdf", "page.docx")).unwrap(), "pdf");
    assert_eq!(format_of(&fixture("xls-rows/rows-fit.xls")).unwrap(), "xls");
    assert_eq!(format_of(&fixture("xls-rows/rows-fit.xlsx")).unwrap(), "xlsx");
    assert_eq!(format_of(&named("xls-rows/rows-fit.xlsx", "book.xls")).unwrap(), "xlsx");
    assert_eq!(format_of(&named("xls-rows/rows-fit.xls", "book.docx")).unwrap(), "xls");
    assert_eq!(format_of(&named("xls-rows/rows-fit.xls", "book.ppt")).unwrap(), "xls");
    // Nothing the bytes name: the name stands.
    let plain = tmp.path().join("notes.docx");
    std::fs::write(&plain, b"a,b\n1,2\n").unwrap();
    assert_eq!(format_of(&plain).unwrap(), "docx");
}

/// WPS Office names a document, a workbook and a deck its own way (`.wps`,
/// `.et`, `.dps`); what they are, their bytes say, and each target takes
/// them for that (Sprints/S49). The fixtures are files of the repository
/// under those names: what comes out is what their own names give.
#[test]
fn a_file_wps_named_is_taken_for_what_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let as_named = |name: &str, wps_name: &str| {
        let copy = tmp.path().join(wps_name);
        std::fs::copy(fixture(name), &copy).unwrap();
        copy
    };
    let letter = as_named("doc/simple-table.doc", "letter.wps");
    let book = as_named("xls/TwoSheetsOneHidden.xls", "book.et");
    let show = as_named("ppt/45537_Footer.ppt", "show.dps");
    for (target, file, made) in [("docx", &letter, "letter.docx"), ("xlsx", &book, "book.xlsx"), ("pptx", &show, "show.pptx")] {
        let out = tmp.path().join(format!("wps-{target}"));
        let notes = convert(target, file, &out, &[]);
        assert_eq!(notes[0].1, "done", "{notes:?}");
        let truth = tmp.path().join(format!("truth-{target}"));
        convert(target, &fixture(match target {
            "docx" => "doc/simple-table.doc",
            "xlsx" => "xls/TwoSheetsOneHidden.xls",
            _ => "ppt/45537_Footer.ppt",
        }), &truth, &[]);
        let own = std::fs::read_dir(&truth).unwrap().flatten().find(|e| e.path().extension().is_some_and(|e| e == target)).unwrap().path();
        assert_eq!(std::fs::read(out.join(made)).unwrap(), std::fs::read(own).unwrap(), "{target}: the file its own name gives");
        // And in fast mode, where the bundled engine took a file by its name.
        let fast = tmp.path().join(format!("wps-{target}-fast"));
        let notes = convert(target, file, &fast, &["--fast-mode"]);
        assert_eq!(notes[0].1, "done", "{notes:?}");
    }
    // A directory walk takes them.
    let out = tmp.path().join("pdf");
    let notes = convert("pdf", tmp.path(), &out, &[]);
    for stem in ["letter", "book", "show"] {
        let note = notes.iter().find(|n| n.0 == stem).unwrap_or_else(|| panic!("{stem} not converted: {notes:?}"));
        assert_eq!(note.1, "done", "{notes:?}");
    }
}

/// An OpenDocument spreadsheet is a workbook to every target that reads
/// one: written as `.xlsx` by the engine that reads it, printed, and read
/// into the IR's Markdown (Sprints/S49). Its formula is written as the
/// result the file stores, and the note says so.
#[test]
fn an_opendocument_spreadsheet_is_taken_for_a_workbook() {
    let ods = fixture("odf/basic.ods");
    assert_eq!(xxun::discover::format_of(&ods).unwrap(), "ods");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("xlsx");
    let notes = convert("xlsx", &ods, &out, &[]);
    assert_eq!(notes[0].1, "done", "{notes:?}");
    assert!(notes[0].2.contains("2 sheets") && notes[0].2.contains("a formula is written as the result the file stores"), "note was {:?}", notes[0].2);
    let mut xlsx = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(out.join("basic.xlsx")).unwrap())).unwrap();
    let mut part = |name: &str| -> String {
        use std::io::Read;
        let mut text = String::new();
        xlsx.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    assert_eq!(part("xl/workbook.xml").matches("<sheet ").count(), 2);
    let merged = part("xl/worksheets/sheet2.xml");
    assert!(merged.contains("<mergeCell ref=\"A1:B1\"/>"), "{merged}");
    assert!(part("xl/sharedStrings.xml").contains("Span two"));
    let values = part("xl/worksheets/sheet1.xml");
    assert!(values.contains("0.31"), "{values}");
    assert!(part("xl/sharedStrings.xml").contains("ides of March"));

    let out = tmp.path().join("pdf");
    convert("pdf", &ods, &out, &[]);
    let printed = std::fs::read(out.join("basic.pdf")).unwrap();
    assert_eq!(pages_of(&printed), 2);
}

/// An OpenDocument text is a document to the targets that read one
/// (Sprints/S50): the storytold ODT reader fills the model the RTF reader
/// does, and the same writer and layout follow. A heading, a list and a
/// table with a span come out as they would from a `.doc`.
#[test]
fn an_opendocument_text_is_taken_for_a_document() {
    let odt = fixture("odf/text.odt");
    assert_eq!(xxun::discover::format_of(&odt).unwrap(), "odt");
    let tmp = tempfile::tempdir().unwrap();
    for mode in [&[][..], &["--fast-mode"][..], &["--accurate-mode"][..]] {
        let out = tmp.path().join(format!("docx-{}", mode.len()));
        let notes = convert("docx", &odt, &out, mode);
        assert_eq!(notes[0].1, "done", "{notes:?}");
        let mut docx = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(out.join("text.docx")).unwrap())).unwrap();
        let document = std::io::read_to_string(docx.by_name("word/document.xml").unwrap()).unwrap();
        assert!(document.contains("OpenDocument text") && document.contains("free") && document.contains("<w:tbl>") && document.contains("<w:gridSpan w:val=\"2\"/>"), "{document}");
        assert_eq!(document.matches("<w:numPr>").count(), 2, "the list's two items");
        let out = tmp.path().join(format!("pdf-{}", mode.len()));
        let notes = convert("pdf", &odt, &out, mode);
        assert_eq!(notes[0].1, "done", "{notes:?}");
        if mode.is_empty() || mode[0] == "--accurate-mode" {
            // The document's own page, by the layout engine.
            assert!(notes[0].2.starts_with("1 pages, 1 tables"), "note was {:?}", notes[0].2);
        }
        assert!(out.join("text.pdf").is_file());
    }
}

/// An OpenDocument presentation is a deck (Sprints/S51): `pptx` writes its
/// pages as slides through the reader this repository has for them, `pdf`
/// one page per slide that is not hidden, at the page's own size; both
/// say in the note what the reader left at the content level, and
/// `--fast-mode` changes nothing, there being no bundled engine for it.
#[test]
fn an_opendocument_presentation_is_taken_for_a_deck() {
    let odp = fixture("odf/deck.odp");
    assert_eq!(xxun::discover::format_of(&odp).unwrap(), "odp");
    let tmp = tempfile::tempdir().unwrap();
    let notice = "Imported from an OpenDocument presentation at the content level: master pages, animations and transitions are not carried.";
    for mode in [&[][..], &["--fast-mode"][..], &["--accurate-mode"][..]] {
        let out = tmp.path().join(format!("pptx-{}", mode.len()));
        let notes = convert("pptx", &odp, &out, mode);
        assert_eq!(notes[0].1, "done", "{notes:?}");
        assert_eq!(notes[0].2, format!("3 slides, 1 images; {notice}"), "note was {:?}", notes[0].2);
        let mut pptx = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(out.join("deck.pptx")).unwrap())).unwrap();
        // The picture as the package holds it, byte for byte.
        use std::io::Read;
        let mut fixture_zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&odp).unwrap())).unwrap();
        let mut png = Vec::new();
        fixture_zip.by_name("Pictures/t.png").unwrap().read_to_end(&mut png).unwrap();
        let mut copied = Vec::new();
        pptx.by_name("ppt/media/image1.png").unwrap().read_to_end(&mut copied).unwrap();
        assert_eq!(copied, png);
        let slide = std::io::read_to_string(pptx.by_name("ppt/slides/slide1.xml").unwrap()).unwrap();
        for text in ["OpenDocument ", "deck", "First point", "Nested", "A plain paragraph &amp; an entity", "Shapes hold text", "Region", "One wide cell"] {
            assert!(slide.contains(&format!("<a:t>{text}</a:t>")), "{text} not on the slide: {slide}");
        }
        assert!(slide.contains("<a:tc gridSpan=\"2\">") && slide.contains("<a:prstGeom prst=\"ellipse\">"), "{slide}");

        let out = tmp.path().join(format!("pdf-{}", mode.len()));
        let notes = convert("pdf", &odp, &out, mode);
        assert_eq!(notes[0].1, "done", "{notes:?}");
        let pdf = std::fs::read(out.join("deck.pdf")).unwrap();
        if mode.is_empty() || mode[0] == "--accurate-mode" {
            assert_eq!(notes[0].2, format!("2 slides, 1 hidden; {notice}"), "note was {:?}", notes[0].2);
        }
        assert!(pdf.len() > 2_000);
    }
    let md = tmp.path().join("md");
    convert("md", &odp, &md, &["--ir-mode"]);
    let text = std::fs::read_to_string(md.join("deck.md")).unwrap();
    // Through the deck model: the title is its slide's heading, and a
    // run's weight is kept where the text is a paragraph's.
    for expected in ["## Slide 1: OpenDocument deck", "**Nested**", "First point", "Not shown", "Speaker notes of the first slide.", "One wide cell"] {
        assert!(text.contains(expected), "{expected} not in the Markdown: {text}");
    }
}

/// `md --ir-mode` reads an OpenDocument presentation through the deck
/// model, as it reads every deck: a section for each slide, the hidden one
/// said so, the notes under their slide.
#[test]
fn an_opendocument_presentation_is_read_slide_by_slide_for_the_ir() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("md");
    convert("md", &fixture("odf/deck.odp"), &out, &["--ir-mode"]);
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("deck.json")).unwrap()).unwrap();
    assert_eq!(json["source"]["engine"], "deckcraft");
    let text = std::fs::read_to_string(out.join("deck.md")).unwrap();
    for expected in ["## Slide 1", "## Slide 2 (hidden)", "## Slide 3", "### Speaker notes"] {
        assert!(text.contains(expected), "{expected:?} in\n{text}");
    }
}

/// A file the Word engine refuses is salvaged under a WPS Office name as
/// it is under `.doc`: the bundled engine is handed what the bytes are,
/// not the name.
#[test]
fn a_refused_file_under_a_wps_name_is_salvaged_as_under_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let wps = tmp.path().join("refused.wps");
    std::fs::copy(fixture("refused/word-refused.doc"), &wps).unwrap();
    let notes = convert("docx", &wps, &tmp.path().join("out"), &[]);
    assert_eq!(notes[0].1, "done");
    assert!(notes[0].2.starts_with("salvaged: formatting and page not kept ("), "{:?}", notes[0]);
    assert!(tmp.path().join("out/refused.docx").exists());
}

/// A walk collects the names WPS Office gives its files; a file of another
/// program under one of them is skipped by `pdf` and `md` as by the other
/// targets, and the run does not fail for it.
#[test]
fn a_file_of_another_program_under_a_wps_name_is_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("in");
    std::fs::create_dir(&dir).unwrap();
    std::fs::copy(fixture("sample1.docx"), dir.join("a.docx")).unwrap();
    std::fs::write(dir.join("works.wps"), b"\x01\xfe Microsoft Works word processor ".repeat(40)).unwrap();
    for target in ["pdf", "md"] {
        let notes = convert(target, &dir, &tmp.path().join(target), &[]);
        let works = notes.iter().find(|n| n.0.contains("works")).expect("the .wps is in the record");
        assert_eq!(works.1, "skipped", "{target}: {works:?}");
        assert!(notes.iter().any(|n| n.0.contains("a") && n.1 == "done"), "{target}: {notes:?}");
    }
}

/// A macro-enabled package or a template under a legacy name is not copied
/// under the plain extension, which Word and Excel refuse to open it under;
/// the plain document under that name still is.
#[test]
fn a_macro_or_template_package_under_a_legacy_name_is_not_copied() {
    use std::io::{Read, Write};
    let tmp = tempfile::tempdir().unwrap();
    let plain = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    let cases = [("macro", "application/vnd.ms-word.document.macroEnabled.main+xml", "a macro-enabled package"), ("template", "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml", "a template")];
    for (name, kind, said) in cases {
        let mut source = zip::ZipArchive::new(std::fs::File::open(fixture("sample1.docx")).unwrap()).unwrap();
        let mut package = zip::ZipWriter::new(std::fs::File::create(tmp.path().join(format!("{name}.doc"))).unwrap());
        for i in 0..source.len() {
            let mut part = source.by_index(i).unwrap();
            let name = part.name().unwrap().into_owned();
            let mut data = Vec::new();
            part.read_to_end(&mut data).unwrap();
            if name == "[Content_Types].xml" {
                let types = String::from_utf8(data).unwrap();
                assert!(types.contains(plain));
                data = types.replace(plain, kind).into_bytes();
            }
            package.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            package.write_all(&data).unwrap();
        }
        package.finish().unwrap();
        let out = tmp.path().join(format!("out-{name}"));
        let notes = convert("docx", &tmp.path().join(format!("{name}.doc")), &out, &[]);
        assert_eq!(notes[0].1, "skipped", "{notes:?}");
        assert!(notes[0].2.contains(said) && notes[0].2.contains("not copied as .docx"), "{notes:?}");
        assert!(!out.join(format!("{name}.docx")).exists());
    }
    let named = tmp.path().join("plain.doc");
    std::fs::copy(fixture("sample1.docx"), &named).unwrap();
    let notes = convert("docx", &named, &tmp.path().join("out-plain"), &[]);
    assert!(notes[0].2.starts_with("copied as it is"), "{notes:?}");
}
