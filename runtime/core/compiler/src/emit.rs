//! Builds the executable sections and gates their canonical bytes on PLAN-7.

use commonfabric_core_ir::plan::{
    CodecError, DebugInfo, ExecutablePlan, Header, LineageId, Plan, PlanHash,
    decode_hashed_executable, encode_executable, encode_plan,
};
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE, InstalledPlan, PlanRejection, VerifiedPlan,
    verify_plan_with_imports,
};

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
    emit_with_imports(plan, &[], |_| ()).map(|(artifact, ())| artifact)
}

/// Also returns what `inspect` finds in the verified plan.
fn emit_with_imports<T>(
    plan: &ExecutablePlan,
    imports: &[&InstalledPlan],
    inspect: impl FnOnce(&VerifiedPlan) -> T,
) -> Result<(Artifact, T), EmitError> {
    let bytes = encode_executable(plan).map_err(|e| EmitError::Invalid(e.into()))?;
    let (decoded, hash) =
        decode_hashed_executable(&bytes).map_err(|e| EmitError::Invalid(e.rule.into()))?;
    let verified = verify_plan_with_imports(&decoded, imports).map_err(EmitError::Invalid)?;
    if verified.hash() != hash {
        return Err(EmitError::Invalid(PlanRejection::HashMismatch));
    }
    verified.admit_new().map_err(EmitError::Invalid)?;
    let found = inspect(&verified);
    Ok((Artifact { bytes, hash }, found))
}

/// The client loads only the executable prefix. Keep the codec's authenticated
/// debug frame separate so it can be appended without changing plan identity.
pub(crate) fn with_debug<T>(
    executable: ExecutablePlan,
    debug: DebugInfo,
    imports: &[&InstalledPlan],
    inspect: impl FnOnce(&VerifiedPlan) -> T,
) -> Result<(Artifact, Vec<u8>, T), EmitError> {
    // A server would replace such a plan with the one that this compiler gives.
    debug_assert!(!executable.wraps_stored_field());
    let (artifact, found) = emit_with_imports(&executable, imports, inspect)?;
    let bytes = encode_plan(&Plan {
        executable,
        debug: Some(debug),
    })
    .map_err(EmitError::Encoding)?;
    let frame = bytes
        .strip_prefix(artifact.bytes.as_slice())
        .ok_or(EmitError::Encoding(CodecError::InvalidDebugHash))?;
    Ok((artifact, frame.to_vec(), found))
}
