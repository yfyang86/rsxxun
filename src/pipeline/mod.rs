//! Pipeline assembly: target formats, shared run context, per-file dispatch.

pub mod accurate;
pub mod formula_results;
pub mod to_docx;
pub mod to_md;
pub mod to_pdf;
pub mod to_pdf_deck;
pub mod to_pptx;
pub mod to_xlsx;
pub mod vector;
pub mod xls_objects;
pub mod xls_page_setup;
pub mod xls_pictures;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;

use crate::cli::{ConvertArgs, RunConfig};
use crate::discover::{self, InputFile};
use crate::naming;
use crate::sched::{self, ConvertOutcome};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Docx,
    Xlsx,
    Pptx,
    Pdf,
    Md,
}

impl Target {
    pub fn ext(self) -> &'static str {
        match self {
            Target::Docx => "docx",
            Target::Xlsx => "xlsx",
            Target::Pptx => "pptx",
            Target::Pdf => "pdf",
            Target::Md => "md",
        }
    }

    /// Input extensions this target converts (others are skipped).
    pub fn accepts(self) -> &'static [&'static str] {
        match self {
            Target::Docx => &["doc", "rtf", "odt"],
            Target::Xlsx => &["xls", "ods"],
            // .pps (slide show) and .pot (template) are PowerPoint binaries
            Target::Pptx => &["ppt", "pps", "pot", "odp"],
            Target::Pdf | Target::Md => &["doc", "docx", "rtf", "ppt", "pptx", "pps", "pot"],
        }
    }

    /// Targets that typeset through typst and therefore need admission
    /// control and big-file subprocess isolation.
    pub fn is_typeset(self) -> bool {
        matches!(self, Target::Pdf | Target::Md)
    }
}

/// Everything a worker thread needs; shared immutably across the pool.
pub struct RunCtx {
    pub target: Target,
    pub out_dir: PathBuf,
    pub media_root: PathBuf,
    pub force: bool,
    pub cfg: RunConfig,
    /// The files written row by row through a task pool, and how it went.
    pub streamed: Arc<std::sync::Mutex<Vec<(std::path::PathBuf, crate::tasks::Report)>>>,
    /// Precomputed collision-free output path per input path.
    pub outputs: HashMap<PathBuf, PathBuf>,
    /// Admission semaphore bounding the pdf/md paths to the global budget
    /// (the docx path is already hard-capped through office_oxide limits).
    pub budget: Option<Arc<crate::memseq::MemBudget>>,
}

/// Discover inputs, resolve config, run the pool, print the summary.
/// Returns the number of failed files.
pub fn run(target: Target, args: &ConvertArgs) -> anyhow::Result<usize> {
    let cfg = crate::cli::resolve(args);
    install_logging(args)?;
    accurate::word::set_code_page(cfg.codepage);
    // Directory walks take what this target alone converts: workbooks for
    // the IR's Markdown. The default Markdown does not read them from a walk.
    let workbooks: &[&str] = if target == Target::Md && cfg.ir { &["xlsx", "xlsm", "xlsb", "ods"] } else { &[] };
    let inputs = discover::discover_with(&args.inputs, args.input_file.as_deref(), workbooks)?;
    if inputs.is_empty() {
        anyhow::bail!("no input files found (see --input-file / INPUT paths)");
    }
    std::fs::create_dir_all(&args.output)
        .with_context(|| format!("creating output dir {}", args.output.display()))?;
    let media_root = args.media_path.clone().unwrap_or_else(|| args.output.join("media"));

    let outputs: HashMap<PathBuf, PathBuf> = naming::assign_outputs(&inputs, &args.output, target.ext())
        .into_iter()
        .zip(&inputs)
        .map(|(out, f)| (f.path.clone(), out))
        .collect();

    // Admission budget = whole budget minus the parent's own headroom
    // (fonts + in-process small-doc arenas, ~4 GiB observed at 8 threads);
    // never below 1 GiB so tiny budgets still serialize big children.
    const PARENT_HEADROOM: u64 = 4 * 1024 * 1024 * 1024;
    let budget = target.is_typeset().then(|| {
        Arc::new(crate::memseq::MemBudget::new(
            (cfg.mem_limit_gb * 1024 * 1024 * 1024)
                .saturating_sub(PARENT_HEADROOM)
                .max(1024 * 1024 * 1024),
        ))
    });
    let streamed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ctx = RunCtx {
        target,
        out_dir: args.output.clone(),
        media_root,
        force: args.force,
        cfg: cfg.clone(),
        outputs,
        budget,
        streamed: Arc::clone(&streamed),
    };

    eprintln!(
        "xxun: {} file(s) → {} | threads {} | batch {} | budget {} GB | profile {:?}",
        inputs.len(),
        args.output.display(),
        cfg.nthread,
        cfg.batch,
        cfg.mem_limit_gb,
        args.profile
    );

    let start = std::time::Instant::now();
    // Largest-first (LPT): straggler documents start at t=0 and the small
    // tail evens out across workers. Deterministic tie-break by path.
    let mut inputs = inputs;
    inputs.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));

    // Admission policy: small files always run; a big file (subprocess-
    // isolated) needs a child slot from the budget — non-blocking during
    // the main pass so workers defer it and keep converting small files,
    // blocking at the tail.
    let big_bytes = big_file_bytes();
    let admit = ctx.budget.clone().map(|b| {
        move |f: &InputFile, block: bool| -> Option<Box<dyn Send>> {
            if f.size <= big_bytes {
                return Some(Box::new(()));
            }
            let want = crate::memseq::MemBudget::estimate_for(f.size);
            let guard = if block { b.acquire(want) } else { b.try_acquire(want)? };
            Some(Box::new(guard))
        }
    });
    let admit_ref: Option<sched::Admit<'_>> =
        admit.as_ref().map(|c| c as sched::Admit<'_>);

    let results =
        sched::run_parallel(inputs, &cfg, move |input| convert_one(&ctx, input), admit_ref);
    eprintln!("{}", sched::summarize(&results, start.elapsed(), &cfg));
    eprint!("{}", streamed_report(&streamed));
    write_timing_csv(&args.output, &results);
    let failed = results.iter().filter(|r| matches!(r.status, sched::Status::Failed(_))).count();
    log::info!("run ended: {} failed of {} files in {:.1?}", failed, results.len(), start.elapsed());
    log::logger().flush();
    Ok(failed)
}

