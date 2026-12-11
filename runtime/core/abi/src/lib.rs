//! Versioned batch entry points shared by native and WebAssembly hosts.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{PlanHash, ProfileHash};
use commonfabric_core_verify::InstalledProgram;

mod batch;
mod flows;
mod operations;
mod plan;
mod wire;

pub use flows::check_flows;
pub use operations::run_operation;

/// Maximum request or reply size, including the envelope.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024 + 64;

/// Execution profile for v1 of the verified pure scalar ABI.
pub const SCALAR_PROFILE: ProfileHash = ProfileHash(*b"commonfabric-m1-scalar-profile-1");

const MAX_PLANS: usize = 32;
const MAX_INSTALLED_BYTES: usize = 32 * 1024 * 1024;
const MAX_FUEL: u64 = 32 * 1024 * 1024;

type Result<T> = std::result::Result<T, Error>;

enum Error {
    Version,
    Encoding,
    Limit,
    Digest,
    Plan(&'static str),
    Verify(commonfabric_core_verify::Rejection),
    Handle,
    Arguments,
    Label,
    UnknownPolicy(u32),
    UnknownOperation,
    Operation(commonfabric_core_oplib::Fault),
}

impl Error {
    fn reply(self) -> Vec<u8> {
        use commonfabric_core_oplib::Fault;
        let (code, detail) = match self {
            Self::Version => ("unsupported_frame", String::new()),
            Self::Encoding => ("invalid_encoding", String::new()),
            Self::Limit => ("limit_exceeded", String::new()),
            Self::Digest => ("digest_mismatch", String::new()),
            Self::Plan(reason) => ("invalid_plan", reason.into()),
            Self::Verify(reason) => ("verification_failed", format!("{reason:?}")),
            Self::Handle => ("unknown_handle", String::new()),
            Self::Arguments => ("invalid_arguments", String::new()),
            Self::Label => ("invalid_label", String::new()),
            Self::UnknownPolicy(id) => ("unknown_policy", id.to_string()),
            Self::UnknownOperation => ("unknown_operation", String::new()),
            Self::Operation(Fault::Fuel) => ("fuel_exhausted", String::new()),
            Self::Operation(Fault::Range) => ("range_error", String::new()),
            Self::Operation(Fault::Syntax) => ("syntax_error", String::new()),
        };
        wire::Writer::error(code, &detail)
    }
}

fn reply(result: Result<wire::Writer>) -> Vec<u8> {
    match result {
        Ok(writer) => writer.finish(),
        Err(error) => error.reply(),
    }
}

/// Installed, immutable programs owned by one host instance.
#[derive(Default)]
pub struct Core {
    plans: Vec<InstalledProgram>,
    handles: BTreeMap<PlanHash, u32>,
    installed_bytes: usize,
}

impl Core {
    /// Installs canonical executable bytes after checking the digest and function table.
    /// Duplicate executable plans return the existing handle.
    pub fn install(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply(self.install_plan(bytes))
    }

    /// Evaluates the entire batch using a previously installed handle.
    pub fn evaluate_batch(&self, bytes: &[u8]) -> Vec<u8> {
        reply(batch::evaluate(&self.plans, bytes))
    }

    fn install_plan(&mut self, bytes: &[u8]) -> Result<wire::Writer> {
        let mut input = wire::Reader::new(bytes)?;
        let claimed = PlanHash(input.fixed()?);
        let executable = input.rest();
        let plan = commonfabric_core_ir::plan::decode_executable(executable)
            .map_err(|_| Error::Plan("canonical executable encoding"))?;
        let digest = commonfabric_core_ir::plan::executable_hash(&plan)
            .map_err(|_| Error::Plan("canonical executable digest"))?;
        if digest != claimed {
            return Err(Error::Digest);
        }

        let mut output = wire::Writer::success();
        let handle = if let Some(&handle) = self.handles.get(&digest) {
            handle
        } else {
            if self.plans.len() >= MAX_PLANS {
                return Err(Error::Limit);
            }
            let scalar_bytes = plan::project(&plan)?;
            let total = self.installed_bytes + scalar_bytes.len();
            if total > MAX_INSTALLED_BYTES {
                return Err(Error::Limit);
            }
            let program =
                InstalledProgram::install(&scalar_bytes).map_err(|error| match error {
                    commonfabric_core_verify::InstallError::Verification(reason) => {
                        Error::Verify(reason)
                    }
                    commonfabric_core_verify::InstallError::Encoding(_) => Error::Encoding,
                })?;
            let handle = self.plans.len() as u32 + 1;
            self.plans.push(program);
            self.handles.insert(digest, handle);
            self.installed_bytes = total;
            handle
        };
        output.u32(handle)?;
        output.bytes(&digest.0)?;
        Ok(output)
    }
}
