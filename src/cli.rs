//! Command line: one subcommand per target format, shared tuning flags.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "xxun",
    version,
    about = "Batch document conversion — doc/rtf→docx, xls→xlsx, ppt→pptx, doc/docx/rtf/ppt/pptx/xls/svg→pdf, →markdown(+media).\nPure Rust: no LibreOffice, no Java, no OCR, no LLM. Converted documents keep their pictures byte-for-byte.",
    after_help = "Old files in Chinese, Japanese, Korean or another non-Western code page: see --codepage and docs/encodings.md\n(https://github.com/yfyang86/xxun/blob/dev/docs/encodings.md).\nSVG drawings: what `xxun pdf file.svg` does is in docs/drawings.md\n(https://github.com/yfyang86/xxun/blob/dev/docs/drawings.md)."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Convert legacy Word .doc (97-2003, 6.0/95) and .rtf files to .docx; so an .odt, and a .wps that WPS Writer saved as a Word document
    Docx(ConvertArgs),
    /// Convert legacy Excel 97-2003 .xls workbooks to .xlsx; a .et WPS Spreadsheets saved so as the workbook it is, an .ods for its data
    Xlsx(ConvertArgs),
    /// Convert legacy PowerPoint 97-2003 .ppt decks to .pptx; a .dps WPS Presentation saved so as the deck it is; so an .odp, at the content level
    Pptx(ConvertArgs),
    /// Convert .doc/.docx/.rtf, .ppt/.pptx and .xls to PDF; and an .svg or .svgz
    /// drawing given by name to one page of its size, text selectable
    Pdf(ConvertArgs),
    /// Convert .doc/.docx/.rtf/.ppt/.pptx to GitHub-Flavored Markdown, extracting media as-is
    Md(ConvertArgs),
}

#[derive(clap::Args, Debug)]
pub struct ConvertArgs {
    /// Input files and/or directories (directories are walked recursively
    /// for .doc/.docx/.rtf/.xls/.ppt)
    #[arg(value_name = "INPUT")]
    pub inputs: Vec<PathBuf>,

    /// Manifest file with one input path per line ('#' starts a comment);
    /// relative paths resolve against the manifest's directory
    #[arg(long, value_name = "FILE")]
    pub input_file: Option<PathBuf>,

    /// Output directory (created when missing; default: ./out)
    #[arg(short, long, value_name = "DIR", default_value = "out")]
    pub output: PathBuf,

    /// Files per scheduling chunk — one worker thread converts a whole
    /// chunk sequentially, freeing per-file memory between files
    #[arg(long, value_name = "N")]
    pub batch: Option<usize>,

    /// Worker threads
    #[arg(long, value_name = "N")]
    pub nthread: Option<usize>,

    /// Global memory budget in GB, 1..=512; each worker gets an equal share
    /// enforced as a hard per-document parse limit
    #[arg(long, value_name = "GB")]
    pub mem_limit: Option<u64>,

    /// Root directory for extracted media (md target). Each document's
    /// assets land in an auto-named sub-folder {stem}_{content-hash8}.
    /// Default: <output>/media
    #[arg(long, value_name = "DIR")]
    pub media_path: Option<PathBuf>,

    /// Resolution of the slide artwork in deck → PDF output, in dots per
    /// inch (36..=600). Each page is a rendered picture under a layer of
    /// selectable text, so file size and memory grow with the square of
    /// this value
    #[arg(long, value_name = "DPI", default_value_t = 150.0, value_parser = pdf_dpi)]
    pub pdf_dpi: f64,

    /// The code page of 8-bit text that an old file does not label: a
    /// number or a name (936 or gbk, 950 or big5, 932 or shift_jis, 949 or
    /// euc-kr, 1250..1258, 874). For a Word 6.0/95 document that comes out
    /// as accented Latin letters (`ÖÐÎÄ` for Chinese). Text the file does
    /// label is never changed. Without it xxun guesses when there is
    /// enough text, and the note says so. See docs/encodings.md
    #[arg(long, value_name = "NAME", value_parser = code_page)]
    pub codepage: Option<u16>,

    /// Let an SVG drawing read the pictures it names by a path outside its
    /// own folder (`../logo.png`, an absolute path). Without this they are
    /// left out and the note counts them: a drawing is often someone
    /// else's file, and its PDF should not carry pictures from elsewhere
    /// on this disk. A URL is never fetched. See docs/drawings.md
    #[arg(long)]
    pub outside_pictures: bool,

    /// Resolution of the picture of each slide that the Markdown of a deck
    /// carries in --ir-mode, in dots per inch (36..=600; 0 writes none). A
    /// 16:9 slide is 1280 x 720 pixels at 96. (Deck pages under `pdf` have
    /// their own, --pdf-dpi.)
    #[arg(long, value_name = "DPI", default_value_t = 96, value_parser = picture_dpi)]
    pub dpi: u32,

    /// Tuning preset: single | safe | balanced | fast. Explicit flags win.
    #[arg(long, value_name = "NAME")]
    pub profile: Option<Profile>,

