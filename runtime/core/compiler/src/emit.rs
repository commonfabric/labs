//! Builds the executable sections and gates their canonical bytes on PLAN-7.

use commonfabric_core_ir::plan::{
    CodecError, ExecutablePlan, Header, LineageId, PlanHash, encode_executable,
};
use commonfabric_core_verify::{BOOTSTRAP_EXECUTION_PROFILE, PlanRejection, verify_plan};

#[derive(Debug, PartialEq, Eq)]
pub struct Artifact {
    pub bytes: Vec<u8>,
    pub hash: PlanHash,
}

#[derive(Debug)]
pub enum EmitError {
    Invalid(PlanRejection),
    Encoding(CodecError),
}

/// Creates an empty plan for lowering to populate under the bootstrap profile.
pub fn new_plan(lineage: LineageId) -> ExecutablePlan {
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage,
        },
        types: vec![],
        relations: Default::default(),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: vec![],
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

/// Publishes bytes only after the verifier accepts the complete executable.
pub fn emit(plan: &ExecutablePlan) -> Result<Artifact, EmitError> {
    let verified = verify_plan(plan).map_err(EmitError::Invalid)?;
    Ok(Artifact {
        bytes: encode_executable(plan).map_err(EmitError::Encoding)?,
        hash: verified.hash(),
    })
}
