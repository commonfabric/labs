//! Reads a local source graph and publishes verified artifacts in dependency order.

use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Diagnostic, LockMode, MAX_MODULE_BYTES, PlanLock, Severity,
    VERSION, collect_modules, compile_in_process, compile_test_file,
};
use serde_json::{Value, json};

mod compare;

const USAGE: &str = "Usage: commonfabric-compiler --compile ENTRY.ts[x] --out-dir DIR [--root DIR]
    [--lock FILE | --init-lock FILE | --check-lock FILE | --stored-lock FILE]
       commonfabric-compiler --check-tests FILE.test.ts[x] ...
       commonfabric-compiler --compare BEFORE_DIR AFTER_DIR

  --root DIR         Resolve the entry and its imports inside this source root
  --lock FILE        Update an existing lock
  --init-lock FILE   Create a lock without overwriting one
  --check-lock FILE  Require an unchanged lock
  --stored-lock FILE Require an unchanged lock that was made from this source

With no lock flag, initialize root.lock in the output directory.";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn diagnostic(d: &Diagnostic) -> String {
    let prefix = if d.severity == Severity::Notice {
        "notice: "
    } else {
        ""
    };
    format!(
        "{prefix}{}:{}:{} [{}] {}",
        d.file, d.line, d.column, d.rule, d.message
    )
}