/// Installs the logger from the flags: the terminal shows `warn` unless
/// `-v` says more (`RUST_LOG` when it does not), `--log-file` gets
/// `--log-level` and up. See `src/logging.rs` for what each level is for.
fn install_logging(args: &ConvertArgs) -> anyhow::Result<()> {
    use crate::logging::{Console, Level};
    let console = match args.verbose {
        0 => Console::from_env(&std::env::var("RUST_LOG").unwrap_or_default(), Level::Warn),
        1 => Console::level(Level::Info),
        2 => Console::level(Level::Debug),
        _ => Console::level(Level::Trace),
    };
    let file_level = match Level::parse(&args.log_level) {
        Some(level) => level,
        None => anyhow::bail!("--log-level takes error, warn, info, debug or trace, not `{}`", args.log_level),
    };
    crate::logging::init(crate::logging::Config { console, file: args.log_file.clone().map(|path| (path, file_level)) })?;
    Ok(())
}

/// What the run has to say of the files it wrote row by row, for the
/// end-of-run summary.
fn streamed_report(streamed: &Arc<std::sync::Mutex<Vec<(std::path::PathBuf, crate::tasks::Report)>>>) -> String {
    let streamed = streamed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A long conversion, a step down, or one that did not end well: what a
    // run of milliseconds has to say is in the per-file log.
    let said: Vec<&(std::path::PathBuf, crate::tasks::Report)> = streamed.iter().filter(|(_, report)| report.notable()).collect();
    if said.is_empty() {
        return String::new();
    }
    let mut out = String::from("\nstreamed (written row by row):");
    for (path, report) in said {
        out.push_str(&format!("\n  {}: {}", path.display(), report));
    }
    out.push('\n');
    out
}

