//! Versioned byte entry points for the portable core.

#![forbid(unsafe_code)]

#[cfg(feature = "callback")]
mod callback;
mod flows;
mod operations;
#[cfg(feature = "callback")]
mod structured;

pub use flows::{MAX_FLOW_REQUEST_BYTES, check_flows};
#[cfg(feature = "callback")]
pub use operations::run_callback;
#[cfg(feature = "text")]
pub use operations::run_text;
pub use operations::{MAX_OPERATION_REQUEST_BYTES, run_operation, run_search};
