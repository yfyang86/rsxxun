//! A task pool for one long conversion: lifecycle, progress,
//! back-pressure and a ladder of steps down.
//!
//! The caller is the writer; the pool renders. A long conversion — a
//! workbook of a million rows — is cut into batches. The writer slices
//! the next batch, hands it to the pool and goes on until `window`
//! batches are in flight; from there on it takes the oldest result back,
//! writes it, counts progress, and submits the next:
//!
//! ```text
//! writer thread                         pool threads (T)
//!   slice batch #i       ── submit ──►  render #i   ──► slot i
//!   …                                       ▲
//!   wait for slot i, write, count           │ at most `window` batches in flight
//!   submit batch i + window ────────────────┘
//! ```
//!
//! - **Lifecycle.** A pool is `created`, `running`, then finished as
//!   `done`, `failed` or `cancelled` — exactly one. A batch is `queued`,
//!   `running`, then `done`, `failed` or `skipped` (the pool was stopped
//!   before its turn). A failed or cancelled pool ends with every worker
//!   joined; what it wrote is the caller's to remove.
//! - **Back-pressure.** The window bounds what is in flight. The report
//!   says how long the writer waited on renders.
//! - **Progress.** The writer counts rows as it writes them. An `info`
//!   line at most every five seconds, and only once a conversion has run
//!   that long: rows, share, rate, time left.
//! - **Drop-back, never drop rows.** Three levels. On memory pressure
//!   the pool steps down one: fewer threads, smaller batches, a smaller
//!   window, until one thread renders one batch at a time. At the last
//!   level and still under pressure it is stopped, and the file fails
//!   with its reason. A workbook whose model alone is over the budget
//!   fails before a row is written.
//!
//! The pool does no I/O and knows no format: it runs closures and keeps
//! counts. [`Report`] is what it has to say at the end.

use std::any::Any;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How big the batches are and how many are in flight, at one level of
/// the ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// 0 is where a conversion starts.
    pub level: usize,
    /// Threads that render. `0`: the writer renders inline (a pool that
    /// started without workers).
    pub threads: usize,
    /// A batch ends at this many rows …
    pub rows: usize,
    /// … or at this many cells, whichever comes first.
    pub cells: usize,
    /// Batches submitted and not yet written.
    pub window: usize,
}

impl Step {
    /// The ladder for a conversion: in order, from where it starts to the
    /// last step. A pool without workers has the one step.
    ///
    /// What is in flight at the first level is about 65,000 cells (16
    /// batches of 4,096), which with what they render comes to some 25 MiB:
    /// under the 32 MiB a stream may add before the first step, for the
    /// 512 MiB a file has under the default budget.
    pub fn ladder(threads: usize) -> Vec<Step> {
        if threads == 0 {
            return vec![Step { level: 0, threads: 0, rows: 1_024, cells: 16_384, window: 1 }];
        }
        let half = threads.div_ceil(2);
        vec![
            Step { level: 0, threads, rows: 1_024, cells: 4_096, window: (2 * threads).clamp(1, 16) },
            Step { level: 1, threads: half, rows: 256, cells: 1_024, window: half.min(4) },
            Step { level: 2, threads: 1, rows: 64, cells: 256, window: 1 },
        ]
    }

    fn said(&self) -> String {
        match self.threads {
            0 => format!("batches of {} rows, rendered inline", self.rows),
            n => format!("{n} thread(s), batches of {} rows, {} in flight", self.rows, self.window),
        }
    }
}

/// Why a pool stopped before the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cancel {
    pub reason: String,
}

impl std::fmt::Display for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Cancel {}

/// What a pool is set to.
#[derive(Debug, Clone)]
pub struct Config {
    /// What is converted, for the log and the report: a file name.
    pub name: String,
    /// Threads that may render at the first level. `0`: no pool; the
    /// writer renders inline from the start.
    pub threads: usize,
    /// What one file may take in memory, in bytes; `0` sets no limit.
    pub memory_limit: u64,
    /// Rows the work is counted in, for progress; `0` when unknown.
    pub total_rows: u64,
    /// When the conversion began, when that was before the pool did (the
    /// caller read the model first): how long it all took, and whether it is
    /// worth talking about, are measured from there.
    pub begun: Option<Instant>,
    /// Resident memory before what was to be converted was read, when
    /// the caller read it before the pool did: the model's size is measured
    /// from there.
    pub memory_before: Option<u64>,
}

/// A batch handed to the pool, to be taken back with [`Pool::take`].
pub struct Ticket<R> {
    seq: u64,
    rendered: std::marker::PhantomData<fn() -> R>,
}

type Rendered = Box<dyn Any + Send>;
type Job = Box<dyn FnOnce() -> Result<Rendered, Cancel> + Send>;
type SharedResult = Result<Rendered, Cancel>;

struct Slot {
    result: Mutex<Option<SharedResult>>,
    ready: Condvar,
}

#[derive(Default)]
struct Counts {
    /// Submitted, and not yet written.
    in_flight: AtomicUsize,
    most_in_flight: AtomicUsize,
    written: AtomicU64,
    rows: AtomicU64,
    cells: AtomicU64,
    bytes: AtomicU64,
    /// Nanoseconds of rendering, summed over the threads.
    render_ns: AtomicU64,
    waited_ns: AtomicU64,
    slowest_batch_ns: AtomicU64,
}

/// One step down the ladder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepDown {
    pub level: usize,
    /// Rows written when it happened.
    pub at_rows: u64,
    pub after: Duration,
    pub why: String,
}

/// How a pool ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed(String),
    Cancelled(String),
}

