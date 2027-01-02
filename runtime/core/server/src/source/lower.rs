//! Adapts the compile pool's executable for independent server verification.

use commonfabric_core_compiler::{Analysis, CompileRequest, CompiledPlan, Diagnostic, Severity};

use super::PlanEmitter;

/// Uses the plan and lock produced by the same native compilation.
pub struct NativeEmitter;

impl PlanEmitter for NativeEmitter {
    fn emit(
        &self,
        request: &CompileRequest,
        lineage: &str,
        _: &Analysis,
        executable: Option<Box<CompiledPlan>>,
    ) -> Result<Box<CompiledPlan>, Vec<Diagnostic>> {
        let Some(compiled) = executable else {
            return Err(vec![Diagnostic {
                file: request.entry.clone(),
                line: 1,
                column: 1,
                rule: "PLAN-19".into(),
                severity: Severity::Error,
                message: "A save requires one entry pattern.".into(),
            }]);
        };
        #[cfg(feature = "measure")]
        let compiled = other_compiler::apply(lineage, compiled);
        #[cfg(not(feature = "measure"))]
        let _ = lineage;
        Ok(compiled)
    }
}

/// Stands in for another build of the compiler, one whose plan for the same
/// source differs. It applies to one lineage, so tests that run in parallel
/// do not affect each other.
#[doc(hidden)]
#[cfg(feature = "measure")]
pub mod other_compiler {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    use commonfabric_core_compiler::CompiledPlan;
    use commonfabric_core_ir::plan::{
        ExecutablePlan, SubPlanTarget, decode_plan, encode_executable, encode_plan, executable_hash,
    };

    #[derive(Clone, Copy, PartialEq)]
    enum Target {
        Entry,
        Linked,
        Both,
    }

    #[derive(Clone)]
    struct Build {
        version: String,
        edit: Arc<dyn Fn(&mut ExecutablePlan) + Send + Sync>,
        target: Target,
    }

    static BUILDS: Mutex<BTreeMap<String, Build>> = Mutex::new(BTreeMap::new());

    fn insert(
        lineage: &str,
        version: &str,
        target: Target,
        edit: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) {
        let build = Build {
            version: version.into(),
            edit: Arc::new(edit),
            target,
        };
        BUILDS.lock().unwrap().insert(lineage.into(), build);
    }

    /// Selects the build that compiles `lineage` from now on. It changes the
    /// plan of the entry pattern, and linked plans stay as they are.
    pub fn select(
        lineage: &str,
        version: &str,
        edit: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) {
        insert(lineage, version, Target::Entry, edit);
    }

    /// Selects a build that changes the linked plans too.
    pub fn select_with_links(
        lineage: &str,
        version: &str,
        edit: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) {
        insert(lineage, version, Target::Both, edit);
    }

    /// Selects a build that changes only the plans that the entry links.
    pub fn select_linked(
        lineage: &str,
        version: &str,
        edit: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) {
        insert(lineage, version, Target::Linked, edit);
    }

    /// Returns `lineage` to the compiler of this build.
    pub fn clear(lineage: &str) {
        BUILDS.lock().unwrap().remove(lineage);
    }

    /// Returns what the selected build gives in place of `compiled`.
    pub fn apply(lineage: &str, mut compiled: Box<CompiledPlan>) -> Box<CompiledPlan> {
        let Some(build) = BUILDS.lock().unwrap().get(lineage).cloned() else {
            return compiled;
        };
        let mut hashes = BTreeMap::new();
        // One compile names one compiler, in the debug frame of each plan.
        let mut rebuild = |hash: [u8; 32], bytes: &mut Vec<u8>, frame: &mut Vec<u8>, edits| {
            let mut plan = decode_plan(&[bytes.as_slice(), frame].concat()).unwrap();
            plan.debug.as_mut().unwrap().compiler_version = build.version.clone();
            for sub_plan in plan.executable.sub_plans.values_mut() {
                if let SubPlanTarget::Plan { hash } = &mut sub_plan.target {
                    hash.0 = hashes[&hash.0];
                }
            }
            if edits {
                (build.edit)(&mut plan.executable);
            }
            *bytes = encode_executable(&plan.executable).unwrap();
            *frame = encode_plan(&plan).unwrap().split_off(bytes.len());
            let new = executable_hash(&plan.executable).unwrap().0;
            hashes.insert(hash, new);
            new
        };
        for link in &mut compiled.links {
            link.plan_hash = rebuild(
                link.plan_hash,
                &mut link.plan_bytes,
                &mut link.debug_frame,
                build.target != Target::Entry,
            );
        }
        compiled.plan_hash = rebuild(
            compiled.plan_hash,
            &mut compiled.plan_bytes,
            &mut compiled.debug_frame,
            build.target != Target::Linked,
        );
        compiled
    }
}
