//! Versioned byte entry points for the portable core.

#![forbid(unsafe_code)]

mod flows;
mod operations;

pub use flows::{MAX_FLOW_REQUEST_BYTES, check_flows};
#[cfg(feature = "text")]
pub use operations::run_text;
pub use operations::{MAX_OPERATION_REQUEST_BYTES, run_operation, run_search};