/// What a pool has to say at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub name: String,
    pub outcome: Outcome,
    /// The whole conversion, from when it began.
    pub elapsed: Duration,
    /// Of which before the first row could be written: reading.
    pub read: Duration,
    pub rows: u64,
    pub total_rows: u64,
    pub cells: u64,
    pub bytes: u64,
    /// Batches the writer took back, and batches it handed over that
    /// never came back rendered (a pool that stopped before them).
    pub batches: u64,
    pub skipped: u64,
    /// The most batches that were rendered but not yet written at one time.
    pub in_flight_most: usize,
    /// Threads and batch size as the pool ended: those of the first
    /// level, or of the one it had stepped down to.
    pub threads: usize,
    pub level: usize,
    pub batch_rows: usize,
    pub steps_down: Vec<StepDown>,
    /// Resident memory the model took, and the most the stream added
    /// after it; `None` when the process cannot tell.
    pub model_bytes: Option<u64>,
    pub stream_growth: Option<u64>,
    pub memory_limit: u64,
    /// How long the writer stood waiting for renders.
    pub waited: Duration,
    pub slowest_batch: Duration,
}

impl Report {
    /// Whether the conversion was long enough, or went badly enough, to be
    /// said aloud at `info`.
    pub fn notable(&self) -> bool {
        self.elapsed >= REPORT_EVERY || !self.steps_down.is_empty() || self.outcome != Outcome::Done
    }

    /// The stream itself: from the first row to the last.
    pub fn written_in(&self) -> Duration {
        self.elapsed.saturating_sub(self.read)
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} rows, {} cells", thousands(self.rows), thousands(self.cells))?;
        if self.total_rows > 0 && self.rows != self.total_rows {
            write!(f, " of {}", thousands(self.total_rows))?;
        }
        if self.read > Duration::ZERO {
            write!(f, ", read in {:.1?}", self.read)?;
        }
        let written = self.written_in();
        let seconds = written.as_secs_f64().max(1e-9);
        write!(f, ", written in {:.1?} ({} rows/s)", written, thousands((self.rows as f64 / seconds) as u64))?;
        if self.threads > 0 {
            write!(f, ", {} thread(s), batches of {} rows, {} in flight at most", self.threads, self.batch_rows, self.in_flight_most)?;
        }
        if let Some(model) = self.model_bytes {
            write!(f, ", model +{}", mib(model))?;
            if let Some(growth) = self.stream_growth {
                write!(f, ", stream +{}", mib(growth))?;
            }
        }
        if self.waited > Duration::ZERO {
            write!(f, ", waited {:.1?} on renders", self.waited)?;
        }
        match self.steps_down.last() {
            None => write!(f, ", no step down")?,
            Some(last) => write!(
                f,
                ", stepped down{} to level {} at row {}, {:.1?} in ({})",
                if self.steps_down.len() > 1 { format!(" {} times", self.steps_down.len()) } else { String::new() },
                last.level,
                thousands(last.at_rows),
                last.after,
                last.why
            )?,
        }
        match &self.outcome {
            Outcome::Done => Ok(()),
            Outcome::Failed(why) => write!(f, "; failed: {why}"),
            Outcome::Cancelled(why) => write!(f, "; cancelled: {why}"),
        }
    }
}

/// How long a conversion must run before it is spoken of at `info`, and
/// how often it is then.
const REPORT_EVERY: Duration = Duration::from_secs(5);
const MIB: u64 = 1024 * 1024;

struct Shared {
    name: String,
    /// When the conversion began.
    started: Instant,
    /// When the model was in memory and the first row could be written:
    /// progress is measured from here, so that reading does not count as
    /// writing. `None` until then.
    streaming: Mutex<Option<Instant>>,
    total_rows: u64,
    memory_limit: u64,
    /// Resident memory of the process; tests substitute their own.
    memory: fn() -> Option<u64>,
    queue: Mutex<Queue>,
    /// Workers wait here for a job or for their turn; all are woken, so
    /// that the one whose turn it is does not wait behind a parked one.
    work: Condvar,
    /// One slot per batch that may be in flight at once.
    slots: Vec<Slot>,
    cancelled: AtomicBool,
    reason: Mutex<Option<Cancel>>,
    level: AtomicUsize,
    ladder: Vec<Step>,
    counts: Counts,
    /// Resident memory when the pool started. `None` when the system
    /// will not say, or no limit is set.
    rss_at_start: Option<u64>,
    /// Resident memory when the model was loaded, and at the last step
    /// down: what the stream's growth is measured from. `0`: unknown.
    stream_base: AtomicU64,
    /// Resident memory before the model was read, when the caller knew.
    memory_before: Option<u64>,
    model_bytes: AtomicU64,
    growth_most: AtomicU64,
    steps_down: Mutex<Vec<StepDown>>,
    said_at: Mutex<Option<Instant>>,
}

struct Queue {
    jobs: VecDeque<(u64, Job)>,
    shutdown: bool,
}

impl Shared {
    fn step(&self) -> Step {
        let level = self.level.load(Ordering::SeqCst);
        self.ladder[level.min(self.ladder.len() - 1)]
    }

    /// The one reason the pool was stopped.
    fn why(&self) -> Cancel {
        self.reason.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or(Cancel { reason: "stopped".into() })
    }

    /// Puts a result in a batch's slot.
    fn mark(&self, seq: u64, result: SharedResult) {
        let slot = &self.slots[seq as usize % self.slots.len()];
        *slot.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
        slot.ready.notify_all();
    }

