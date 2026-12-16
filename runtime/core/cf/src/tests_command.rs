//! Compiles the entire invocation before creating any test spaces.

use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::ExitCode,
};

use commonfabric_core_compiler::{
    CompileRequest, Diagnostic, LockMode, MAX_MODULE_BYTES, TestPlan, collect_test_modules,
    compile_test_bundle, compile_test_file,
};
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

/// Resolves imports from the selected root while keeping reports relative to
/// the paths the caller supplied.
fn compile(path: &Path, root: Option<(&Path, &Path)>) -> Result<TestPlan, Vec<serde_json::Value>> {
    let diagnostics = |base: &Path, errors: Vec<Diagnostic>| {
        errors
            .into_iter()
            .map(|mut error| {
                error.file = base.join(error.file).display().to_string();
                serde_json::json!(error)
            })
            .collect()
    };
    let Some((root, base)) = root else {
        return compile_test_file(path)
            .map_err(|errors| diagnostics(path.parent().unwrap_or(Path::new("")), errors));
    };
    let fail = |message: &str| vec![file_error(&path.to_string_lossy(), message)];
    let file = path.canonicalize().map_err(|e| fail(&e.to_string()))?;
    let entry = file
        .strip_prefix(base)
        .ok()
        .and_then(Path::to_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| fail("Test must be inside the bundle root"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    let mut modules = collect_test_modules(&entry, |name| {
        let file = match base.join(name).canonicalize() {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !file.starts_with(base) {
            return Err(io::Error::other("Module outside bundle root"));
        }
        if !file.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        std::fs::File::open(file)?
            .take(MAX_MODULE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_MODULE_BYTES {
            return Err(io::Error::other("source byte limit exceeded"));
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    })
    .map_err(|error| diagnostics(root, vec![error]))?;
    commonfabric_core_compiler::collect_guest_files(base, &entry, &mut modules, |_| true)
        .map_err(|error| diagnostics(root, vec![error]))?;
    compile_test_bundle(&CompileRequest {
        entry,
        modules,
        limits: Default::default(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
    })
    .map_err(|errors| diagnostics(root, errors))
}

/// A compile error stops the suite. A failed file lets the remaining files run.
pub fn run(
    paths: &[PathBuf],
    root: Option<&Path>,
    seed: u64,
    json: bool,
    store_dir: Option<&Path>,
) -> ExitCode {
    let mut report = Report {
        seed,
        kind: ResultKind::Passed,
        tests: Vec::new(),
        diagnostics: Vec::new(),
    };
    let canonical = if let Some(dir) = root {
        match dir.canonicalize() {
            Ok(path) => Some(path),
            Err(error) => {
                report.kind = ResultKind::CompileFailed;
                report
                    .diagnostics
                    .push(file_error(&dir.to_string_lossy(), &error.to_string()));
                return print_report(report, json);
            }
        }
    } else {
        None
    };
    let root = root.zip(canonical.as_deref());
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
        match compile(path, root) {
            Ok(mut plan) => {
                plan.file = path.display().to_string();
                plans.push(plan);
            }
            Err(errors) => {
                report.kind = ResultKind::CompileFailed;
                report.diagnostics.extend(errors);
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
    print_report(report, json)
}

fn print_report(report: Report, json: bool) -> ExitCode {
    if json {
        match report.json() {
            Ok(output) => println!("{output}"),
            Err(error) => {
                eprintln!(
                    "seed {}\nCannot encode the test report: {error}",
                    report.seed
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        print!("{report}");
    }
    report.kind.exit_code().into()
}
