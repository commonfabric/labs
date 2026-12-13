//! Compiles the entire invocation before creating any test spaces.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use commonfabric_core_compiler::compile_test_file;
use commonfabric_core_workloads::pattern_test::{Report, ResultKind, run_test_plan};

pub fn run(paths: &[PathBuf], seed: u64, json: bool, store_dir: Option<&Path>) -> ExitCode {
    let mut report = Report {
        seed,
        kind: ResultKind::Passed,
        tests: Vec::new(),
        diagnostics: Vec::new(),
    };
    let mut plans = Vec::new();
    for path in paths {
        match compile_test_file(path) {
            Ok(mut plan) => {
                plan.file = path.display().to_string();
                plans.push(plan);
            }
            Err(errors) => {
                report.kind = ResultKind::CompileFailed;
                for mut error in errors {
                    error.file = path.with_file_name(&error.file).display().to_string();
                    report.diagnostics.push(serde_json::json!(error));
                }
            }
        }
    }
    if report.kind == ResultKind::Passed {
        for plan in plans {
            let result = run_test_plan(&plan, seed, store_dir);
            if result.kind == ResultKind::TestFailed {
                report.kind = result.kind;
            }
            for mut test in result.tests {
                // The CLI only needs the display fields after each file finishes.
                test.batch_log = Vec::new();
                report.tests.push(test);
            }
        }
    }
    if json {
        match report.json() {
            Ok(output) => println!("{output}"),
            Err(error) => {
                eprintln!("seed {seed}\nCannot encode the test report: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        print!("{report}");
    }
    report.kind.exit_code().into()
}
