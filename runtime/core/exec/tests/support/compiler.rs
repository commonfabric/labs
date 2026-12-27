//! Compiles a fixture in the test's own process. A test that starts Cargo
//! replaces the compiler program that other tests of the same run start and
//! measure.

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
};

/// Compiles the only pattern of a module.
pub fn compile(source: &str) -> CompiledPlan {
    let response = compile_in_process(&CompileRequest {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    match response {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => *compiled,
        response => panic!("{response:?}"),
    }
}