    /// Re-convert even when the output file already exists (default skips,
    /// which makes interrupted batches resumable)
    #[arg(long)]
    pub force: bool,

    /// Say more while running: warnings only (default); once for the life
    /// of long tasks and their progress (info); twice for every batch
    /// (debug); three times for every row (trace); or RUST_LOG
    #[arg(short = 'v', action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// Also write the log to this file, every line with its time (the
    /// file is appended to, and private to the user: it names every file
    /// of the run)
    #[arg(long, value_name = "FILE")]
    pub log_file: Option<PathBuf>,

    /// The level written to --log-file: error, warn, info, debug or trace
    #[arg(long, value_name = "LEVEL", default_value = "debug")]
    pub log_level: String,

    /// Convert with the bundled engines only (office_oxide, rxls, the
    /// typeset PDF): the highest throughput and bounded memory, with the
    /// content kept and the layout rebuilt. For Word this gives a .docx
    /// without formatting or page and a PDF typeset afresh on A4, for a
    /// workbook an .xlsx with less of its formatting and no comments, and
    /// a PDF of each sheet as one table; without this flag Word files and
    /// workbooks are read by the engines that keep these
    #[arg(long, conflicts_with = "accurate_mode", conflicts_with = "ir_mode")]
    pub fast_mode: bool,

    /// Convert through the storytold engines only (deckcraft, wordcraft,
    /// gridcraft): shapes, tables and figures keep their position and
    /// formatting, and a file an engine cannot read fails with its reason
    /// instead of being salvaged by a bundled engine. Word files, decks
    /// and workbooks are read by these engines without this flag too,
    /// with the salvage
    #[arg(long, conflicts_with = "ir_mode")]
    pub accurate_mode: bool,

    /// Build Markdown through the common IR (and write the IR as JSON beside
    /// each file). docx is read with wordcraft, a workbook with gridcraft
    /// (every row, each cell's value and formula; xls, xlsx, xlsm, xlsb and
    /// ods, and directory walks take xlsx, xlsm, xlsb and ods), a deck with
    /// deckcraft (each slide: its picture, its shapes in reading order, its
    /// speaker notes; ppt, pps, pot, pptx and the other PowerPoint packages),
    /// every other format with the anydoc reader. A third mode of its own:
    /// fast mode keeps its Markdown until the harness says which reader
    /// gives the better one
    #[arg(long)]
    pub ir_mode: bool,

    /// Where comments appear in Markdown (IR mode): inline as a quote with
    /// the author, in a section at the end, both, or nowhere
    #[arg(long, value_enum, default_value_t = MdComments::Inline)]
    pub md_comments: MdComments,
}

/// `--md-comments`.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MdComments {
    #[default]
    Inline,
    End,
    Both,
    Off,
}

/// Parses `--dpi`: `0` for no picture, else 36 to 600.
fn picture_dpi(value: &str) -> Result<u32, String> {
    let dpi: u32 = value.parse().map_err(|_| format!("`{value}` is not a whole number"))?;
    if dpi == 0 || (36..=600).contains(&dpi) {
        Ok(dpi)
    } else {
        Err(String::from("dots per inch must be 0 (no picture) or between 36 and 600"))
    }
}

/// The code pages `--codepage` takes, with the names each answers to. A
/// number is taken bare or after `cp` or `windows-`.
pub const CODE_PAGES: &[(u16, &str, &[&str])] = &[
    (936, "Simplified Chinese (GBK)", &["gbk", "gb2312", "chinese", "zh-cn"]),
    (950, "Traditional Chinese (Big5)", &["big5", "zh-tw", "zh-hk"]),
    (932, "Japanese (Shift-JIS)", &["shift_jis", "shift-jis", "sjis", "japanese", "ja"]),
    (949, "Korean (UHC)", &["euc-kr", "uhc", "korean", "ko"]),
    (1250, "Central European", &[]),
    (1251, "Cyrillic", &["cyrillic"]),
    (1252, "Western European", &["latin1", "ansi", "western"]),
    (1253, "Greek", &["greek"]),
    (1254, "Turkish", &["turkish"]),
    (1255, "Hebrew", &["hebrew"]),
    (1256, "Arabic", &["arabic"]),
    (1257, "Baltic", &["baltic"]),
    (1258, "Vietnamese", &["vietnamese"]),
    (874, "Thai", &["thai"]),
];

/// What a code page is called in a note: `936 (Simplified Chinese (GBK))`
/// is said as `936, Simplified Chinese (GBK)`.
pub fn code_page_name(code_page: u16) -> &'static str {
    CODE_PAGES.iter().find(|(number, ..)| *number == code_page).map_or("", |(_, name, _)| name)
}

/// Parses `--codepage`: a number or a name of [`CODE_PAGES`].
fn code_page(value: &str) -> Result<u16, String> {
    let asked = value.trim().to_ascii_lowercase();
    let digits = asked.strip_prefix("windows-").or_else(|| asked.strip_prefix("cp")).unwrap_or(&asked);
    let found = CODE_PAGES.iter().find(|(number, _, names)| digits.parse() == Ok(*number) || names.contains(&asked.as_str()));
    found.map(|(number, ..)| *number).ok_or_else(|| {
        let known: Vec<String> = CODE_PAGES
            .iter()
            .map(|(number, _, names)| match names.first() {
                Some(name) => format!("{number} ({name})"),
                None => number.to_string(),
            })
            .collect();
        format!("`{value}` is not a code page xxun reads; one of {}", known.join(", "))
    })
}