    /// Stops the pool: every batch not yet being rendered is skipped and
    /// its slot says why, so a writer waiting on it returns. The batch a
    /// worker is rendering finishes and is marked like the rest.
    fn stop(&self, reason: String) -> Cancel {
        let held = {
            let mut held = self.reason.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if held.is_none() {
                *held = Some(Cancel { reason: reason.clone() });
            }
            held.clone().expect("set just above")
        };
        self.cancelled.store(true, Ordering::SeqCst);
        let queued: Vec<u64> = {
            let mut queue = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let queued = queue.jobs.drain(..).map(|(seq, _)| seq).collect();
            drop(queue);
            self.work.notify_all();
            queued
        };
        for seq in queued {
            self.mark(seq, Err(held.clone()));
        }
        held
    }

    /// The stream's growth against the budget: steps down, or at the last
    /// level, stops.
    fn check_memory(&self) {
        let base = self.stream_base.load(Ordering::SeqCst);
        if self.memory_limit == 0 || base == 0 {
            return;
        }
        let Some(now) = (self.memory)() else { return };
        let growth = now.saturating_sub(base);
        self.growth_most.fetch_max(growth, Ordering::Relaxed);
        let soft = (self.memory_limit / 20).max(32 * MIB);
        let hard = (self.memory_limit / 4).max(64 * MIB);
        if growth <= soft {
            return;
        }
        let step = self.step();
        let why = format!("the stream grew by {} over the model", mib(growth));
        if step.level + 1 < self.ladder.len() {
            let next = self.ladder[step.level + 1];
            self.level.store(next.level, Ordering::SeqCst);
            // What is already allocated stays: measure the growth from here.
            self.stream_base.store(now, Ordering::SeqCst);
            self.steps_down.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(StepDown {
                level: next.level,
                at_rows: self.counts.rows.load(Ordering::Relaxed),
                after: self.started.elapsed(),
                why: why.clone(),
            });
            self.work.notify_all();
            log::warn!("{}: step down to level {}, {} ({})", self.name, next.level, next.said(), why);
        } else if growth > hard {
            // Stopped first, then said: a log line is written only when
            // the level allows, and must never be where the work is done.
            let stopped = self.stop(format!("{why}, more than the {} a stream may add at the last level", mib(hard)));
            log::error!("{}: {}", self.name, stopped);
        }
    }
}

/// The pool, held by the writer.
pub struct Pool {
    shared: Arc<Shared>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    /// Batches handed over so far; the writer is one thread.
    submitted: std::cell::Cell<u64>,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool").field("name", &self.shared.name).field("level", &self.shared.step().level).finish()
    }
}

/// Resident memory of the process, in bytes, when the system will say.
pub fn resident_memory() -> Option<u64> {
    memory_stats::memory_stats().map(|stats| stats.physical_mem as u64)
}

impl Pool {
    /// Starts a pool. With `threads == 0` there are no workers: the
    /// writer renders inline, and the pool only counts and reports.
    pub fn start(config: Config) -> Pool {
        Pool::start_with(config, resident_memory)
    }

    /// [`Pool::start`] with the memory reading given.
    fn start_with(config: Config, memory: fn() -> Option<u64>) -> Pool {
        let started = config.begun.unwrap_or_else(Instant::now);
        let ladder = Step::ladder(config.threads);
        let slots = ladder[0].window.max(1);
        // Resident memory is watched only where there is a budget to hold it against.
        let rss_at_start = (config.memory_limit > 0).then(memory).flatten();
        let pool = Pool {
            shared: Arc::new(Shared {
                name: config.name.clone(),
                started,
                streaming: Mutex::new(None),
                total_rows: config.total_rows,
                memory_limit: config.memory_limit,
                memory,
                queue: Mutex::new(Queue { jobs: VecDeque::new(), shutdown: false }),
                work: Condvar::new(),
                slots: (0..slots).map(|_| Slot { result: Mutex::new(None), ready: Condvar::new() }).collect(),
                memory_before: config.memory_before,
                cancelled: AtomicBool::new(false),
                reason: Mutex::new(None),
                level: AtomicUsize::new(0),
                ladder,
                counts: Counts::default(),
                rss_at_start,
                stream_base: AtomicU64::new(0),
                model_bytes: AtomicU64::new(0),
                growth_most: AtomicU64::new(0),
                steps_down: Mutex::new(Vec::new()),
                said_at: Mutex::new(None),
            }),
            workers: Mutex::new(Vec::new()),
            submitted: std::cell::Cell::new(0),
        };
        log::debug!("{}: pool started, {}", config.name, pool.shared.step().said());
        let mut workers = Vec::with_capacity(config.threads);
        for index in 0..config.threads {
            let shared = Arc::clone(&pool.shared);
            workers.push(
                std::thread::Builder::new()
                    .name(format!("xxun-render-{index}"))
                    .spawn(move || worker(shared, index))
                    .expect("spawning a render thread"),
            );
        }
        *pool.workers.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = workers;
        pool
    }

    /// The level the pool is at: how big to cut the next batch.
    pub fn step(&self) -> Step {
        self.shared.step()
    }

    /// Whether the writer renders inline.
    pub fn inline(&self) -> bool {
        self.step().threads == 0
    }

