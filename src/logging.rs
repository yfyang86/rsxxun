//! Logging: levels, and where the lines go.
//!
//! The `log` crate is a facade only. Until this module installs a logger,
//! every `log::warn!` in xxun goes nowhere. One logger, two sinks:
//!
//! | | the terminal (stderr) | `--log-file` |
//! |---|---|---|
//! | level | `warn` by default; `-v` info, `-vv` debug, `-vvv` trace; `RUST_LOG` when there is no `-v` | `--log-level`, `debug` by default |
//! | line | `[INFO] message` | `2026-11-24T11:07:02Z INFO tasks book.xlsx: message` |
//!
//! What each level is for, each one everything the one before it says:
//!
//! - **error**: a file failed, a batch could not be rendered, the pool
//!   stopped (the end-of-run summary says it too).
//! - **warn**: a fallback to another reader, a step down the ladder.
//! - **info**: the life of a long task — progress every few seconds while
//!   rows are written, the report of each conversion that took 5 s or
//!   more, stepped down, or did not end well — and a run ended.
//! - **debug**: every batch once it is written (rows, cells, bytes); a
//!   pool started and its model loaded; every file's note and every report.
//! - **trace**: each batch's way through the pool: taken by which thread,
//!   rendered in how long, back in the writer's hands after how long a
//!   wait. The waits are back-pressure, one batch at a time.
//!
//! The end-of-run summary and the per-file timing log are not log lines:
//! they are the report, and they are printed whatever the level.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How much is said. `Off` silences a sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    /// `error`, `warn`, `info`, `debug`, `trace` or `off`, in any case.
    pub fn parse(text: &str) -> Option<Level> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Level::Off),
            "error" => Some(Level::Error),
            "warn" | "warning" => Some(Level::Warn),
            "info" => Some(Level::Info),
            "debug" => Some(Level::Debug),
            "trace" => Some(Level::Trace),
            _ => None,
        }
    }

    fn of(level: log::Level) -> Level {
        match level {
            log::Level::Error => Level::Error,
            log::Level::Warn => Level::Warn,
            log::Level::Info => Level::Info,
            log::Level::Debug => Level::Debug,
            log::Level::Trace => Level::Trace,
        }
    }
}

/// What the terminal shows. A plain level, or `RUST_LOG`'s form: directives
/// separated by commas, each a level for everything or `target=level` for
/// one module and the modules under it (`xxun::tasks=trace,info`).
#[derive(Debug, Clone)]
pub struct Console {
    everywhere: Level,
    by_target: Vec<(String, Level)>,
}

impl Console {
    pub fn level(level: Level) -> Console {
        Console { everywhere: level, by_target: Vec::new() }
    }

    /// Parses `RUST_LOG`. What does not parse is ignored, as in env_logger.
    pub fn from_env(text: &str, fallback: Level) -> Console {
        let mut console = Console::level(fallback);
        for directive in text.split(',') {
            let directive = directive.trim();
            if directive.is_empty() {
                continue;
            }
            match directive.split_once('=') {
                Some((target, level)) => {
                    // A directive for no module in particular says nothing.
                    if let Some(level) = Level::parse(level)
                        && !target.trim().is_empty()
                    {
                        console.by_target.push((target.trim().to_string(), level));
                    }
                }
                None => {
                    if let Some(level) = Level::parse(directive) {
                        console.everywhere = level;
                    }
                }
            }
        }
        console
    }

    /// The level a record of `target` needs to reach the terminal.
    fn level_for(&self, target: &str) -> Level {
        self.by_target
            .iter()
            .filter(|(prefix, _)| target == prefix || target.starts_with(&format!("{prefix}::")))
            .map(|(_, level)| *level)
            .max()
            .unwrap_or(self.everywhere)
    }
}

/// Where the lines go.
#[derive(Debug, Clone)]
pub struct Config {
    pub console: Console,
    /// The file, and the level from which it is written.
    pub file: Option<(PathBuf, Level)>,
}

