//! Adapts the compile pool's executable for independent server verification.

use commonfabric_core_compiler::{Analysis, CompileRequest, CompiledPlan, Diagnostic, Severity};

use super::PlanEmitter;

/// Uses the plan and lock produced by the same native compilation.
pub struct NativeEmitter;

impl PlanEmitter for NativeEmitter {
    fn emit(
        &self,
        request: &CompileRequest,
        _: &str,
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
        Ok(compiled)
    }
}
