//! Versioned byte entry points for the portable core.

#![forbid(unsafe_code)]

mod flows;

pub use flows::{MAX_FLOW_REQUEST_BYTES, check_flows};