struct Logger {
    console: Console,
    file: Option<(Mutex<BufWriter<File>>, Level)>,
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let level = Level::of(metadata.level());
        self.console.level_for(metadata.target()) >= level
            || self.file.as_ref().is_some_and(|(_, file_level)| *file_level >= level)
    }

    fn log(&self, record: &log::Record) {
        let level = Level::of(record.level());
        if self.console.level_for(record.target()) >= level {
            let _ = writeln!(std::io::stderr(), "[{}] {}", record.level(), record.args());
        }
        if let Some((file, file_level)) = &self.file
            && *file_level >= level
        {
            let mut line = format!("{} {} {}", timestamp_now(), record.level(), record.target());
            if let Some(name) = std::thread::current().name() {
                line.push(' ');
                line.push_str(name);
            }
            let mut file = file.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = writeln!(file, "{line}: {}", record.args());
        }
    }

    fn flush(&self) {
        if let Some((file, _)) = &self.file {
            let _ = file.lock().unwrap_or_else(std::sync::PoisonError::into_inner).flush();
        }
    }
}

/// Installs the logger. `Ok(false)` when one is installed already (a
/// process logs through the first configuration it was given).
pub fn init(config: Config) -> anyhow::Result<bool> {
    let file = match &config.file {
        Some((path, level)) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|e| anyhow::anyhow!("creating the log directory {}: {e}", parent.display()))?;
            }
            let file = open_append(path).map_err(|e| anyhow::anyhow!("opening the log file {}: {e}", path.display()))?;
            Some((Mutex::new(BufWriter::with_capacity(64 * 1024, file)), *level))
        }
        None => None,
    };
    match log::set_boxed_logger(Box::new(Logger { console: config.console, file })) {
        Ok(()) => {
            log::set_max_level(log::LevelFilter::Trace);
            log::info!("xxun logging started");
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

/// The log is appended to: a resumed run continues the same file. Private
/// to the user (a log names every file the run touched).
fn open_append(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// `2026-11-24T11:07:02Z`, without a date library: days since the epoch
/// to a civil date (Howard Hinnant's algorithm), the rest is arithmetic.
fn timestamp_now() -> String {
    timestamp(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64))
}

fn timestamp(seconds: i64) -> String {
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (hour, minute, second) = (of_day / 3_600, of_day % 3_600 / 60, of_day % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directive_applies_to_its_module_and_the_modules_under_it() {
        let console = Console::from_env("warn, xxun::tasks=trace, xxun::pipeline::to_md = Debug", Level::Warn);
        assert_eq!(console.level_for("xxun::tasks"), Level::Trace);
        assert_eq!(console.level_for("xxun::tasks::pool"), Level::Trace);
        assert_eq!(console.level_for("xxun::pipeline::to_md"), Level::Debug);
        assert_eq!(console.level_for("xxun::pipeline::to_pdf"), Level::Warn);
        // A module whose name merely starts with the same letters is another module.
        assert_eq!(console.level_for("xxun::tasks_extra"), Level::Warn);
    }

    #[test]
    fn rust_log_takes_a_plain_level_and_forgives_what_does_not_parse() {
        let console = Console::from_env("INFO, nonsense, =debug", Level::Warn);
        assert_eq!(console.everywhere, Level::Info);
        assert!(console.by_target.is_empty());
        assert_eq!(Console::from_env("", Level::Warn).everywhere, Level::Warn);
    }

    #[test]
    fn the_time_stamp_is_civil_utc() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(timestamp(86_399), "1970-01-01T23:59:59Z");
        assert_eq!(timestamp(951_827_696), "2000-02-29T12:34:56Z");
        assert_eq!(timestamp(1_735_689_599), "2024-12-31T23:59:59Z");
        assert_eq!(timestamp(1_735_689_600), "2025-01-01T00:00:00Z");
    }

    #[test]
    fn a_logger_is_installed_once() {
        let _ = log::set_boxed_logger(Box::new(Logger { console: Console::level(Level::Off), file: None }));
        assert!(!init(Config { console: Console::level(Level::Info), file: None }).unwrap());
    }
}