/// Files larger than this convert in a re-exec'd subprocess on the pdf/md
/// paths: typst arenas retain freed pages, so in-process conversion of
/// image-heavy documents ratchets the parent's RSS up permanently. A child
/// process returns every byte to the OS on exit. Overridable for
/// experiments via `XXUN_BIG_BYTES`.
pub(crate) fn big_file_bytes() -> u64 {
    std::env::var("XXUN_BIG_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16 * 1024 * 1024)
}

/// Convert a single file. Pure: no global state beyond the shared engines.
pub fn convert_one(ctx: &RunCtx, input: &InputFile) -> anyhow::Result<ConvertOutcome> {
    let _ = accurate::word::take_code_page_note();
    let _ = xxun_ppt::take_placed_loose_text();
    let _ = xxun_rtf::doc::take_math_not_read();
    let mut result = convert_to_output(ctx, input);
    // The code page decided for text the file does not label is part of
    // what was done to it, whichever route read it. A salvage by a bundled
    // engine did not use it and does not claim it.
    if let (Ok(ConvertOutcome::Converted(_, note)), Some(decided)) = (&mut result, accurate::word::take_code_page_note()) {
        match note {
            Some(note) if note.contains("salvaged") || note.contains("isolated subprocess") => {}
            Some(note) => *note = format!("{note}; {decided}"),
            None => *note = Some(decided),
        }
    }
    // Text a deck held outside its drawing and the reader placed on the
    // slide (Sprints/S39): said, because the place was the reader's choice.
    let placed = xxun_ppt::take_placed_loose_text();
    if let (Ok(ConvertOutcome::Converted(_, note)), true) = (&mut result, placed > 0) {
        let said = format!("{placed} text block(s) outside the drawing placed as placeholders");
        match note {
            Some(note) if !note.is_empty() => *note = format!("{note}; {said}"),
            _ => *note = Some(said),
        }
    }
    // Equations of an RTF file whose markup could not be rebuilt: their
    // characters are in the text, and the note says how many (Sprints/S40).
    let unread = xxun_rtf::doc::take_math_not_read();
    if let (Ok(ConvertOutcome::Converted(_, note)), true) = (&mut result, unread > 0) {
        let said = format!("{unread} equation(s) kept as their characters only");
        match note {
            Some(note) if !note.is_empty() => *note = format!("{note}; {said}"),
            _ => *note = Some(said),
        }
    }
    if result.is_err() {
        // A conversion that fails midway must not leave a partial output
        // behind: a resumed run skips any existing output as done.
        if let Some(out) = ctx.outputs.get(&input.path) {
            let _ = std::fs::remove_file(out);
        }
    }
    result
}

/// What a file is, for a note.
fn what_it_is(format: &str) -> &'static str {
    match format {
        "doc" => "a Word 97-2003 document",
        "docx" => "a Word document (.docx)",
        "rtf" => "an RTF file",
        "xls" => "an Excel 97-2003 workbook",
        "xlsx" => "an Excel workbook (.xlsx)",
        "ppt" => "a PowerPoint 97-2003 presentation",
        "pptx" => "a PowerPoint presentation (.pptx)",
        "pdf" => "a PDF",
        "odt" => "an OpenDocument text (.odt)",
        "ods" => "an OpenDocument spreadsheet (.ods)",
        "odp" => "an OpenDocument presentation (.odp)",
        _ => "a file",
    }
}

/// The formats a target that converts one family takes, as
/// `discover::format_of` names them: a Word 97-2003 document under any
/// name — WPS Office names a `.wps` — and an OpenDocument text are
/// documents, an `.ods` a workbook (Sprints/S49, S50), an `.odp` a deck
/// (Sprints/S51).
fn family(target: Target) -> &'static [&'static str] {
    match target {
        Target::Docx => &["doc", "rtf", "odt"],
        Target::Xlsx => &["xls", "ods"],
        Target::Pptx => &["ppt", "pps", "pot", "odp"],
        Target::Pdf | Target::Md => &[],
    }
}

/// Does a target that converts one family take the file? By what it is,
/// and else by its name: what the bytes name nothing of this crate is
/// still judged by its extension, and skipped with the message it always had.
fn of_the_family(target: Target, format: &str, path: &std::path::Path) -> bool {
    family(target).contains(&format) || target.accepts().contains(&crate::discover::ext_of(path).unwrap_or_default().as_str())
}

/// A file whose name lies about what it is (Sprints/S48): `format` is what
/// its bytes say (`discover::format_of`). One that already is what the
/// target makes is written as it is, byte for byte. For a target that
/// converts one family, a file of another family is skipped with what it
/// is, where the reader went by the name and failed the file or rebuilt
/// it from its text. `None`: the file goes on as its name says.
fn a_name_that_lies(ctx: &RunCtx, input: &InputFile, format: &str) -> anyhow::Result<Option<ConvertOutcome>> {
    let named = crate::discover::ext_of(&input.path).unwrap_or_default();
    if named == format || !crate::discover::FORMATS.contains(&format) {
        return Ok(None);
    }
    let out = ctx.outputs.get(&input.path).cloned().context("internal: missing precomputed output path")?;
    if format == ctx.target.ext() {
        let bytes = std::fs::read(&input.path).with_context(|| format!("reading {}", input.path.display()))?;
        // A macro-enabled package or a template is not what the target's
        // name says: Word and Excel refuse one under `.docx` or `.xlsx`.
        if let Some(kind) = not_the_plain_package(&bytes, format) {
            return Ok(Some(ConvertOutcome::Skipped(
                out,
                format!("{} is {kind} named .{named}: not copied as .{format}, which the applications refuse to open it under; give it its own extension", input.path.display()),
            )));
        }
        write_out(&out, &bytes)?;
        return Ok(Some(ConvertOutcome::Converted(out, Some(format!("copied as it is: {} named .{named}", what_it_is(format))))));
    }
    let what_the_target_makes = match ctx.target {
        Target::Docx => "a Word document",
        Target::Xlsx => "a workbook",
        Target::Pptx => "a PowerPoint presentation",
        // Every family is an input of these.
        Target::Pdf | Target::Md => return Ok(None),
    };
    if family(ctx.target).contains(&format) {
        return Ok(None);
    }
    Ok(Some(ConvertOutcome::Skipped(
        out,
        format!("{} is {}, not {what_the_target_makes}: this target makes .{} from .{}", input.path.display(), what_it_is(format), ctx.target.ext(), ctx.target.accepts().join(", .")),
    )))
}