    /// Hands a batch to the pool. Batches are rendered in any order and
    /// taken back in the order they were submitted. The oldest batch must
    /// be taken back before more than `step().window` are in flight.
    ///
    /// A writer that was refused a batch ([`Pool::take`] said `Err`)
    /// stops handing batches over: what a stopped pool is given is not
    /// rendered, and comes back with the pool's reason.
    pub fn submit<R: Send + 'static>(&self, render: impl FnOnce() -> Result<R, Cancel> + Send + 'static) -> Ticket<R> {
        let shared = &self.shared;
        let seq = self.submitted.get();
        self.submitted.set(seq + 1);
        let job: Job = Box::new(move || render().map(|rendered| Box::new(rendered) as Rendered));
        assert!(
            seq == 0 || shared.counts.in_flight.load(Ordering::SeqCst) < shared.slots.len(),
            "batch {seq} submitted with {} in flight: take the oldest batch back first",
            shared.counts.in_flight.load(Ordering::SeqCst)
        );
        if self.inline() {
            // Nothing waits in a slot: one stage at a time.
            let since = Instant::now();
            let result = render_safely(job);
            shared.counts.render_ns.fetch_add(since.elapsed().as_nanos() as u64, Ordering::Relaxed);
            log::trace!("{}: batch {} rendered inline in {:?}", shared.name, seq + 1, since.elapsed());
            shared.mark(seq, result);
            return Ticket { seq, rendered: std::marker::PhantomData };
        }
        if shared.cancelled.load(Ordering::SeqCst) {
            // Nothing will render it; its slot says why, so `take` returns at once.
            shared.mark(seq, Err(shared.why()));
            return Ticket { seq, rendered: std::marker::PhantomData };
        }
        {
            let mut queue = shared.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.jobs.push_back((seq, job));
            drop(queue);
            let in_flight = shared.counts.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            shared.counts.most_in_flight.fetch_max(in_flight, Ordering::SeqCst);
            shared.work.notify_all();
        }
        Ticket { seq, rendered: std::marker::PhantomData }
    }

    /// Takes a submitted batch back, in order: waits for its rendering.
    pub fn take<R: Send + 'static>(&self, ticket: Ticket<R>) -> Result<R, Cancel> {
        let shared = &self.shared;
        let seq = ticket.seq;
        let since = Instant::now();
        let slot = &shared.slots[seq as usize % shared.slots.len()];
        let result = {
            let mut guard = slot.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while guard.is_none() {
                guard = slot.ready.wait(guard).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            guard.take().expect("a slot holds its result until taken")
        };
        if !self.inline() {
            let waited = since.elapsed();
            shared.counts.waited_ns.fetch_add(waited.as_nanos() as u64, Ordering::Relaxed);
            shared.counts.in_flight.fetch_sub(1, Ordering::SeqCst);
            // What the writer had to wait for this batch: back-pressure, seen one batch at a time.
            log::trace!("{}: batch {} back in order after waiting {:?}", shared.name, seq + 1, waited);
        }
        result
            .and_then(|rendered| {
                rendered.downcast::<R>().map(|rendered| *rendered).map_err(|_| Cancel {
                    reason: format!("batch {seq} came back as another type than it was submitted as"),
                })
            })
            .inspect(|_| {
                shared.counts.written.fetch_add(1, Ordering::Relaxed);
            })
    }

    /// Counts what the writer wrote: rows of the work, cells, bytes of
    /// one batch. Says each batch at `debug`, progress at `info` when the
    /// conversion is a long one, and looks at memory: here the ladder is
    /// stepped down.
    pub fn progress(&self, rows: u64, cells: u64, bytes: u64) {
        let shared = &self.shared;
        let counts = &shared.counts;
        counts.rows.fetch_add(rows, Ordering::Relaxed);
        counts.cells.fetch_add(cells, Ordering::Relaxed);
        counts.bytes.fetch_add(bytes, Ordering::Relaxed);
        log::debug!(
            "{}: batch {} written: {} rows, {} cells, {} bytes",
            shared.name,
            counts.written.load(Ordering::Relaxed),
            rows,
            cells,
            bytes
        );
        shared.check_memory();
        let now = Instant::now();
        let mut said_at = shared.said_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let begun = shared.streaming.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or(shared.started);
        let due = match *said_at {
            // Nothing is said in the first seconds of writing: most streams
            // are done by then.
            None => now.duration_since(begun) >= REPORT_EVERY,
            Some(last) => now.duration_since(last) >= REPORT_EVERY,
        };
        if !due {
            return;
        }
        *said_at = Some(now);
        let done = counts.rows.load(Ordering::Relaxed);
        let elapsed = now.duration_since(begun);
        let rate = done as f64 / elapsed.as_secs_f64().max(1e-9);
        let mut line = format!("{}: {} rows written", shared.name, thousands(done));
        if shared.total_rows > 0 {
            let left = shared.total_rows.saturating_sub(done);
            line.push_str(&format!(
                " of {} ({:.0} %), {} rows/s, about {} left",
                thousands(shared.total_rows),
                100.0 * done as f64 / shared.total_rows as f64,
                thousands(rate as u64),
                said_duration(Duration::from_secs_f64(left as f64 / rate.max(1e-9)))
            ));
        } else {
            line.push_str(&format!(", {} rows/s", thousands(rate as u64)));
        }
        if let Some(growth) = self.stream_growth() {
            line.push_str(&format!(", stream +{}", mib(growth)));
        }
        log::info!("{line}");
    }

    /// Says the model — the workbook as it was read — is in memory, and
    /// measures what the process took for it since the pool started.
    /// `Err` when that alone is over what one file may take.
    pub fn model_loaded(&self) -> Result<Option<u64>, Cancel> {
        let shared = &self.shared;
        let before = shared.memory_before.or(shared.rss_at_start);
        let taken = (shared.memory)().zip(before).map(|(now, before)| now.saturating_sub(before));
        match taken {
            Some(taken) => {
                shared.model_bytes.store(taken, Ordering::SeqCst);
                if let Some(now) = (shared.memory)() {
                    shared.stream_base.store(now, Ordering::SeqCst);
                }
                *shared.streaming.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
                log::debug!(
                    "{}: model loaded, +{} (one file may take {})",
                    shared.name,
                    mib(taken),
                    mib(shared.memory_limit)
                );
                if shared.memory_limit > 0 && taken > shared.memory_limit {
                    return Err(shared.stop(format!(
                        "the workbook needs {} of memory to read; the budget for one file is {} (--mem-limit, --nthread)",
                        mib(taken),
                        mib(shared.memory_limit)
                    )));
                }
                Ok(Some(taken))
            }
            None => {
                *shared.streaming.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
                Ok(None)
            }
        }
    }

    /// Stops the pool before the end: a batch the writer cannot write.
    pub fn cancel(&self, reason: impl Into<String>) -> Cancel {
        self.shared.stop(reason.into())
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::SeqCst)
    }

    /// Why the pool was stopped, when it was.
    pub fn stopped_why(&self) -> Option<Cancel> {
        self.is_cancelled().then(|| self.shared.why())
    }

    /// How much resident memory the stream has added since the model was
    /// loaded, or since the last step down.
    pub fn stream_growth(&self) -> Option<u64> {
        let base = self.shared.stream_base.load(Ordering::SeqCst);
        if base == 0 {
            return None;
        }
        (self.shared.memory)().map(|now| now.saturating_sub(base))
    }

    /// Joins the workers and closes the pool with how the conversion
    /// ended. A pool ends once.
    pub fn finish(self, outcome: Result<(), String>) -> Report {
        let shared = &self.shared;
        let stopped = shared.cancelled.load(Ordering::SeqCst).then(|| shared.why().reason);
        let outcome = match (outcome, stopped) {
            (Ok(()), None) => Outcome::Done,
            (Ok(()), Some(why)) => Outcome::Cancelled(why),
            // The writer ends with the reason it was given, or with its own.
            (Err(why), Some(ref stopped)) if &why == stopped => Outcome::Cancelled(why),
            (Err(why), Some(stopped)) => Outcome::Cancelled(format!("{stopped}; the writer ended with: {why}")),
            (Err(why), None) => Outcome::Failed(why),
        };
        {
            let mut queue = shared.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            queue.shutdown = true;
            drop(queue);
            shared.work.notify_all();
        }
        let workers = std::mem::take(&mut *self.workers.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for worker in workers {
            let _ = worker.join();
        }
        let counts = &shared.counts;
        let step = shared.step();
        let report = Report {
            name: shared.name.clone(),
            outcome,
            elapsed: shared.started.elapsed(),
            read: shared
                .streaming
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .map_or(Duration::ZERO, |since| since.duration_since(shared.started)),
            rows: counts.rows.load(Ordering::Relaxed),
            total_rows: shared.total_rows,
            cells: counts.cells.load(Ordering::Relaxed),
            bytes: counts.bytes.load(Ordering::Relaxed),
            batches: counts.written.load(Ordering::Relaxed),
            skipped: self.submitted.get().saturating_sub(counts.written.load(Ordering::Relaxed)),
            in_flight_most: counts.most_in_flight.load(Ordering::Relaxed),
            threads: step.threads,
            level: step.level,
            batch_rows: step.rows,
            steps_down: shared.steps_down.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(),
            model_bytes: (shared.model_bytes.load(Ordering::Relaxed) > 0).then(|| shared.model_bytes.load(Ordering::Relaxed)),
            stream_growth: shared.rss_at_start.map(|_| shared.growth_most.load(Ordering::Relaxed)),
            memory_limit: shared.memory_limit,
            waited: Duration::from_nanos(counts.waited_ns.load(Ordering::Relaxed)),
            slowest_batch: Duration::from_nanos(counts.slowest_batch_ns.load(Ordering::Relaxed)),
        };
        if report.notable() {
            log::info!("{}: {}", report.name, report);
        } else {
            log::debug!("{}: {}", report.name, report);
        }
        report
    }
}

