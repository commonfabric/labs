//! Versioned row-client and tooling entry points for native and WebAssembly hosts.

#![forbid(unsafe_code)]

#[cfg(feature = "tooling")]
use commonfabric_core_ir::plan::ProfileHash;
use commonfabric_core_ir::plan::{PlanHash, PlanMap};
#[cfg(feature = "tooling")]
use commonfabric_core_verify::InstalledProgram;
#[cfg(feature = "tooling")]
use plan::{Location, Refusal};

#[cfg(feature = "tooling")]
pub use commonfabric_core_protocol::administration;
#[cfg(feature = "tooling")]
mod batch;
mod browser;
#[cfg(not(feature = "tooling"))]
mod browser_install;
#[cfg(feature = "tooling")]
pub use commonfabric_core_protocol::collaborative;
#[cfg(feature = "tooling")]
pub use commonfabric_core_protocol::describe;
#[cfg(feature = "tooling")]
mod flows;
#[cfg(feature = "tooling")]
mod operations;
#[cfg(feature = "tooling")]
pub use commonfabric_core_protocol::outcome_query;
#[cfg(feature = "tooling")]
mod plan;
#[cfg(feature = "tooling")]
pub mod resolve {
    pub use crate::browser::{mount_delivery, released_mounts};
    pub use commonfabric_core_protocol::resolve::*;
}
#[cfg(feature = "tooling")]
pub use commonfabric_core_protocol::session;
#[cfg(feature = "tooling")]
pub mod space {
    use crate::wire::Writer;
    pub use commonfabric_core_protocol::space::*;
    /// Encodes an authorized reserved view with the ordinary projection
    /// dictionary, including row existence and field labels.
    pub fn projection(
        view: u32,
        edits: &[commonfabric_core_exec::client::views::Edit],
        delta: bool,
    ) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        w.u32(delta.into()).ok()?;
        if delta {
            w.byte(3).ok()?;
        }
        let changes = [(
            (commonfabric_core_ir::plan::ViewId(view), 0),
            edits.to_vec(),
        )]
        .into();
        crate::browser::views::write(&mut w, &changes, &Clone::clone).ok()?;
        Some(w.finish())
    }
}
pub use commonfabric_core_protocol::interaction;
use commonfabric_core_protocol::wire;

pub use browser::outcome;
pub use browser::server::{encode_first, encode_first_for, encode_frame, encode_frame_for};
#[cfg(feature = "tooling")]
pub use browser::server::{join_frame_identifiers, join_frame_policies};
#[cfg(feature = "tooling")]
pub use browser::source;
pub use browser::{NewRows, event_arguments, view_parameters};
#[cfg(feature = "tooling")]
pub use flows::check_flows;
#[cfg(feature = "tooling")]
pub use operations::run_operation;

pub use commonfabric_core_protocol::MAX_FRAME_BYTES;

/// Execution profile for v1 of the verified pure scalar ABI.
#[cfg(feature = "tooling")]
pub const SCALAR_PROFILE: ProfileHash = ProfileHash(*b"commonfabric-m1-scalar-profile-1");

const MAX_PLANS: usize = 32;
const MAX_INSTALLED_BYTES: usize = 32 * 1024 * 1024;
#[cfg(feature = "tooling")]
const MAX_FUEL: u64 = 32 * 1024 * 1024;

use commonfabric_core_protocol::{Error, Result};

fn reply(result: Result<wire::Writer>) -> Vec<u8> {
    match result {
        Ok(writer) => writer.finish(),
        Err(error) => error.reply(),
    }
}

/// Installed, immutable programs owned by one host instance.
#[derive(Default)]
pub struct Core {
    #[cfg(feature = "tooling")]
    plans: Vec<InstalledProgram>,
    handles: PlanMap<PlanHash, u32>,
    installed_bytes: usize,
    last_handle: u32,
    browser: commonfabric_core_exec::client::BrowserCore,
    retired: Vec<commonfabric_core_exec::render::Change>,
}

impl Core {
    /// Installs canonical executable bytes after checking the digest and function table.
    /// Duplicate executable plans return the existing handle.
    #[cfg(feature = "tooling")]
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
    #[cfg(feature = "tooling")]
    pub fn evaluate_batch(&self, bytes: &[u8]) -> Vec<u8> {
        let handle_base = self.last_handle - self.plans.len() as u32;
        reply(batch::evaluate(&self.plans, handle_base, bytes))
    }

