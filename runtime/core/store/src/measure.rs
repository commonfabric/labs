//! Counts what the server does for its open pages. For the measuring branch only.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

macro_rules! counts {
    ($($name:ident)*) => {
        $(pub static $name: AtomicU64 = AtomicU64::new(0);)*

        /// Returns every count since the last call and starts again at 0.
        pub fn take() -> Vec<(&'static str, u64)> {
            vec![$((stringify!($name), $name.swap(0, Relaxed))),*]
        }

        /// The sum of all counts, to notice that work goes on.
        pub fn total() -> u64 {
            [$(&$name),*].iter().map(|n| n.load(Relaxed)).sum()
        }
    };
}

// The rows that SQLite returned; the views evaluated for pages and the rows that
// this took; how often a page parked its results; the text fields whose
// history was read, and the edits in them; the rows on which a trigger query
// ran; the markers looked at for a deleted row; the rows collected for a
// reader; the editors refreshed.
counts!(SQL VIEWS SCANNED PARKS TEXTS EDITS TRIGGER MARKERS COLLECTED EDITORS
    // Microseconds: pages after a commit, and in them the load of rows, the views
    // with their checks, the views alone, and the release to the reader.
    US_PAGE PAGES US_LOAD US_PROJECT US_VIEWS US_RELEASE
    // And before the commit: the load of rows for the handler, the review of the
    // pressed control, and in it the load of the page and its views.
    US_HANDLER_LOAD US_REVIEW US_REVIEW_LOAD US_REVIEW_VIEWS REVIEWS);

pub fn add(count: &AtomicU64, n: u64) {
    count.fetch_add(n, Relaxed);
}

/// Adds the time until it is dropped.
pub struct Timer(&'static AtomicU64, std::time::Instant);

pub fn time(count: &'static AtomicU64) -> Timer {
    Timer(count, std::time::Instant::now())
}

impl Drop for Timer {
    fn drop(&mut self) {
        add(self.0, self.1.elapsed().as_micros() as u64);
    }
}