/// What a package is where it is not the plain document, workbook or
/// presentation its family's extension names: by the content type of its
/// main part. `None`: it is the plain one, or not a package that says.
fn not_the_plain_package(bytes: &[u8], format: &str) -> Option<&'static str> {
    use std::io::Read;
    let plain = match format {
        "docx" => "wordprocessingml.document.main+xml",
        "xlsx" => "spreadsheetml.sheet.main+xml",
        "pptx" => "presentationml.presentation.main+xml",
        _ => return None,
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut types = String::new();
    zip.by_name("[Content_Types].xml").ok()?.take(4 << 20).read_to_string(&mut types).ok()?;
    if types.contains(plain) {
        None
    } else if types.contains("macroEnabled") {
        Some("a macro-enabled package")
    } else if types.contains("template.main+xml") {
        Some("a template")
    } else {
        // Nothing this crate knows the name of: copied as before.
        None
    }
}

fn convert_to_output(ctx: &RunCtx, input: &InputFile) -> anyhow::Result<ConvertOutcome> {
    let out = ctx
        .outputs
        .get(&input.path)
        .cloned()
        .context("internal: missing precomputed output path")?;

    if !ctx.force && out.exists() {
        return Ok(ConvertOutcome::Skipped(out, "output exists".into()));
    }

    // Memory admission happens in the scheduler (see `run`): big-file
    // conversions hold a budget slot for their whole runtime.

    // A drawing has one route: a PDF page of its size (Sprints/S35). It is
    // always converted in a child with a time limit: a drawing that refers
    // to itself overflows the reader's stack and one with a looping
    // gradient never ends, and either would take the whole run with it.
    if vector::is_vector(&crate::discover::ext_of(&input.path).unwrap_or_default()) {
        if ctx.target != Target::Pdf {
            return Ok(ConvertOutcome::Skipped(out, "an SVG converts to PDF only: xxun pdf <file>".into()));
        }
        if std::env::var_os("XXUN_IN_SUBPROCESS").is_some_and(|v| v == "1") {
            let report = vector::svg_to_pdf(&input.path, &out, ctx.cfg.outside_pictures)?;
            return Ok(ConvertOutcome::Converted(out, Some(report.to_string())));
        }
        return convert_in_subprocess(ctx, input, &out, false, Some(vector_time_limit()));
    }

    // What the file is, where its name says otherwise (Sprints/S48).
    let format = crate::discover::format_of(&input.path)?;
    if let Some(outcome) = a_name_that_lies(ctx, input, &format)? {
        return Ok(outcome);
    }

    match ctx.target {
        Target::Docx => {
            if !of_the_family(ctx.target, &format, &input.path) {
                if let Err(e) = to_docx::ensure_input_ext(&input.path, ctx.target.accepts()) {
                    return Ok(ConvertOutcome::Skipped(out, e.to_string()));
                }
            }
            // Word is read by wordcraft unless the bundled engine is asked
            // for by name. A file wordcraft refuses is salvaged by that
            // engine — the content without the formatting or the page —
            // and says so; accurate mode and a strict run fail it instead.
            if ctx.cfg.fast {
                if format == "rtf" {
                    anyhow::bail!("the bundled engine does not make a .docx of an RTF file; without --fast-mode it converts");
                }
                // It takes a file by its name: a document under another
                // name — a `.wps` — and an OpenDocument one are read by the
                // engine that goes by the bytes.
                if format == "doc" && ctx.target.accepts().contains(&crate::discover::ext_of(&input.path).unwrap_or_default().as_str()) {
                    to_docx::doc_to_docx(&input.path, &out, &ctx.cfg)?;
                    return Ok(ConvertOutcome::Converted(out, None));
                }
            }
            match accurate::word::doc_to_docx(&input.path, &out, &ctx.cfg) {
                Ok(report) => Ok(ConvertOutcome::Converted(out, Some(report.to_string()))),
                Err(reason) if ctx.cfg.accurate || ctx.cfg.strict => Err(reason),
                Err(reason) => {
                    to_docx::doc_to_docx(&input.path, &out, &ctx.cfg).with_context(|| format!("the Word engine refused the file: {reason:#}"))?;
                    Ok(ConvertOutcome::Converted(out, Some(salvaged("formatting and page not kept", &reason))))
                }
            }
        }
        Target::Xlsx => {
            if !of_the_family(ctx.target, &format, &input.path) {
                if let Err(e) = to_docx::ensure_input_ext(&input.path, ctx.target.accepts()) {
                    return Ok(ConvertOutcome::Skipped(out, e.to_string()));
                }
            }
            // gridcraft keeps the formatting and, with what this crate puts
            // on its workbook, the objects (Sprints/S05). `--fast-mode` is
            // the bundled pair; without a flag they convert what gridcraft
            // refuses (Excel 5/95, a damaged compound file), and the note
            // says so.
            // An OpenDocument spreadsheet has no bundled engine: the one
            // engine reads it (Sprints/S49).
            if ctx.cfg.fast && format != "ods" {
                return Ok(ConvertOutcome::Converted(out.clone(), Some(to_xlsx::xls_to_xlsx(&input.path, &out)?.to_string())));
            }
            match accurate::sheets::xls_to_xlsx(&input.path, &out) {
                Ok(report) => Ok(ConvertOutcome::Converted(out, Some(report.to_string()))),
                Err(reason) if ctx.cfg.accurate || ctx.cfg.strict => Err(reason),
                Err(reason) => {
                    let report = to_xlsx::xls_to_xlsx(&input.path, &out).with_context(|| format!("the workbook engine refused the file: {reason:#}"))?;
                    Ok(ConvertOutcome::Converted(out, Some(format!("{}; {report}", salvaged("by the bundled engines, formatting kept where they read it", &reason)))))
                }
            }
        }
        Target::Pptx => {
            if !of_the_family(ctx.target, &format, &input.path) {
                if let Err(e) = to_docx::ensure_input_ext(&input.path, ctx.target.accepts()) {
                    return Ok(ConvertOutcome::Skipped(out, e.to_string()));
                }
            }
            let report = if ctx.cfg.accurate {
                accurate::deck::ppt_to_pptx(&input.path, &out, &ctx.cfg)?.to_string()
            } else {
                to_pptx::ppt_to_pptx(&input.path, &out, &ctx.cfg)?.to_string()
            };
            Ok(ConvertOutcome::Converted(out, Some(report)))
        }
        Target::Pdf | Target::Md => {
            // A PDF is no input of the Markdown target (README); said as
            // what it is, where anydoc's message named a function of its own.
            // The names WPS Office gives its files are other programs' too
            // (Microsoft Works wrote `.wps`): one whose bytes are no Office
            // file is skipped, as `docx`, `xlsx` and `pptx` skip it.
            if matches!(format.as_str(), "wps" | "et" | "dps") {
                return Ok(ConvertOutcome::Skipped(out, format!("{} is not an Office file under a WPS Office name: nothing this target reads", input.path.display())));
            }
            if ctx.target == Target::Md && format == "pdf" {
                return Ok(ConvertOutcome::Skipped(out, format!("{} is a PDF: this target reads documents, workbooks and decks", input.path.display())));
            }
            // Only the top-level process isolates big files; a child that
            // re-ran this path would fork itself recursively.
            let in_subprocess =
                std::env::var_os("XXUN_IN_SUBPROCESS").is_some_and(|v| v == "1");
            // A workbook in IR mode is not sent to a child: it holds nothing
            // of the typesetter's, its task pool answers for its memory, and
            // its report is worth reading in the parent.
            let streamed_sheets = ctx.cfg.ir && to_md::is_workbook(&format);
            if input.size > big_file_bytes() && !in_subprocess && !streamed_sheets {
                return convert_in_subprocess(ctx, input, &out, false, None);
            }
            // Deck inputs (.ppt/.pptx/.pps/.pot) become slide pages;
            // documents keep the doc/docx renderer.
            let is_deck = matches!(format.as_str(), "ppt" | "pptx" | "pps" | "pot");
            // An OpenDocument presentation has a reader of its own, and no
            // typesetter's: without `--fast-mode` its slides are drawn
            // (Sprints/S51); with it the file is typeset as a document.
            let is_odp = format == "odp";
            let is_deck = is_deck || is_odp;
            let is_word = matches!(format.as_str(), "doc" | "docx" | "rtf" | "odt");
            let is_sheets = to_md::is_workbook(&format);
            match (ctx.target, is_deck && !is_odp) {
                // A Word document keeps its pages, a workbook is printed as
                // the application would print it — its paper, its page
                // breaks, its cells as formatted — and a deck is rendered
                // slide by slide (Sprints/S10, S18, S23), unless the
                // typeset PDF is asked for by name. A file its engine
                // refuses is salvaged by the typeset path, in a child
                // process: the reader behind it can take the whole process
                // down on a hostile file, a sheet typeset as one table can
                // take gigabytes, and one file's salvage must not cost the
                // batch. Accurate mode and a strict run fail the file
                // instead.
                (Target::Pdf, _) if !ctx.cfg.fast && (is_deck || is_word || is_sheets) => {
                    let (engine, not_kept) = if is_word {
                        ("the Word engine", "typeset, not on the document's pages")
                    } else if is_deck {
                        ("the slide engine", "typeset pages, not the slides as drawn")
                    } else {
                        ("the print engine", "typeset as a table, not printed as the sheet")
                    };
                    let typeset = |out: &std::path::Path| -> anyhow::Result<PathBuf> {
                        if is_deck && !is_odp {
                            to_pdf_deck::deck_to_pdf(&input.path, out, &ctx.cfg, &to_pdf::TypstEnv::shared())?;
                            Ok(out.to_path_buf())
                        } else {
                            typeset_pdf(&input.path, out, &format)
                        }
                    };
                    let laid_out = if is_word {
                        accurate::word::doc_to_pdf(&input.path, &out).map(|report| report.to_string())
                    } else if is_deck {
                        accurate::deck::deck_to_pdf(&input.path, &out, &ctx.cfg).map(|report| report.to_string())
                    } else {
                        accurate::sheets::workbook_to_pdf(&input.path, &out).map(|report| report.to_string())
                    };
                    match laid_out {
                        Ok(note) => Ok(ConvertOutcome::Converted(out, Some(note))),
                        Err(reason) if ctx.cfg.accurate || ctx.cfg.strict => Err(reason),
                        Err(reason) if in_subprocess => {
                            let typeset = typeset(&out).with_context(|| format!("{engine} refused the file: {reason:#}"))?;
                            Ok(ConvertOutcome::Converted(typeset, Some(salvaged(not_kept, &reason))))
                        }
                        Err(reason) => {
                            let _ = std::fs::remove_file(&out);
                            match convert_in_subprocess(ctx, input, &out, true, None).with_context(|| format!("{engine} refused the file: {reason:#}"))? {
                                ConvertOutcome::Converted(path, _) => Ok(ConvertOutcome::Converted(path, Some(salvaged(not_kept, &reason)))),
                                other => Ok(other),
                            }
                        }
                    }
                }
                (Target::Pdf, true) => {
                    let report = to_pdf_deck::deck_to_pdf(&input.path, &out, &ctx.cfg, &to_pdf::TypstEnv::shared())?.to_string();
                    Ok(ConvertOutcome::Converted(out, Some(report)))
                }
                (Target::Pdf, false) => Ok(ConvertOutcome::Converted(typeset_pdf(&input.path, &out, &format)?, None)),
                (Target::Md, _) => {
                    if ctx.cfg.ir {
                        let report = to_md::to_markdown_via_ir(&input.path, &out, &ctx.media_root, &ctx.cfg, &format)?;
                        if let Some(stream) = report.stream() {
                            ctx.streamed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((input.path.clone(), stream.clone()));
                        }
                        log::debug!("{}: {}", input.path.display(), report);
                        return Ok(ConvertOutcome::Converted(out, Some(report.to_string())));
                    }
                    let n = to_md::to_markdown_with_media(&input.path, &out, &ctx.media_root, &format)?;
                    let note = (n > 0).then(|| format!("{n} media file(s)"));
                    Ok(ConvertOutcome::Converted(out, note))
                }
                (Target::Docx | Target::Xlsx | Target::Pptx, _) => unreachable!(),
            }
        }
    }
}

