//! Search operands and result fields shared by the executor builds.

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