/// A worker: takes batches in turn, renders them, puts each in its slot.
fn worker(shared: Arc<Shared>, index: usize) {
    loop {
        let (seq, job) = {
            let mut queue = shared.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                if queue.shutdown || shared.cancelled.load(Ordering::SeqCst) {
                    return;
                }
                // Threads beyond this level's share wait for their turn.
                if index < shared.step().threads
                    && let Some(job) = queue.jobs.pop_front()
                {
                    break job;
                }
                queue = shared.work.wait(queue).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        log::trace!("{}: batch {} taken by thread {index}", shared.name, seq + 1);
        let since = Instant::now();
        let result = render_safely(job);
        let took = since.elapsed();
        shared.counts.render_ns.fetch_add(took.as_nanos() as u64, Ordering::Relaxed);
        shared.counts.slowest_batch_ns.fetch_max(took.as_nanos() as u64, Ordering::Relaxed);
        log::trace!("{}: batch {} rendered in {:?}", shared.name, seq + 1, since.elapsed());
        if let Err(cancel) = &result
            && !shared.cancelled.load(Ordering::SeqCst)
        {
            log::error!("{}: batch {} could not be rendered: {}", shared.name, seq + 1, cancel);
            shared.stop(cancel.reason.clone());
        }
        shared.mark(seq, result);
    }
}

/// Runs a batch, and keeps a panic from taking a worker down with it.
fn render_safely(job: Job) -> SharedResult {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|payload| Err(Cancel { reason: panic_message(&payload) }))
}

fn panic_message(payload: &Box<dyn Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("a batch panicked: {s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("a batch panicked: {s}")
    } else {
        "a batch panicked".into()
    }
}

/// `1,234,567`: thousands separated, without a locale.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit)
    }
    out
}

pub(crate) fn mib(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / MIB as f64)
}

