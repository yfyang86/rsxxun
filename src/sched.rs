//! Chunked worker pool with per-file failure isolation and run statistics.
//!
//! Files are cut into chunks of at most `batch` (shrunk so every thread
//! sees several chunks — see `run_parallel`); each worker takes chunks off
//! a shared counter and converts their files sequentially, so per-file
//! allocations are freed before the next file starts. A panic in one file
//! is caught and recorded as that file's failure; the batch runs on.
//! Callers should feed files **largest-first** (LPT) so long poles start
//! at t=0 and the tail is stealable.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::cli::RunConfig;
use crate::discover::InputFile;

/// What `op` did with one file.
#[derive(Debug)]
pub enum ConvertOutcome {
    /// Converted; output path plus an optional note ("5 media files").
    Converted(PathBuf, Option<String>),
    /// Not converted (output existed, wrong input type, ...); why.
    Skipped(PathBuf, String),
}

#[derive(Debug)]
pub enum Status {
    Done { out: PathBuf, note: Option<String> },
    Skipped { out: PathBuf, why: String },
    Failed(String),
}

#[derive(Debug)]
pub struct JobResult {
    pub input: InputFile,
    pub status: Status,
    pub duration: Duration,
    /// Wall-clock epoch (ms) when this file finished — with the batch start
    /// it yields end-to-end latency (queue + service) for tail analysis.
    pub ended_at_ms: u64,
}

/// Current epoch in milliseconds.
fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Admission callback: returns an opaque guard to hold for the duration of
/// the conversion (typically a memory reservation), or `None` when the
/// file must wait. `block == false` is a probe: `None` defers the file and
/// the worker moves on to other work; `block == true` waits for admission.
pub type Admit<'a> = &'a (dyn Fn(&InputFile, bool) -> Option<Box<dyn Send>> + Send + Sync);

/// Run `op` over `files` with the chunk/thread layout in `cfg`.
///
/// Files a worker cannot currently admit (memory slots full) are deferred
/// to a shared queue instead of blocking it: the worker takes the next
/// chunk of small work and returns to the deferred files at the tail
/// (blocking there, when nothing else remains). Results come back in
/// input order.
pub fn run_parallel<F>(
    files: Vec<InputFile>,
    cfg: &RunConfig,
    op: F,
    admit: Option<Admit<'_>>,
) -> Vec<JobResult>
where
    F: Fn(&InputFile) -> anyhow::Result<ConvertOutcome> + Send + Sync + 'static,
{
    let total = files.len();
    if total == 0 {
        return Vec::new();
    }
    let workers = cfg.nthread.min(total).max(1);
    // `batch` caps the chunk size; shrink further so there are several
    // chunks per thread (work stealing smooths out stragglers: one 25 s
    // table-heavy document must not idle seven threads behind a chunk
    // boundary) — e.g. 600 files, batch 100, 8 threads -> chunks of 10.
    let chunk_size = cfg
        .batch
        .max(1)
        .min(total.div_ceil(workers * 6))
        .max(1);
    // Byte-aware packing: files heavy enough for subprocess isolation get
    // a chunk of their own (a worker blocks for the whole child run —
    // stacking several heavy files into one chunk serializes them while
    // admission slots sit idle). Everything else chunks by count.
    // Files are expected largest-first (see `run_parallel` callers).
    let heavy_bytes = crate::pipeline::big_file_bytes();
    let chunks = build_chunks(&files, chunk_size, heavy_bytes);
    let next_chunk = AtomicUsize::new(0);
    let deferred: Mutex<std::collections::VecDeque<usize>> =
        Mutex::new(std::collections::VecDeque::new());
    // Workers currently processing a file: a worker may only conclude "all
    // done" when no peer is mid-file, because a peer can still defer into
    // the queue after this one saw it empty.
    let busy = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<JobResult>>> =
        Mutex::new((0..total).map(|_| None).collect());
    let op = &op;

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let next_chunk = &next_chunk;
            let chunks = &chunks;
            let files = &files;
            let results = &results;
            let deferred = &deferred;
            let busy = &busy;
            let admit = &admit;
            scope.spawn(move || {
                let run_file = |fi: usize,
                                guard: Option<Box<dyn Send>>,
                                results: &Mutex<Vec<Option<JobResult>>>| {
                    let input = &files[fi];
                    let start = Instant::now();
                    let status = match catch_unwind(AssertUnwindSafe(|| op(input))) {
                        Ok(Ok(ConvertOutcome::Converted(out, note))) => Status::Done { out, note },
                        Ok(Ok(ConvertOutcome::Skipped(out, why))) => Status::Skipped { out, why },
                        Ok(Err(e)) => Status::Failed(format!("{e:#}")),
                        Err(payload) => Status::Failed(panic_message(&payload)),
                    };
                    drop(guard); // release the admission slot (if any)
                    let job = JobResult {
                        input: input.clone(),
                        status,
                        duration: start.elapsed(),
                        ended_at_ms: epoch_ms(),
                    };
                    results.lock().unwrap()[fi] = Some(job);
                };

                loop {
                    // Phase 1: chunks, deferring inadmissible files.
                    loop {
                        let ci = next_chunk.fetch_add(1, Ordering::SeqCst);
                        if ci >= chunks.len() {
                            break;
                        }
                        for &fi in &chunks[ci] {
                            if admit.is_some_and(|a| a(&files[fi], false).is_none()) {
                                deferred.lock().unwrap().push_back(fi);
                            } else {
                                let guard = admit.and_then(|a| a(&files[fi], false));
                                busy.fetch_add(1, Ordering::SeqCst);
                                run_file(fi, guard, results);
                                busy.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                    }
                    // Phase 2: drain deferred files, blocking for admission.
                    loop {
                        let next = deferred.lock().unwrap().pop_front();
                        let Some(fi) = next else { break };
                        let guard = admit.and_then(|a| a(&files[fi], true));
                        busy.fetch_add(1, Ordering::SeqCst);
                        run_file(fi, guard, results);
                        busy.fetch_sub(1, Ordering::SeqCst);
                    }
                    // Terminate only when every chunk is claimed, the
                    // deferred queue is empty, and no peer is mid-file
                    // (a peer holding a chunk can still defer into it).
                    if next_chunk.load(Ordering::SeqCst) >= chunks.len()
                        && deferred.lock().unwrap().is_empty()
                        && busy.load(Ordering::SeqCst) == 0
                    {
                        break;
                    }
                }
            });
        }
    });

    results
        .into_inner()
        .unwrap()
        .into_iter()
        .zip(&files)
        .map(|(r, f)| {
            r.unwrap_or_else(|| JobResult {
                input: f.clone(),
                status: Status::Failed("worker died before reaching this file".into()),
                duration: Duration::ZERO,
                ended_at_ms: epoch_ms(),
            })
        })
        .collect()
}