    #[cfg(feature = "tooling")]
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
        let (plan, digest) = ir::decode_hashed_executable(executable).map_err(Refusal::decode)?;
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

#[cfg(all(feature = "tooling", not(target_arch = "wasm32")))]
pub fn decode_projection(
    bytes: &[u8],
    delta: bool,
) -> Option<commonfabric_core_exec::client::views::Changes> {
    commonfabric_core_protocol::payload::decode_projection_as(bytes, delta)
}

/// For the trial only.
pub fn trial_steps() -> u64 {
    commonfabric_core_exec::client::TRIAL_STEPS.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) mod tests {
    use commonfabric_core_ir::plan::{self as ir, ProfileHash};

    use super::*;

    /// Returns a plan that declares nothing.
    pub(crate) fn plan(
        language_version: u32,
        execution_profile: ProfileHash,
    ) -> ir::ExecutablePlan {
        ir::ExecutablePlan {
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
        }
    }

    fn install_frame(language_version: u32, execution_profile: ProfileHash) -> Vec<u8> {
        encode_install(&plan(language_version, execution_profile))
    }

    fn encode_install(plan: &ir::ExecutablePlan) -> Vec<u8> {
        let mut frame = b"CRAB\x01".to_vec();
        frame.extend(ir::executable_hash(plan).unwrap().0);
        frame.extend(ir::encode_executable(plan).unwrap());
        frame
    }

    #[cfg(not(feature = "tooling"))]
    #[test]
    fn browser_install_preserves_verifier_limits_after_digest_validation() {
        use commonfabric_core_verify::{BOOTSTRAP_EXECUTION_PROFILE, MAX_STRING_UNITS};

        let bytes = install_frame(1, BOOTSTRAP_EXECUTION_PROFILE);
        let mut plan = ir::decode_executable(&bytes[37..]).unwrap();
        plan.types.push(ir::TypeDef::String);
        plan.constants.push(ir::Constant::Value {
            ty: ir::TypeId(0),
            value: ir::Literal::String {
                value: ir::Text::from_utf16(&vec![97; MAX_STRING_UNITS + 1]),
            },
        });
        let mut frame = encode_install(&plan);
        let mut core = Core::default();
        assert_eq!(core.install(&frame), Error::Limit.reply());
        frame[5] ^= 1;
        assert_eq!(core.install(&frame), Error::Digest.reply());
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn install_refusal_names_the_language_version_field() {
        assert_eq!(
            Core::default().install(&install_frame(2, SCALAR_PROFILE)),
            wire::Writer::error(
                "invalid_plan",
                r#"{"rule":"language version","location":{"kind":"field","section":"header","field":"language_version"}}"#,
            ),
        );
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn install_refusal_names_the_execution_profile_field() {
        assert_eq!(
            Core::default().install(&install_frame(1, ProfileHash([0; 32]))),
            wire::Writer::error(
                "invalid_plan",
                r#"{"rule":"execution profile","location":{"kind":"field","section":"header","field":"execution_profile"}}"#,
            ),
        );
    }

    #[cfg(not(feature = "tooling"))]
    #[test]
    fn browser_install_verifies_the_row_profile_and_digest_before_assigning_handles() {
        use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;

        let mut core = Core::default();
        let frame = install_frame(1, BOOTSTRAP_EXECUTION_PROFILE);
        let digest: [u8; 32] = frame[5..37].try_into().unwrap();
        let mut bad_digest = frame.clone();
        bad_digest[5] ^= 1;
        assert_eq!(core.install(&bad_digest), Error::Digest.reply());
        let mut oversized = frame.clone();
        oversized.resize(MAX_FRAME_BYTES, 0);
        assert_eq!(core.install(&oversized), Error::Limit.reply());
        let invalid = install_frame(1, ProfileHash([0; 32]));
        assert_eq!(core.install(&invalid), Error::Plan.reply());
        let wrong_language = install_frame(2, BOOTSTRAP_EXECUTION_PROFILE);
        assert_eq!(core.install(&wrong_language), Error::Plan.reply());
        let installed = wire::Writer::installed(1, digest).finish();
        assert_eq!(core.install(&frame), installed);
        assert_eq!(core.install(&frame), installed);
        core.reset();
        assert_eq!(
            core.install(&frame),
            wire::Writer::installed(2, digest).finish()
        );
    }
}

#[cfg(all(feature = "tooling", not(target_arch = "wasm32")))]
pub mod material;

#[cfg(all(feature = "tooling", not(target_arch = "wasm32")))]
pub mod peer;
