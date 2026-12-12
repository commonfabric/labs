//! Versioned batch entry points shared by native and WebAssembly hosts.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{PlanHash, ProfileHash};
use commonfabric_core_verify::InstalledProgram;
use plan::{Location, Refusal};

mod batch;
mod browser;
mod flows;
mod operations;
mod plan;
mod wire;

pub use browser::server::{encode_first, encode_frame};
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

#[derive(Debug)]
enum Error {
    Version,
    Encoding,
    Limit,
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
    last_handle: u32,
    browser: commonfabric_core_exec::client::BrowserCore,
}

impl Core {
    /// Installs canonical executable bytes after checking the digest and function table.
    /// Duplicate executable plans return the existing handle.
    pub fn install(&mut self, bytes: &[u8]) -> Vec<u8> {
        match self.install_plan(bytes) {
            Ok(writer) => writer.finish(),
            Err(refusal) => refusal.reply(),
        }
    }

    /// Releases installed programs while preserving the handle sequence.
    pub fn reset(&mut self) {
        *self = Self {
            last_handle: self.last_handle,
            ..Self::default()
        };
    }

    /// Evaluates the entire batch using a previously installed handle.
    pub fn evaluate_batch(&self, bytes: &[u8]) -> Vec<u8> {
        let handle_base = self.last_handle - self.plans.len() as u32;
        reply(batch::evaluate(&self.plans, handle_base, bytes))
    }

    fn install_plan(&mut self, bytes: &[u8]) -> std::result::Result<wire::Writer, Refusal> {
        use commonfabric_core_ir::plan as ir;

        let mut input = wire::Reader::new(bytes).map_err(|error| match error {
            Error::Limit => Refusal::limit("frame byte limit", Location::section("frame")),
            _ => Refusal::new(
                "unsupported_frame",
                "frame version",
                Location::section("frame"),
            ),
        })?;
        let claimed = PlanHash(input.fixed().map_err(|_| {
            Refusal::new(
                "invalid_encoding",
                "missing claimed digest",
                Location::section("digest"),
            )
        })?);
        let executable = input.rest();
        let plan = ir::decode_executable_located(executable).map_err(Refusal::decode)?;
        let digest = ir::executable_hash(&plan).map_err(|error| {
            Refusal::new(
                "invalid_plan",
                format!("{error:?}"),
                Location::section("executable"),
            )
        })?;
        if digest != claimed {
            return Err(Refusal::new(
                "digest_mismatch",
                "executable digest",
                Location::section("digest"),
            ));
        }

        let handle = if let Some(&handle) = self.handles.get(&digest) {
            handle
        } else {
            if self.plans.len() >= MAX_PLANS {
                return Err(Refusal::limit(
                    "installed plan count",
                    Location::section("executable"),
                ));
            }
            let handle = self.last_handle.checked_add(1).ok_or_else(|| {
                Refusal::limit("plan handle exhaustion", Location::section("executable"))
            })?;
            let projected = plan::project(&plan)?;
            let scalar_bytes = plan::encode(&projected)?;
            let total = self.installed_bytes + scalar_bytes.len();
            if total > MAX_INSTALLED_BYTES {
                return Err(Refusal::limit(
                    "installed program byte limit",
                    Location::section("functions"),
                ));
            }
            let program = plan::verify(projected, &scalar_bytes)?;
            self.plans.push(program);
            self.handles.insert(digest, handle);
            self.installed_bytes = total;
            self.last_handle = handle;
            handle
        };
        Ok(wire::Writer::installed(handle, digest.0))
    }
}

#[cfg(test)]
mod tests {
    use commonfabric_core_ir::plan as ir;

    use super::*;

    fn install_with_header(language_version: u32, execution_profile: ProfileHash) -> Vec<u8> {
        let plan = ir::ExecutablePlan {
            header: ir::Header {
                format_version: 1,
                language_version,
                execution_profile,
                lineage: ir::LineageId([0; 32]),
            },
            types: Vec::new(),
            relations: Default::default(),
            inputs: Default::default(),
            queries: Default::default(),
            views: Default::default(),
            constants: Vec::new(),
            functions: Vec::new(),
            handlers: Default::default(),
            rules: Default::default(),
            effects: Default::default(),
            templates: Default::default(),
            sub_plans: Default::default(),
            policies: Default::default(),
            labels: Default::default(),
            interface: Default::default(),
        };
        let mut frame = b"CRAB\x01".to_vec();
        frame.extend(ir::executable_hash(&plan).unwrap().0);
        frame.extend(ir::encode_executable(&plan).unwrap());
        Core::default().install(&frame)
    }

    #[test]
    fn install_refusal_names_the_language_version_field() {
        assert_eq!(
            install_with_header(2, SCALAR_PROFILE),
            wire::Writer::error(
                "invalid_plan",
                r#"{"rule":"language version","location":{"kind":"field","section":"header","field":"language_version"}}"#,
            ),
        );
    }

    #[test]
    fn install_refusal_names_the_execution_profile_field() {
        assert_eq!(
            install_with_header(1, ProfileHash([0; 32])),
            wire::Writer::error(
                "invalid_plan",
                r#"{"rule":"execution profile","location":{"kind":"field","section":"header","field":"execution_profile"}}"#,
            ),
        );
    }
}
