//! Search operands and result fields shared by the executor builds.

/// Allocates the inputs of a local text scan only when this build runs one.
pub fn scan_buffer<T>(capacity: usize) -> Vec<T> {
    if crate::search::LOCAL_SCAN {
        Vec::with_capacity(capacity)
    } else {
        Vec::new()
    }
}

#[derive(Default)]
pub struct Options {
    pub weights: Option<Vec<f64>>,
    pub any: bool,
    pub prefix: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Span {
    pub field: usize,
    pub start: usize,
    pub end: usize,
}

pub struct Hit {
    pub position: usize,
    pub score: f64,
    pub spans: Vec<Span>,
}