/// Another input's finished output, moved out of a child's way; put back
/// when the child is done, whatever became of it. (Anything left under the
/// name by then is a failed child's remains: a child that succeeded has had
/// its output renamed already.)
struct PutBack {
    aside: PathBuf,
    place: PathBuf,
}

impl Drop for PutBack {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.place);
        let _ = std::fs::rename(&self.aside, &self.place);
    }
}

/// Re-exec ourselves for one big file with a single worker; the parent
/// holds its memory reservation for the child's lifetime, bounding how many
/// children run at once.
///
/// `typeset` asks the child for the bundled engines whatever this run's
/// mode: the salvage of a Word file its own engine refused.
fn convert_in_subprocess(
    ctx: &RunCtx,
    input: &InputFile,
    out: &std::path::Path,
    typeset: bool,
    guarded: Option<std::time::Duration>,
) -> anyhow::Result<ConvertOutcome> {
    let exe = std::env::current_exe().context("locating own executable")?;
    let final_dir = out.parent().context("output path without parent")?;
    // A guarded child (a drawing) writes into a folder of its own: many
    // run at once, and each one's note and output must be its own.
    let own_dir = match guarded {
        Some(_) => {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let dir = final_dir.join(format!(".xxun-child-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            Some(dir)
        }
        None => None,
    };
    let _cleanup = own_dir.as_ref().map(|dir| RemoveDir(dir.clone()));
    let out_dir = own_dir.as_deref().unwrap_or(final_dir);
    // The child names its output <stem>.<ext>. In a shared folder that is
    // also the final name of the first input with this stem (`case05.ppt`
    // beside `case05.pptx`): one child would write over the other's
    // finished output, and the rename below would then carry it off. So
    // inputs that share a stem take turns, and an output already standing
    // under that name steps aside while the child runs.
    let produced = out_dir.join(format!("{}.{}", crate::naming::sanitize_stem(&input.stem), ctx.target.ext()));
    let _turn = match own_dir {
        Some(_) => None,
        None => {
            static TURNS: [std::sync::Mutex<()>; 16] = [const { std::sync::Mutex::new(()) }; 16];
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&produced, &mut hasher);
            let turn = &TURNS[(std::hash::Hasher::finish(&hasher) % 16) as usize];
            Some(turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
        }
    };
    let _aside = if own_dir.is_none() && produced != out && produced.exists() {
        let aside = out_dir.join(format!(".xxun-aside-{}-{}", std::process::id(), produced.file_name().and_then(|n| n.to_str()).unwrap_or("output")));
        std::fs::rename(&produced, &aside).with_context(|| format!("moving {} aside", produced.display()))?;
        Some(PutBack { aside, place: produced.clone() })
    } else {
        None
    };
    let subcmd = match ctx.target {
        Target::Pdf => "pdf",
        Target::Md => "md",
        Target::Docx | Target::Xlsx | Target::Pptx => {
            unreachable!("in-process targets never take the subprocess path")
        }
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.env("XXUN_IN_SUBPROCESS", "1")
        .arg(subcmd)
        .arg(&input.path)
        .arg("-o").arg(out_dir)
        .arg("--nthread").arg("1")
        .arg("--batch").arg("1")
        .arg("--mem-limit").arg(ctx.cfg.mem_limit_gb.to_string())
        .arg("--force")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    if ctx.target == Target::Md {
        cmd.arg("--media-path").arg(&ctx.media_root);
    }
    // The child converts as this run was told to.
    if ctx.cfg.ir {
        cmd.arg("--ir-mode");
        let comments = match ctx.cfg.comments {
            crate::render::markdown::CommentPlacement::Inline => "inline",
            crate::render::markdown::CommentPlacement::End => "end",
            crate::render::markdown::CommentPlacement::Both => "both",
            crate::render::markdown::CommentPlacement::Off => "off",
        };
        cmd.arg("--md-comments").arg(comments);
    }
    if typeset || ctx.cfg.fast {
        cmd.arg("--fast-mode");
    } else if ctx.cfg.accurate {
        cmd.arg("--accurate-mode");
    }
    cmd.arg("--dpi").arg(ctx.cfg.dpi.to_string());
    if let Some(code_page) = ctx.cfg.codepage {
        cmd.arg("--codepage").arg(code_page.to_string());
    }
    if ctx.cfg.outside_pictures {
        cmd.arg("--outside-pictures");
    }
    cmd.arg("--pdf-dpi").arg(ctx.cfg.pdf_dpi.to_string());
    // A strict run stays strict in the child: the `safe` profile is the
    // strict one, and the flags above already set what else it would.
    if ctx.cfg.strict {
        cmd.arg("--profile").arg("safe");
    }
    for _ in 0..ctx.cfg.verbose {
        cmd.arg("-v");
    }
    if let Some(log_file) = &ctx.cfg.log_file {
        cmd.arg("--log-file").arg(log_file);
    }
    let result = match guarded {
        None => cmd.output().with_context(|| format!("spawning subprocess for {}", input.path.display()))?,
        Some(limit) => {
            let mut child = cmd.spawn().with_context(|| format!("spawning subprocess for {}", input.path.display()))?;
            let started = std::time::Instant::now();
            loop {
                if child.try_wait().context("waiting for the subprocess")?.is_some() {
                    break child.wait_with_output().context("reading the subprocess")?;
                }
                if started.elapsed() > limit {
                    let _ = child.kill();
                    let _ = child.wait();
                    anyhow::bail!("the reader did not finish in {} s (a filter over a large area, or a drawing that refers to itself)", limit.as_secs());
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    };
    #[cfg(unix)]
    if guarded.is_some() {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = result.status.signal() {
            anyhow::bail!("the reader crashed (signal {signal}): a drawing that refers to itself overflows its stack");
        }
    }
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let why = stderr
            .lines()
            .rev()
            .find(|l| l.contains("FAILED") || l.starts_with("error:"))
            .unwrap_or("subprocess failed")
            .to_string();
        // A drawing's child says `FAILED <path>: <reason>`; this run says the
        // first two itself.
        let why = match guarded {
            Some(_) => why.trim_start().strip_prefix("FAILED ").and_then(|rest| rest.strip_prefix(&format!("{}: ", input.path.display()))).map(str::to_string).unwrap_or(why),
            None => why,
        };
        return Err(anyhow::anyhow!("{why}"));
    }
    // The child names its output <stem>.<ext>; align it with the parent's
    // collision-resolved name (same directory, so md-relative media links
    // stay valid).
    if produced != out && produced.exists() {
        std::fs::rename(&produced, out).with_context(|| {
            format!("renaming {} -> {}", produced.display(), out.display())
        })?;
    }
    // The child's own note — what it converted and how — is relayed: it is
    // the last quoted field of the last row of the timing log it wrote.
    let child_note = std::fs::read_to_string(out_dir.join(".timing.csv"))
        .ok()
        .and_then(|log| log.lines().last().and_then(|last| last.rsplit('"').nth(1).map(str::to_string)))
        .filter(|note| !note.is_empty())
        .unwrap_or_else(|| "converted".into());
    // Every drawing is converted in a child: saying so each time says nothing.
    let note = if guarded.is_some() { child_note } else { format!("{child_note}; isolated subprocess") };
    Ok(ConvertOutcome::Converted(out.to_path_buf(), Some(note)))
}

/// A document typeset afresh by the in-process engine: the content on the
/// template's page.
fn typeset_pdf(input: &std::path::Path, out: &std::path::Path, format: &str) -> anyhow::Result<PathBuf> {
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let doc = to_docx::parse_model(input, &bytes, format)?;
    let pdf = to_pdf::model_to_pdf(&doc, &to_pdf::TypstEnv::shared())?;
    write_out(out, &pdf)?;
    Ok(out.to_path_buf())
}

/// How long a drawing's reader may take: 20 s, or `XXUN_VECTOR_SECONDS`.
fn vector_time_limit() -> std::time::Duration {
    let seconds = std::env::var("XXUN_VECTOR_SECONDS").ok().and_then(|value| value.parse().ok()).unwrap_or(20);
    std::time::Duration::from_secs(seconds)
}

/// Removes a child's own folder when its conversion is over, however it ended.
struct RemoveDir(PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The note of a file its own engine refused and the bundled one converted:
/// what was not kept, and the reason in one line.
fn salvaged(not_kept: &str, reason: &anyhow::Error) -> String {
    let why = format!("{reason:#}");
    let why = why.rsplit(": ").next().unwrap_or(&why);
    format!("salvaged: {not_kept} ({})", why.chars().take(120).collect::<String>())
}

/// Per-file timing log for batch analysis: `.timing.csv` in the output dir.
fn write_timing_csv(out_dir: &std::path::Path, results: &[sched::JobResult]) {
    let path = out_dir.join(".timing.csv");
    let mut csv = String::from("status,ms,size_bytes,ended_at_ms,path,note\n");
    for r in results {
        let (status, note) = match &r.status {
            sched::Status::Done { note, .. } => ("done", note.clone().unwrap_or_default()),
            sched::Status::Skipped { why, .. } => ("skipped", why.clone()),
            sched::Status::Failed(why) => ("failed", why.clone()),
        };
        // crude CSV quoting: wrap in quotes and escape embedded quotes
        let note = format!("\"{}\"", note.replace('"', "\"\""));
        let path = format!("\"{}\"", r.input.path.display().to_string().replace('"', "\"\""));
        csv.push_str(&format!(
            "{},{},{},{},{},{}\n",
            status,
            r.duration.as_millis(),
            r.input.size,
            r.ended_at_ms,
            path,
            note
        ));
    }
    if let Err(e) = std::fs::write(&path, csv) {
        log::debug!("timing csv: {e}");
    }
}

pub(crate) fn write_out(out: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, bytes).with_context(|| format!("writing {}", out.display()))
}
