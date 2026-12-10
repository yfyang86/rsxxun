//! xxun: batch document conversion built on `anydoc` (parsing) and
//! `office_oxide` (doc→docx), with an in-process `typst` engine for PDF.
//!
//! Pure Rust end to end: no LibreOffice, no Java, no OCR, no LLM. Images
//! are copied byte-for-byte.

pub mod cli;
pub mod discover;
pub mod imgsize;
pub mod ir;
pub mod logging;
pub mod memseq;
pub mod naming;
pub mod pipeline;
pub mod render;
pub mod sched;
pub mod tasks;

use anyhow::Context;

/// Run one CLI invocation. Returns the process exit code.
pub fn run(cli: cli::Cli) -> anyhow::Result<i32> {
    let (target, args) = match &cli.command {
        cli::Command::Docx(a) => (pipeline::Target::Docx, a),
        cli::Command::Xlsx(a) => (pipeline::Target::Xlsx, a),
        cli::Command::Pptx(a) => (pipeline::Target::Pptx, a),
        cli::Command::Pdf(a) => (pipeline::Target::Pdf, a),
        cli::Command::Md(a) => (pipeline::Target::Md, a),
    };
    let failed = pipeline::run(target, args).context("batch run failed")?;
    Ok(if failed > 0 { 1 } else { 0 })
}
