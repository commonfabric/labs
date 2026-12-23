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
        ExecutablePlan, decode_plan, encode_executable, encode_plan, executable_hash,
    };

    /// Changes the plan of the entry pattern. Linked plans keep theirs.
    pub type Edit = Arc<dyn Fn(&mut ExecutablePlan) + Send + Sync>;

    static BUILDS: Mutex<BTreeMap<String, (String, Edit)>> = Mutex::new(BTreeMap::new());

    /// Selects the build that compiles `lineage` from now on.
    pub fn select(
        lineage: &str,
        version: &str,
        edit: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) {
        BUILDS
            .lock()
            .unwrap()
            .insert(lineage.into(), (version.into(), Arc::new(edit)));
    }

    /// Returns `lineage` to the compiler of this build.
    pub fn clear(lineage: &str) {
        BUILDS.lock().unwrap().remove(lineage);
    }

    pub(super) fn apply(lineage: &str, mut compiled: Box<CompiledPlan>) -> Box<CompiledPlan> {
        let Some((version, edit)) = BUILDS.lock().unwrap().get(lineage).cloned() else {
            return compiled;
        };
        // One compile names one compiler, in the debug frame of each plan.
        let rebuild = |bytes: &mut Vec<u8>, frame: &mut Vec<u8>, edit: Option<&Edit>| {
            let mut plan = decode_plan(&[bytes.as_slice(), frame].concat()).unwrap();
            plan.debug.as_mut().unwrap().compiler_version = version.clone();
            if let Some(edit) = edit {
                edit(&mut plan.executable);
            }
            *bytes = encode_executable(&plan.executable).unwrap();
            *frame = encode_plan(&plan).unwrap().split_off(bytes.len());
            executable_hash(&plan.executable).unwrap().0
        };
        for link in &mut compiled.links {
            rebuild(&mut link.plan_bytes, &mut link.debug_frame, None);
        }
        compiled.plan_hash = rebuild(
            &mut compiled.plan_bytes,
            &mut compiled.debug_frame,
            Some(&edit),
        );
        compiled
    }
}
