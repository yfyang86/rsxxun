//! Global memory-admission semaphore.
//!
//! `--mem-limit` hard-bounds the doc→docx path through office_oxide's
//! per-document `Limits::memory_bytes`. The pdf/md paths (anydoc model +
//! typst layout) have no crate-level cap, so this semaphore bounds them by
//! admission control: before a worker converts a file it reserves an
//! estimated share of the global budget and waits when the budget is
//! exhausted — big documents naturally serialize.
//!
//! The estimate is a heuristic (input size × a factor observed on real
//! corpora, with a floor and a ceiling): actual typst arenas can overshoot
//! a single reservation, but the sum of in-flight work stays inside the
//! budget's order of magnitude instead of scaling with `--nthread` alone.

use std::sync::{Arc, Condvar, Mutex};

pub struct MemBudget {
    total: u64,
    state: Mutex<u64>, // remaining reserved bytes
    cv: Condvar,
}

/// Observed worst case on real corpora: a 55 MB .doc peaked ~3 GB inside
/// typst (~55x), a 43 MB image-heavy docx contributed several GB more;
/// big inputs run in a SUBPROCESS (whose exit returns all memory to the
/// OS), so this factor only has to shape concurrency, not perfection.
const SIZE_FACTOR: u64 = 96;
/// Floor for a big-file child slot.
const MIN_RESERVE: u64 = 1024 * 1024 * 1024;
/// Ceiling per document: three concurrent max-size reservations fill a
/// 12 GiB child budget exactly.
const MAX_RESERVE: u64 = 4 * 1024 * 1024 * 1024;

impl MemBudget {
    pub fn new(total: u64) -> Self {
        Self { total, state: Mutex::new(total), cv: Condvar::new() }
    }

    /// The reservation a big-file conversion needs.
    pub fn estimate_for(input_bytes: u64) -> u64 {
        (input_bytes.saturating_mul(SIZE_FACTOR)).clamp(MIN_RESERVE, MAX_RESERVE)
    }

    /// Try to reserve `want` bytes without waiting; `None` when the budget
    /// is exhausted (caller should defer and do other work).
    pub fn try_acquire(self: &Arc<Self>, want: u64) -> Option<MemGuard> {
        let want = want.min(self.total).max(1);
        let mut remaining = self.state.lock().unwrap();
        if *remaining < want {
            return None;
        }
        *remaining -= want;
        Some(MemGuard { budget: Arc::clone(self), amount: want })
    }

    /// Block until `want` bytes (clamped to the whole budget) can be
    /// reserved. Returns a guard that releases on drop.
    pub fn acquire(self: &Arc<Self>, want: u64) -> MemGuard {
        let want = want.min(self.total).max(1);
        let mut remaining = self.state.lock().unwrap();
        while *remaining < want {
            remaining = self.cv.wait(remaining).unwrap();
        }
        *remaining -= want;
        MemGuard { budget: Arc::clone(self), amount: want }
    }
}

pub struct MemGuard {
    budget: Arc<MemBudget>,
    amount: u64,
}

impl Drop for MemGuard {
    fn drop(&mut self) {
        let mut remaining = self.budget.state.lock().unwrap();
        *remaining += self.amount;
        self.budget.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounting_releases_everything() {
        let budget = Arc::new(MemBudget::new(1024));
        {
            let _g = budget.acquire(600);
            assert_eq!(*budget.state.lock().unwrap(), 424);
        }
        assert_eq!(*budget.state.lock().unwrap(), 1024);
    }

    #[test]
    fn try_acquire_defers_when_exhausted() {
        let budget = Arc::new(MemBudget::new(1024));
        let _g1 = budget.acquire(600);
        assert!(budget.try_acquire(600).is_none(), "must defer while exhausted");
        drop(_g1);
        assert!(budget.try_acquire(600).is_some());
    }

    #[test]
    fn second_acquirer_waits_for_release() {
        let budget = Arc::new(MemBudget::new(1024));
        let g1 = budget.acquire(600);
        let b2 = budget.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _g2 = b2.acquire(600); // must block until g1 drops
            tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(150)).is_err(),
            "acquire must block while the budget is exhausted");
        drop(g1);
        assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok(),
            "acquire must proceed after release");
    }

    #[test]
    fn estimate_has_floor_and_ceiling() {
        assert_eq!(MemBudget::estimate_for(1), MIN_RESERVE);
        assert_eq!(MemBudget::estimate_for(u64::MAX / 2), MAX_RESERVE);
        assert_eq!(MemBudget::estimate_for(1024 * 1024), MIN_RESERVE);
        assert_eq!(MemBudget::estimate_for(64 * 1024 * 1024), MAX_RESERVE);
        assert_eq!(MemBudget::estimate_for(20 * 1024 * 1024), 20 * 1024 * 1024 * 96);
    }
}