/// Chunking over largest-first files: a file at or above `heavy_bytes`
/// (subprocess-isolated: its worker blocks for the whole child run) always
/// gets a chunk of its own; lighter files pack up to `chunk_size` per chunk.
pub(crate) fn build_chunks(
    files: &[InputFile],
    chunk_size: usize,
    heavy_bytes: u64,
) -> Vec<Vec<usize>> {
    let mut chunks: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    for (idx, f) in files.iter().enumerate() {
        let heavy = f.size >= heavy_bytes;
        if !cur.is_empty() && (cur.len() >= chunk_size || heavy || files[cur[0]].size >= heavy_bytes)
        {
            chunks.push(std::mem::take(&mut cur));
        }
        cur.push(idx);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("panic: {s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("panic: {s}")
    } else {
        "panic: unknown cause".into()
    }
}

/// Human-readable summary printed at the end of a run.
pub fn summarize(results: &[JobResult], elapsed: Duration, cfg: &RunConfig) -> String {
    let done = results.iter().filter(|r| matches!(r.status, Status::Done { .. })).count();
    let skipped = results.iter().filter(|r| matches!(r.status, Status::Skipped { .. })).count();
    let failed = results.iter().filter(|r| matches!(r.status, Status::Failed(_))).count();
    let mut worst: Vec<&JobResult> =
        results.iter().filter(|r| matches!(r.status, Status::Done { .. })).collect();
    worst.sort_by(|a, b| b.duration.cmp(&a.duration));
    let mut s = format!(
        "\n{} done, {} skipped, {} failed | {} files in {:.1?} ({:.1} files/s) | {} threads, batch {}, budget {} GB",
        done,
        skipped,
        failed,
        results.len(),
        elapsed,
        results.len() as f64 / elapsed.as_secs_f64().max(1e-9),
        cfg.nthread,
        cfg.batch,
        cfg.mem_limit_gb,
    );
    if let Some(w) = worst.first() {
        s.push_str(&format!("\n  slowest: {} ({:.1?})", w.input.path.display(), w.duration));
        for w in worst.iter().skip(1).take(4) {
            s.push_str(&format!("\n         {} ({:.1?})", w.input.path.display(), w.duration));
        }
    }
    for r in results.iter().filter(|r| matches!(r.status, Status::Failed(_))).take(20) {
        if let Status::Failed(why) = &r.status {
            s.push_str(&format!("\n  FAILED {}: {}", r.input.path.display(), why));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(nthread: usize, batch: usize) -> RunConfig {
        RunConfig {
            nthread,
            batch,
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
        }
    }

    fn inputs(n: usize) -> Vec<InputFile> {
        (0..n)
            .map(|i| InputFile {
                path: PathBuf::from(format!("/tmp/f{i}.docx")),
                stem: format!("f{i}"),
                hash8: format!("h{i:08x}"),
                size: 10,
            })
            .collect()
    }

    #[test]
    fn processes_all_in_order_with_failures_isolated() {
        let files = inputs(250);
        let op = |f: &InputFile| -> anyhow::Result<ConvertOutcome> {
            if f.stem.ends_with('3') {
                anyhow::bail!("boom");
            }
            Ok(ConvertOutcome::Converted(PathBuf::from(format!("/out/{}.pdf", f.stem)), None))
        };
        let results = run_parallel(files, &cfg(4, 10), op, None);
        assert_eq!(results.len(), 250);
        for (i, r) in results.iter().enumerate() {
            if i % 10 == 3 {
                assert!(matches!(r.status, Status::Failed(_)), "file {i}");
            } else {
                assert!(matches!(r.status, Status::Done { .. }), "file {i}");
            }
        }
    }

    #[test]
    fn panic_does_not_kill_worker() {
        let files = inputs(50);
        let op = |f: &InputFile| -> anyhow::Result<ConvertOutcome> {
            if f.stem == "f7" {
                panic!("kaboom");
            }
            Ok(ConvertOutcome::Converted(PathBuf::from("/out/x.pdf"), None))
        };
        let results = run_parallel(files, &cfg(2, 5), op, None);
        let failed = results.iter().filter(|r| matches!(r.status, Status::Failed(_))).count();
        assert_eq!(failed, 1);
        assert_eq!(results.len(), 50);
    }

    #[test]
    fn skip_is_reported_not_failed() {
        let files = inputs(3);
        let op = |_f: &InputFile| -> anyhow::Result<ConvertOutcome> {
            Ok(ConvertOutcome::Skipped(PathBuf::from("/out/x.pdf"), "exists".into()))
        };
        let results = run_parallel(files, &cfg(1, 1), op, None);
        assert!(results.iter().all(|r| matches!(r.status, Status::Skipped { .. })));
    }

    #[test]
    fn byte_aware_chunks_isolate_heavy_files() {
        let mut files = inputs(40);
        for (i, f) in files.iter_mut().enumerate() {
            f.size = if i < 5 { 1_000_000 } else { 1 };
        }
        let chunks = build_chunks(&files, 4, 500_000);
        // Every heavy file (>= threshold) sits in a chunk of its own.
        for c in &chunks {
            let heavies = c.iter().filter(|&&i| files[i].size >= 500_000).count();
            assert!(heavies <= 1, "chunk {c:?} holds {heavies} heavy files");
            if heavies == 1 {
                assert_eq!(c.len(), 1, "heavy file must not share a chunk: {c:?}");
            }
        }
        // Uniform tiny corpora keep count-based chunks.
        let tiny = inputs(40);
        let chunks2 = build_chunks(&tiny, 4, 500_000);
        assert!(chunks2.iter().map(|c| c.len()).max().unwrap() <= 4);
    }

    #[test]
    fn admission_defers_big_files_without_blocking_small_ones() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let files = inputs(40);
        let smalls_done = Arc::new(AtomicBool::new(false));
        // "Big" files (stem ends in 9) are inadmissible until a small file
        // has actually run — proving workers defer big files instead of
        // stalling on them.
        let flag = Arc::clone(&smalls_done);
        let admit = move |f: &InputFile, block: bool| -> Option<Box<dyn Send>> {
            if !f.stem.ends_with('9') {
                return Some(Box::new(()));
            }
            if !block && !flag.load(Ordering::SeqCst) {
                return None; // defer
            }
            while !flag.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Some(Box::new(()))
        };
        let flag = Arc::clone(&smalls_done);
        let op = move |f: &InputFile| -> anyhow::Result<ConvertOutcome> {
            if !f.stem.ends_with('9') {
                flag.store(true, Ordering::SeqCst);
            }
            Ok(ConvertOutcome::Converted(PathBuf::from("/out/x.pdf"), None))
        };
        let results = run_parallel(files, &cfg(2, 5), op, Some(&admit));
        assert_eq!(results.len(), 40);
        assert!(
            results.iter().all(|r| matches!(r.status, Status::Done { .. })),
            "deferred files must still be converted at the tail"
        );
    }
}