/// Limits discovery to regular files inside the selected source directory.
fn source(root: &Path, name: &str) -> io::Result<Option<String>> {
    let path = root.join(name);
    if !path.try_exists()? {
        return Ok(None);
    }
    let path = path.canonicalize()?;
    if !path.starts_with(root) {
        return Err(io::Error::other("outside source directory"));
    }
    if !path.metadata()?.is_file() {
        return Ok(None);
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(MAX_MODULE_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    Ok(Some(text))
}

/// Replaces an artifact only after its complete frame is on disk.
fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(bytes).and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|e| format!("{}: {e}", path.display()).into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes the executable separately from its unhashed debug attachment.
fn artifact(
    out: &Path,
    stem: &str,
    root: &str,
    hash: &[u8; 32],
    plan: &[u8],
    debug: &[u8],
    flows: usize,
) -> Result<Value> {
    let filename = format!("{stem}.plan");
    let attachment = format!("{stem}.debug");
    publish(&out.join(&filename), plan)?;
    publish(&out.join(&attachment), debug)?;
    Ok(json!({
        "root": root,
        "plan": filename,
        "planHash": hex(hash),
        "debug": attachment,
        "flows": flows,
    }))
}

struct Options {
    entry: PathBuf,
    root: Option<PathBuf>,
    out: PathBuf,
    lock: Option<(LockMode, PathBuf)>,
}

fn options(mut args: impl Iterator<Item = OsString>) -> Result<Options> {
    let mut entry = None;
    let mut root = None;
    let mut out = None;
    let mut lock = None;
    while let Some(flag) = args.next() {
        let path = PathBuf::from(
            args.next()
                .filter(|s| !s.is_empty() && !s.to_string_lossy().starts_with("--"))
                .ok_or(USAGE)?,
        );
        match flag.to_str() {
            Some("--compile") if entry.is_none() => entry = Some(path),
            Some("--root") if root.is_none() => root = Some(path),
            Some("--out-dir") if out.is_none() => out = Some(path),
            Some(kind @ ("--lock" | "--check-lock" | "--stored-lock" | "--init-lock"))
                if lock.is_none() =>
            {
                let mode = match kind {
                    "--lock" => LockMode::Update,
                    "--check-lock" => LockMode::Check,
                    "--stored-lock" => LockMode::Stored,
                    _ => LockMode::Init,
                };
                lock = Some((mode, path));
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok(Options {
        entry: entry.ok_or(USAGE)?,
        root,
        out: out.ok_or(USAGE)?,
        lock,
    })
}

/// Compiles a trusted local entry. The worker protocol never reads local modules.
pub fn run(args: impl Iterator<Item = OsString>) -> Result<()> {
    let mut args = args.peekable();
    if args.peek().is_some_and(|s| s == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.peek().is_some_and(|s| s == "--compare") {
        args.next();
        let (Some(before), Some(after), None) = (args.next(), args.next(), args.next()) else {
            return Err(USAGE.into());
        };
        return compare::run(Path::new(&before), Path::new(&after));
    }
    if args.peek().is_some_and(|s| s == "--check-tests") {
        args.next();
        if args.peek().is_none() {
            return Err(USAGE.into());
        }
        let mut count = 0;
        let mut reports = Vec::new();
        for file in args.map(PathBuf::from) {
            match compile_test_file(&file) {
                Ok(plan) => count += plan.tests.len(),
                Err(errors) => {
                    reports.push(file.display().to_string());
                    reports.extend(errors.iter().map(diagnostic));
                }
            }
        }
        if !reports.is_empty() {
            return Err(reports.join("\n").into());
        }
        println!("Compiled {count} pattern tests.");
        return Ok(());
    }
    let Options {
        entry,
        out,
        lock,
        root,
    } = options(args)?;
    let root = root
        .unwrap_or_else(|| entry.parent().unwrap().join("."))
        .canonicalize()?;
    let entry = entry.canonicalize()?;
    let name = entry
        .strip_prefix(&root)
        .map_err(|_| "outside source directory")?
        .to_str()
        .ok_or(USAGE)?;
    let mut modules =
        collect_modules(name, |file| source(&root, file)).map_err(|d| diagnostic(&d))?;
    commonfabric_core_compiler::collect_guest_files(&root, name, &mut modules, |_| true)
        .map_err(|d| diagnostic(&d))?;
    let (lock_mode, previous) = match &lock {
        None => (LockMode::Init, None),
        Some((LockMode::Init, _)) => {
            let mut lineage = [0; 32];
            fs::File::open("/dev/urandom")?.read_exact(&mut lineage)?;
            (LockMode::InitWithLineage(lineage), None)
        }
        Some((mode, path)) => {
            let json = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            (
                *mode,
                Some(PlanLock::parse(&json).map_err(|e| format!("{}: {e:?}", path.display()))?),
            )
        }
    };
    let request = CompileRequest {
        entry: name.into(),
        modules,
        lock: previous,
        edits: Default::default(),
        lock_mode,
        limits: Default::default(),
    };
    let (plan, bundle_hash, lineage, notices) = match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            bundle_hash,
            lineage,
            diagnostics,
            ..
        } => (plan, bundle_hash, lineage, diagnostics),
        CompileResponse::Analyzed { .. } => return Err("entry has no executable pattern".into()),
        CompileResponse::Rejected(errors) => {
            return Err(errors
                .iter()
                .map(diagnostic)
                .collect::<Vec<_>>()
                .join("\n")
                .into());
        }
    };
    let updated = plan.updated_lock.to_json().map_err(|e| format!("{e:?}"))?;
    fs::create_dir_all(&out)?;
    let out = out.canonicalize()?;
    write_lock(
        &out,
        lock,
        &updated,
        request.lock.as_ref() != Some(&plan.updated_lock),
    )?;
    let mut links = Vec::new();
    for (index, link) in plan.links.iter().enumerate() {
        links.push(artifact(
            &out,
            &format!("link-{index}"),
            &link.root,
            &link.plan_hash,
            &link.plan_bytes,
            &link.debug_frame,
            link.flows.len(),
        )?);
    }
    let root = artifact(
        &out,
        "root",
        &plan.root,
        &plan.plan_hash,
        &plan.plan_bytes,
        &plan.debug_frame,
        plan.flows.len(),
    )?;
    let mut manifest = json!({
        "entry": name,
        "compilerVersion": VERSION,
        "lineage": lineage,
        "bundleHash": hex(&bundle_hash),
        "rootViewId": plan.updated_lock.web_view_id(&plan.root),
        "root": root,
        "links": links,
        "lock": "root.lock",
    });
    let flows = notices.iter().filter(|notice| notice.rule == "D18").count();
    if flows > 0 {
        manifest["flowNotices"] = json!(flows);
    }
    for notice in &notices {
        eprintln!("{}", diagnostic(notice));
    }
    publish(
        &out.join("manifest.json"),
        (serde_json::to_string_pretty(&manifest)? + "\n").as_bytes(),
    )?;
    println!("{}", out.join("manifest.json").display());
    Ok(())
}

/// Reserves a new lock exclusively or reconciles an existing one. Check
/// mode leaves the supplied bytes untouched, even for an in-place replay.
fn write_lock(
    out: &Path,
    lock: Option<(LockMode, PathBuf)>,
    updated: &str,
    changed: bool,
) -> Result<()> {
    let lock_output = out.join("root.lock");
    let mut separate = true;
    if let Some((mode, path)) = lock {
        let target = path
            .parent()
            .unwrap_or(Path::new("."))
            .join(".")
            .canonicalize()?
            .join(path.file_name().ok_or(USAGE)?);
        separate = target != lock_output;
        if separate
            && target.parent() == Some(out)
            && (target == out.join("manifest.json")
                || matches!(
                    target.extension().and_then(|s| s.to_str()),
                    Some("debug" | "plan")
                ))
        {
            return Err("lock overlaps an artifact path".into());
        }
        if mode == LockMode::Init {
            fs::File::create_new(&target)
                .and_then(|mut f| f.write_all(updated.as_bytes()))
                .map_err(|e| format!("{}: {e}", target.display()))?;
        } else if mode == LockMode::Update && changed {
            publish(&target, updated.as_bytes())?;
        }
    }
    if separate {
        publish(&lock_output, updated.as_bytes())?;
    }
    Ok(())
}
