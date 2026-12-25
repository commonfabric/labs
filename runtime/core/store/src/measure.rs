//! Counts what the server does for its open pages. For the measuring branch only.

#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

unsafe extern "C" {
    fn cf_store_flush_nanos() -> u64;
}

/// The microseconds that flushes to the disk took since the last call.
fn flushed() -> u64 {
    // SAFETY: the function only swaps a counter.
    unsafe { cf_store_flush_nanos() / 1000 }
}

macro_rules! counts {
    ($($name:ident)*) => {
        $(pub static $name: AtomicU64 = AtomicU64::new(0);)*

        /// Returns every count since the last call and starts again at 0.
        pub fn take() -> Vec<(&'static str, u64)> {
            let mut all = vec![$((stringify!($name), $name.swap(0, Relaxed))),*];
            all.push(("US_FLUSH", flushed()));
            all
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
    US_HANDLER_LOAD US_REVIEW US_REVIEW_LOAD US_REVIEW_VIEWS REVIEWS
    // The steps of a press: all of it, the handler, the triggers of calls, the
    // commit, the shared image, what follows for the store, and the pages.
    US_INVOKE US_EXECUTE US_ISSUES US_COMMIT US_INSTALL US_REOPEN US_PUBLISH
    // Outside of these: the wait for the turn, and encoding and queueing.
    US_WAIT US_SEND
    // In a page: the parts, and the load of a part's rows.
    US_PARTS US_MEMBER
    // Freeing the world of a page, and that of a handler.
    US_FREE US_HANDLER_FREE
    // The worlds built, their rows and their time: for the page's own
    // instance, for another one of its space, and for another space.
    WORLDS_OWN ROWS_OWN US_OWN WORLDS_SPACE ROWS_SPACE US_SPACE WORLDS_FAR ROWS_FAR US_FAR
    // The same outside of a page, as for a handler.
    WORLDS_PRESS ROWS_PRESS US_PRESS
    // The lists of the page, and those with a field of a person or session.
    LISTS LISTS_SCOPED);

type Place = ([u8; 32], [u8; 32]);

thread_local! {
    static HERE: std::cell::Cell<Option<Place>> = const { std::cell::Cell::new(None) };
}

/// Until this is dropped, a page of this space and instance is made.
pub struct Here(Option<Place>);

pub fn here(space: [u8; 32], instance: [u8; 32]) -> Here {
    Here(HERE.replace(Some((space, instance))))
}

impl Drop for Here {
    fn drop(&mut self) {
        HERE.set(self.0);
    }
}

/// The counts of worlds, rows and time for an instance that a page reads.
pub fn place(space: [u8; 32], instance: [u8; 32]) -> [&'static AtomicU64; 3] {
    match HERE.get() {
        None => [&WORLDS_PRESS, &ROWS_PRESS, &US_PRESS],
        Some(here) if here == (space, instance) => [&WORLDS_OWN, &ROWS_OWN, &US_OWN],
        Some((here, _)) if here == space => [&WORLDS_SPACE, &ROWS_SPACE, &US_SPACE],
        Some(_) => [&WORLDS_FAR, &ROWS_FAR, &US_FAR],
    }
}

thread_local! {
    static FREEING: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

/// Declared before a value, this is dropped after it and adds the time since the
/// [`FreeStart`] that was declared after the value.
pub struct FreeEnd(pub &'static AtomicU64);
pub struct FreeStart;

impl Drop for FreeStart {
    fn drop(&mut self) {
        FREEING.set(Some(std::time::Instant::now()));
    }
}

impl Drop for FreeEnd {
    fn drop(&mut self) {
        if let Some(start) = FREEING.take() {
            add(self.0, start.elapsed().as_micros() as u64);
        }
    }
}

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