/// `8 s`, `1 min 5 s`, `2 h 3 min`: as long as it is.
fn said_duration(d: Duration) -> String {
    let seconds = d.as_secs();
    match seconds {
        0..=59 => format!("{seconds} s"),
        60..=3_599 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3_600, seconds % 3_600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(name: &str, threads: usize) -> Config {
        Config { name: name.into(), threads, memory_limit: 0, total_rows: 0, begun: None, memory_before: None }
    }

    /// Hands every batch to the pool within its window and takes them all
    /// back, until the pool stops: what a writer does.
    fn drive<T: Send + 'static>(pool: &Pool, renders: impl IntoIterator<Item = Box<dyn FnOnce() -> Result<T, Cancel> + Send>>) -> (Vec<T>, Option<Cancel>) {
        let step = pool.step();
        let mut renders = renders.into_iter();
        let mut tickets = VecDeque::new();
        let mut got = Vec::new();
        loop {
            // A writer that was refused a batch hands over no more.
            if pool.is_cancelled() {
                break;
            }
            while tickets.len() < step.window {
                let Some(render) = renders.next() else { break };
                tickets.push_back(pool.submit(render));
            }
            let Some(ticket) = tickets.pop_front() else { break };
            match pool.take(ticket) {
                Ok(value) => got.push(value),
                Err(cancel) => return (got, Some(cancel)),
            }
        }
        (got, None)
    }

    /// Renders `count` batches whose renderers finish out of order (each
    /// sleeps by a shuffle of its number), and takes them back in order.
    fn round_trip(threads: usize, count: u64) -> (Vec<u64>, Report) {
        let pool = Pool::start(config("shuffle", threads));
        let step = pool.step();
        let mut got = Vec::new();
        let mut tickets = VecDeque::new();
        let mut next = 0;
        while (got.len() as u64) < count {
            while next < count && tickets.len() < step.window {
                let seq = next;
                next += 1;
                tickets.push_back(pool.submit(move || {
                    std::thread::sleep(Duration::from_micros((seq * 7919 % 503) % 900));
                    Ok(seq * 2)
                }));
            }
            got.push(pool.take(tickets.pop_front().unwrap()).unwrap());
            pool.progress(1, 1, 0);
        }
        (got, pool.finish(Ok(())))
    }

    #[test]
    fn batches_come_back_in_order_whatever_order_they_finish_in() {
        let (got, report) = round_trip(4, 600);
        assert_eq!(got, (0..600).map(|n| n * 2).collect::<Vec<_>>());
        assert_eq!(report.outcome, Outcome::Done);
        assert_eq!((report.batches, report.rows, report.cells), (600, 600, 600));
        assert_eq!(report.skipped, 0);
        assert_eq!(report.level, 0);
        assert_eq!(report.threads, 4);
    }

    #[test]
    fn the_window_bounds_what_is_in_flight() {
        for threads in [1usize, 2, 8] {
            let (_, report) = round_trip(threads, 300);
            let window = Step::ladder(threads)[0].window;
            assert!(report.in_flight_most <= window, "{threads} threads: {} in flight, window {window}", report.in_flight_most);
            assert!(report.in_flight_most >= 1);
        }
    }

    #[test]
    fn a_pool_without_workers_renders_inline() {
        let pool = Pool::start(config("small", 0));
        assert!(pool.inline());
        assert_eq!(pool.step().rows, 1_024);
        let ticket = pool.submit(|| Ok("done here"));
        assert_eq!(pool.take(ticket).unwrap(), "done here");
        let report = pool.finish(Ok(()));
        assert_eq!((report.threads, report.level), (0, 0));
    }

    fn render_after(seq: u64, micros: u64) -> impl FnOnce() -> Result<u64, Cancel> {
        move || {
            std::thread::sleep(Duration::from_micros(micros));
            Ok(seq)
        }
    }

    #[test]
    fn a_failing_batch_stops_the_pool_and_the_rest_is_skipped() {
        let pool = Pool::start(config("failing", 3));
        // The third batch fails at once; every other one takes longer, so
        // which of them a worker was already rendering when the pool
        // stopped is not fixed: they come back, the rest do not.
        let renders: Vec<Box<dyn FnOnce() -> Result<u64, Cancel> + Send>> = (0..12u64)
            .map(|seq| {
                let render: Box<dyn FnOnce() -> Result<u64, Cancel> + Send> = if seq == 2 {
                    Box::new(|| Err(Cancel { reason: "row 2 cannot be rendered".into() }))
                } else {
                    Box::new(render_after(seq, 60_000))
                };
                render
            })
            .collect();
        let (got, stopped) = drive(&pool, renders);
        assert_eq!(got, (0..got.len() as u64).collect::<Vec<_>>(), "the batches before the failed one, in order");
        assert!(got.len() <= 2);
        assert!(stopped.is_none(), "a writer that saw the pool stop hands over no more");
        assert_eq!(pool.stopped_why().map(|cancel| cancel.reason).as_deref(), Some("row 2 cannot be rendered"));
        assert!(pool.is_cancelled());
        let report = pool.finish(Err("the writer gave up".into()));
        assert!(matches!(report.outcome, Outcome::Cancelled(ref why) if why.contains("row 2")), "{:?}", report.outcome);
        assert_eq!(report.batches, got.len() as u64);
        // Six were handed over (the window); the writer handed over no more.
        assert_eq!(report.batches + report.skipped, 6, "{report}");
    }

    #[test]
    fn a_panic_in_a_batch_is_a_failure_not_a_dead_worker() {
        let pool = Pool::start(config("panicking", 2));
        // Every batch renders at once but the sixth, which panics.
        let renders: Vec<Box<dyn FnOnce() -> Result<u64, Cancel> + Send>> = (0..8u64)
            .map(|seq| {
                let render: Box<dyn FnOnce() -> Result<u64, Cancel> + Send> = if seq == 5 {
                    Box::new(move || panic!("a bug in renderer {seq}"))
                } else {
                    Box::new(move || Ok(seq))
                };
                render
            })
            .collect();
        let (got, stopped) = drive(&pool, renders);
        // The batches before the panicking one come back in order — as many
        // of them as the writer had taken when it saw the pool stop. Which
        // of the two it sees first is a race, as in the test above; that
        // all five always come back was asserted here until Sprints/S35 and
        // failed one run in three on a busy machine. The output of a
        // stopped pool is thrown away either way.
        assert_eq!(got, (0..got.len() as u64).collect::<Vec<_>>(), "the batches before the panicking one, in order");
        assert!(got.len() <= 5);
        if stopped.is_none() {
            // The writer saw the pool stop before it waited on the panicking batch.
            assert!(pool.is_cancelled());
        }
        let reason = pool.stopped_why().expect("the panicking batch stops the pool").reason;
        assert!(reason == "a batch panicked: a bug in renderer 5", "{reason}");
        // Every worker is joined: the pool ends, it does not hang.
        let report = pool.finish(Ok(()));
        assert!(matches!(report.outcome, Outcome::Cancelled(ref why) if why.contains("panicked")), "{:?}", report.outcome);
        // Those the writer took came back; the rest — the panicking one and
        // those the pool stopped before — did not.
        assert_eq!(report.batches, got.len() as u64);
        assert!(report.skipped >= 1);
    }

    #[test]
    fn the_writer_may_stop_the_pool() {
        let pool = Pool::start(config("stopped", 2));
        // A full window, none of it rendered before the writer gives up.
        let tickets: Vec<_> = (0..4u64).map(|seq| pool.submit(render_after(seq, 80_000))).collect();
        pool.cancel("the disk is full");
        let mut refused = 0;
        for (seq, ticket) in tickets.into_iter().enumerate() {
            match pool.take(ticket) {
                // Up to two were being rendered when the pool stopped: those come back.
                Ok(got) => assert_eq!(got, seq as u64),
                Err(refusal) => {
                    assert_eq!(refusal.reason, "the disk is full", "a batch not rendered yet says why");
                    refused += 1;
                }
            }
        }
        assert!(refused >= 1, "{refused} refused");
        // What is handed to a stopped pool is not rendered.
        let ticket = pool.submit(|| -> Result<u8, Cancel> { unreachable!("rendered after the pool was stopped") });
        assert_eq!(pool.take(ticket).unwrap_err().reason, "the disk is full");
        let report = pool.finish(Err("the disk is full".into()));
        assert!(matches!(report.outcome, Outcome::Cancelled(ref why) if why == "the disk is full"), "{:?}", report.outcome);
    }

    #[test]
    fn submitting_past_the_window_is_a_caller_error() {
        let pool = Pool::start(config("eager", 1));
        let _first = pool.submit(|| Ok(1));
        let _second = pool.submit(|| Ok(2));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _third = pool.submit(|| Ok(3));
        }));
        assert!(result.is_err(), "the window of a one-thread pool is two batches");
    }

    static FAKE_RSS: AtomicU64 = AtomicU64::new(0);
    /// The tests that move `FAKE_RSS` run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn fake_memory() -> Option<u64> {
        Some(FAKE_RSS.load(Ordering::SeqCst))
    }

    /// Call with the `SERIAL` lock held.
    fn under_pressure() -> Pool {
        let mut config = config("pressured", 4);
        config.memory_limit = 512 * MIB;
        // The model was read before the pool started: measured from 90 MiB.
        config.memory_before = Some(90 * MIB);
        config.total_rows = 0;
        FAKE_RSS.store(100 * MIB, Ordering::SeqCst);
        Pool::start_with(config, fake_memory)
    }

    fn write_one(pool: &Pool, rows: u64) -> Result<(), Cancel> {
        let rows_cell = std::cell::Cell::new(rows);
        let ticket = pool.submit(move || Ok(rows_cell.get()));
        let written = pool.take(ticket)?;
        pool.progress(written, written * 3, written * 40);
        Ok(())
    }

    #[test]
    fn a_model_over_the_budget_fails_before_a_row_is_written() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let pool = under_pressure();
        // 513 MiB since before the model was read (90 MiB).
        FAKE_RSS.store(90 * MIB + 513 * MIB, Ordering::SeqCst);
        let why = pool.model_loaded().expect_err("over the budget");
        assert!(why.reason.contains("513 MiB") && why.reason.contains("512 MiB"), "{}", why.reason);
        assert!(pool.is_cancelled());
        assert!(write_one(&pool, 1).is_err());
        let report = pool.finish(Err(why.reason.clone()));
        assert!(matches!(report.outcome, Outcome::Cancelled(ref w) if w == &why.reason));
        assert_eq!(report.rows, 0);
    }

    #[test]
    fn memory_pressure_steps_down_the_ladder_and_then_stops() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let pool = under_pressure();
        // 10 MiB for the model, read before the pool started.
        assert_eq!(pool.model_loaded().unwrap(), Some(10 * MIB));
        assert_eq!(pool.step().level, 0);
        // 5 % of 512 MiB is 25 MiB, under the floor of 32: 33 MiB is pressure.
        FAKE_RSS.store(133 * MIB, Ordering::SeqCst);
        write_one(&pool, 1).unwrap();
        assert_eq!(pool.step().level, 1, "one step down, with every row still written");
        assert!(!pool.inline());
        // Measured from the step down: 32 MiB more is pressure again.
        FAKE_RSS.store(166 * MIB, Ordering::SeqCst);
        write_one(&pool, 1).unwrap();
        assert_eq!(pool.step().level, 2);
        assert_eq!((pool.step().rows, pool.step().cells, pool.step().threads), (64, 256, 1));
        // Under the hard mark (a quarter of the budget: 128 MiB here) the
        // last level carries on.
        FAKE_RSS.store(166 * MIB + 100 * MIB, Ordering::SeqCst);
        write_one(&pool, 1).unwrap();
        assert!(!pool.is_cancelled());
        FAKE_RSS.store(166 * MIB + 130 * MIB, Ordering::SeqCst);
        // The batch is written; the pressure is seen as it is counted.
        write_one(&pool, 1).unwrap();
        assert!(pool.is_cancelled(), "over the hard mark at the last level");
        let why = write_one(&pool, 1).expect_err("nothing more is rendered");
        assert!(why.reason.contains("130 MiB"), "{}", why.reason);
        let report = pool.finish(Err(why.reason.clone()));
        assert_eq!(report.steps_down.iter().map(|step| step.level).collect::<Vec<_>>(), [1, 2]);
        assert!(report.steps_down.iter().all(|step| step.why.starts_with("the stream grew by")));
        assert_eq!((report.rows, report.level), (4, 2));
        assert!(report.notable());
        // The pool as it ended, and when it stepped: the last level's threads
        // and batch, with the rows written by then.
        assert_eq!((report.threads, report.batch_rows), (1, 64));
        assert!(report.to_string().contains(", 1 thread(s), batches of 64 rows"), "{report}");
        assert!(report.to_string().contains("stepped down 2 times to level 2 at row 2, "), "{report}");
    }

    #[test]
    fn no_pressure_no_step_even_for_a_long_stream() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let pool = under_pressure();
        pool.model_loaded().unwrap();
        let mut rss = 100 * MIB;
        for rows in 1..=2_000u64 {
            // The stream takes a little: 19 MiB over 2,000 batches, under the 32 MiB mark.
            rss += 10_000;
            FAKE_RSS.store(rss, Ordering::SeqCst);
            write_one(&pool, rows).unwrap();
        }
        let report = pool.finish(Ok(()));
        assert_eq!(report.outcome, Outcome::Done);
        assert!(report.steps_down.is_empty(), "{report}");
        assert_eq!((report.rows, report.cells, report.bytes), (2_001_000, 3 * 2_001_000, 40 * 2_001_000));
        assert_eq!(report.level, 0);
        assert!(!report.notable(), "a run of milliseconds is not spoken of: {report:?}");
    }

    #[test]
    fn a_conversion_that_began_before_the_pool_counts_all_of_it() {
        // The model was read first, and that took six seconds: the stream
        // that follows in no time is still a conversion worth talking about.
        let mut config = config("slow to read", 0);
        config.begun = Some(Instant::now() - Duration::from_secs(6));
        let pool = Pool::start_with(config, fake_memory);
        pool.model_loaded().unwrap();
        write_one(&pool, 1).unwrap();
        let report = pool.finish(Ok(()));
        assert!(report.elapsed >= Duration::from_secs(6), "{report}");
        assert!(report.read >= Duration::from_secs(6) && report.written_in() < Duration::from_secs(1), "{report}");
        assert!(report.notable());
        assert!(report.to_string().contains(", read in 6.") && report.to_string().contains(", written in "), "{report}");
    }

    #[test]
    fn without_a_budget_memory_is_not_watched() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut config = config("unbounded", 2);
        config.memory_limit = 0;
        let pool = Pool::start_with(config, fake_memory);
        assert_eq!(pool.model_loaded().unwrap(), None);
        assert_eq!(pool.stream_growth(), None);
        FAKE_RSS.store(u64::MAX, Ordering::SeqCst);
        write_one(&pool, 1).unwrap();
        assert_eq!(pool.step().level, 0);
        assert_eq!(pool.finish(Ok(())).outcome, Outcome::Done);
    }

    #[test]
    fn the_ladder() {
        assert_eq!(Step::ladder(0).len(), 1);
        assert_eq!(Step::ladder(1).iter().map(|s| (s.threads, s.rows, s.window)).collect::<Vec<_>>(), [(1, 1_024, 2), (1, 256, 1), (1, 64, 1)]);
        assert_eq!(Step::ladder(8).iter().map(|s| (s.threads, s.rows, s.cells, s.window)).collect::<Vec<_>>(), [(8, 1_024, 4_096, 16), (4, 256, 1_024, 4), (1, 64, 256, 1)]);
        // More threads than sixteen do not put more in flight.
        assert_eq!(Step::ladder(32)[0].window, 16);
        // In flight at the first level: at most 65,536 cells.
        for threads in [1usize, 2, 4, 8, 16, 64] {
            let first = Step::ladder(threads)[0];
            assert!(first.cells * first.window <= 65_536, "{threads} threads: {} cells in flight", first.cells * first.window);
            assert!(first.threads <= threads);
        }
        assert_eq!(Step::ladder(5)[1].threads, 3);
    }

    #[test]
    fn numbers_are_said_with_their_thousands() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(said_duration(Duration::from_secs(8)), "8 s");
        assert_eq!(said_duration(Duration::from_secs(65)), "1 min 5 s");
        assert_eq!(said_duration(Duration::from_secs(7_380)), "2 h 3 min");
        assert_eq!(mib(512 * MIB), "512 MiB");
    }

    #[test]
    fn many_small_batches_leave_no_batch_behind() {
        // Long enough to shake out a lost wake-up or a slot overwritten.
        let (got, report) = round_trip(8, 20_000);
        assert_eq!(got.len(), 20_000);
        assert_eq!(report.outcome, Outcome::Done);
        assert_eq!(report.skipped, 0);
    }
}
