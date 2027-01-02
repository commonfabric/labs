//! Bounded CRAB messages and portable values for hosts and native clients.
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
pub use commonfabric_core_store::schema::admin;
pub mod argument;
pub use commonfabric_core_cose as cose;
pub mod interaction;
pub mod payload;
pub mod place;
pub mod statement;
pub mod wire;
pub use payload::outcome;
#[cfg(feature = "tooling")]
pub use payload::source;
#[cfg(feature = "tooling")]
#[cfg(not(target_arch = "wasm32"))]
pub mod lifecycle;
#[cfg(feature = "tooling")]
#[cfg(not(target_arch = "wasm32"))]
pub mod protocol;
pub use commonfabric_core_oplib::text::MAX_STRING_UNITS;
pub const MAX_IDENTIFIER_BYTES: usize = 65_536;
/// Maximum size of a tab's own values in one event or subscription.
pub const MAX_SESSION_VALUES: usize = 65_536;

#[cfg(feature = "tooling")]
pub mod administration;
#[cfg(feature = "tooling")]
pub mod collaborative;
#[cfg(feature = "tooling")]
pub mod describe;
#[cfg(feature = "tooling")]
pub mod outcome_query;
#[cfg(feature = "tooling")]
pub mod presence;
#[cfg(feature = "tooling")]
pub mod resolve;
#[cfg(feature = "tooling")]
pub mod session;
#[cfg(feature = "tooling")]
pub mod space;
/// Maximum request or reply size, including the envelope.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024 + 64;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Version,
    Encoding,
    Limit,
    Handle,
    Arguments,
    Label,
    Handler,
    Unsupported,
    Unavailable,
    Runtime,

    Digest,

    Plan,
    /// The number of a kind in an answer that this build does not know.
    #[cfg(feature = "tooling")]
    UnknownKind(u8),
    #[cfg(feature = "tooling")]
    UnknownPolicy(u32),
    #[cfg(feature = "tooling")]
    UnknownOperation,
    #[cfg(feature = "tooling")]
    ScalarFault(commonfabric_core_oplib::Fault),
}

impl Error {
    pub fn reply(self) -> Vec<u8> {
        #[cfg(feature = "tooling")]
        use commonfabric_core_oplib::Fault;
        let code = match self {
            Self::Version => "unsupported_frame",
            Self::Encoding => "invalid_encoding",
            Self::Limit => "limit_exceeded",
            Self::Handle => "unknown_handle",
            Self::Arguments => "invalid_arguments",
            Self::Label => "invalid_label",
            Self::Handler => "handler",
            Self::Unsupported => "unsupported",
            Self::Unavailable => "unavailable",
            Self::Runtime => "runtime_fault",

            Self::Digest => "digest_mismatch",

            Self::Plan => "invalid_plan",
            #[cfg(feature = "tooling")]
            Self::UnknownKind(_) => "invalid_encoding",
            #[cfg(feature = "tooling")]
            Self::UnknownPolicy(id) => {
                return wire::Writer::error("unknown_policy", &id.to_string());
            }
            #[cfg(feature = "tooling")]
            Self::UnknownOperation => "unknown_operation",
            #[cfg(feature = "tooling")]
            Self::ScalarFault(Fault::Fuel) => "fuel_exhausted",
            #[cfg(feature = "tooling")]
            Self::ScalarFault(Fault::Range) => "range_error",
            #[cfg(feature = "tooling")]
            Self::ScalarFault(Fault::Syntax) => "syntax_error",
        };
        wire::Writer::error(code, "")
    }
}
