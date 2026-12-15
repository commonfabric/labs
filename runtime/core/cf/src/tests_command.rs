//! Compiles the entire invocation before creating any test spaces.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use commonfabric_core_compiler::compile_test_file;
use commonfabric_core_workloads::pattern_test::{Report, ResultKind, run_test_plan};

fn test_files(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if !path.is_dir() {
        return Ok(vec![path.to_owned()]);
    }
    let mut files = Vec::new();
    collect_tests(path, &mut files)?;
    if files.is_empty() {
        return Err(std::io::Error::other("No pattern test files"));
    }
    files.sort();
    Ok(files)
}

/// Traverse real directories only. A link may point outside the suite or form a cycle.
fn collect_tests(path: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_tests(&entry.path(), files)?;
        } else if kind.is_file()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.ends_with(".test.ts") || name.ends_with(".test.tsx"))
        {
            files.push(entry.path());
        }
    }
    Ok(())
}

/// File-wide failures have no individual step to locate.
fn file_error(file: &str, message: &str) -> serde_json::Value {
    serde_json::json!({
        "file": file, "line": 1, "column": 1,
        "message": message, "rule": "LIFE-78", "severity": "Error"
    })
}

/// A compile error stops the suite. A failed file lets the remaining files run.
pub fn run(paths: &[PathBuf], seed: u64, json: bool, store_dir: Option<&Path>) -> ExitCode {
    let mut report = Report {
        seed,
        kind: ResultKind::Passed,
        tests: Vec::new(),
        diagnostics: Vec::new(),
    };
    let mut plans = Vec::new();
    let mut files = Vec::new();
    for path in paths {
        match test_files(path) {
            Ok(found) => files.extend(found),
            Err(error) => {
                report.kind = ResultKind::CompileFailed;
                report
                    .diagnostics
                    .push(file_error(&path.to_string_lossy(), &error.to_string()));
            }
        }
    }
    for path in &files {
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
            if plan.tests.iter().all(|test| test.steps.is_empty()) {
                report.kind = ResultKind::TestFailed;
                report
                    .diagnostics
                    .push(file_error(&plan.file, "ran no steps"));
                continue;
            }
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