/// Parses `--pdf-dpi`.
fn pdf_dpi(value: &str) -> Result<f64, String> {
    let dpi: f64 = value.parse().map_err(|_| format!("`{value}` is not a number"))?;
    if (36.0..=600.0).contains(&dpi) {
        Ok(dpi)
    } else {
        Err(String::from("dots per inch must be between 36 and 600"))
    }
}

/// Tuning presets; every field can still be overridden by its flag.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// One file at a time, one thread, tight limits: for debugging.
    Single,
    /// Two threads, small chunks, strict parsing (partial results are
    /// errors): for untrusted inputs.
    Safe,
    /// The default: threads = min(cores, 8), chunks of 100, 4 GB budget.
    Balanced,
    /// All cores, chunks of 200, 8 GB budget: throughput over caution.
    Fast,
}

/// Fully resolved run configuration after presets and flag overrides.
#[derive(Debug, Clone)]
pub struct RunConfig {
    pub nthread: usize,
    pub batch: usize,
    pub mem_limit_gb: u64,
    pub strict: bool,
    /// Resolution of the rendered slide artwork in deck → PDF (dots per inch).
    pub pdf_dpi: f64,
    /// Resolution of a slide's picture beside the Markdown of a deck in IR
    /// mode, `--dpi` (dots per inch); `0`: no picture.
    pub dpi: u32,
    /// The storytold engines, and no other: a file one of them refuses
    /// fails (`--accurate-mode`).
    pub accurate: bool,
    /// The bundled engines, asked for by name (`--fast-mode`). Without
    /// either flag each kind of file takes its default: wordcraft for Word
    /// deckcraft for decks and gridcraft for workbooks, each
    /// with the bundled engine as salvage.
    pub fast: bool,
    /// Markdown through the common IR (`--ir-mode`).
    pub ir: bool,
    /// Where comments appear in Markdown.
    pub comments: crate::render::markdown::CommentPlacement,
    /// How much the terminal is told (`-v` repeated), and the file the
    /// log is also written to: what a subprocess of this run is told too.
    pub verbose: u8,
    pub log_file: Option<PathBuf>,
    /// The code page of 8-bit text a file does not label (`--codepage`).
    pub codepage: Option<u16>,
    /// A drawing may read pictures outside its folder (`--outside-pictures`).
    pub outside_pictures: bool,
}

impl RunConfig {
    pub fn mem_limit_bytes(&self) -> u64 {
        self.mem_limit_bytes_for(self.nthread)
    }

    /// Per-worker share of the global budget, the hard per-document cap.
    pub fn mem_limit_bytes_for(&self, workers: usize) -> u64 {
        let workers = workers.max(1) as u64;
        (self.mem_limit_gb * 1024 * 1024 * 1024) / workers
    }
}

pub fn resolve(args: &ConvertArgs) -> RunConfig {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let (nthread, batch, mem, strict) = match args.profile {
        Some(Profile::Single) => (1, 1, 1, true),
        Some(Profile::Safe) => (2, 25, 4, true),
        Some(Profile::Fast) => (cores, 200, 8, false),
        None | Some(Profile::Balanced) => (cores.min(8), 100, 4, false),
    };
    let comments = match args.md_comments {
        MdComments::Inline => crate::render::markdown::CommentPlacement::Inline,
        MdComments::End => crate::render::markdown::CommentPlacement::End,
        MdComments::Both => crate::render::markdown::CommentPlacement::Both,
        MdComments::Off => crate::render::markdown::CommentPlacement::Off,
    };
    let mut cfg = RunConfig {
        nthread,
        batch,
        mem_limit_gb: mem,
        strict,
        pdf_dpi: args.pdf_dpi,
        dpi: args.dpi,
        accurate: args.accurate_mode,
        fast: args.fast_mode,
        ir: args.ir_mode,
        comments,
        verbose: args.verbose,
        log_file: args.log_file.clone(),
        codepage: args.codepage,
        outside_pictures: args.outside_pictures,
    };
    if let Some(n) = args.nthread {
        cfg.nthread = n;
    }
    if let Some(b) = args.batch {
        cfg.batch = b;
    }
    if let Some(g) = args.mem_limit {
        cfg.mem_limit_gb = g;
    }
    // Keep the worker count inside the memory budget: assume each worker
    // needs at least ~512 MB of headroom for typst layout arenas.
    let max_by_mem = (cfg.mem_limit_gb * 2).max(1) as usize;
    cfg.nthread = cfg.nthread.clamp(1, max_by_mem).max(1);
    cfg.batch = cfg.batch.max(1);
    cfg.mem_limit_gb = cfg.mem_limit_gb.clamp(1, 512);
    cfg
}
