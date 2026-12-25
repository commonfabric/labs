//! Deterministic source analysis for the native compiler. Only the isolated
//! client and its binary own process I/O.

#![cfg(not(target_arch = "wasm32"))]
#![deny(unsafe_code)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod bundle;
mod bytes;
mod checked;
pub mod emit;
pub mod explanation;
pub mod flow;
mod frontend;
mod lower;
pub mod observations;
pub mod pattern_test;
mod places;
pub use pattern_test::{TestPlan, compile_test_bundle, compile_test_file};
mod resolve;
#[cfg(not(feature = "oxc-0-158"))]
use {compat_oxc_ast as ast_lib, compat_oxc_span as spans, compat_oxc_syntax as syntax_lib};
#[cfg(feature = "oxc-0-158")]
use {oxc_ast as ast_lib, oxc_span as spans, oxc_syntax as syntax_lib};
pub mod isolated;
mod limits;
pub mod lock;
#[path = "table.rs"]
mod vocabulary;

/// The authoring vocabulary and ephemeral field operations.
pub mod table {
    pub use super::vocabulary::*;

    pub fn language() -> Table {
        let mut table = super::vocabulary::language();
        for (name, kind, arities) in [
            ("TITLE", "const", &[0][..]),
            ("open", "function", &[1][..]),
            ("Opened", "type", &[1][..]),
            ("RowRef", "type", &[0][..]),
            ("guest", "function", &[1][..]),
            ("Presence", "type", &[1][..]),
            ("Profile", "interface", &[0][..]),
            ("present", "function", &[1][..]),
        ] {
            table.exports.insert(
                name,
                Export {
                    kind,
                    type_only: !matches!(kind, "function" | "const"),
                    arities,
                },
            );
        }
        table
    }
}
mod types;
mod version;

pub use bundle::{SourceBundle, WireError};
pub use frontend::{
    Analysis, AuthoringReference, ExchangeAnalysis, ModuleAnalysis, PolicyManifest,
    PolicyReference, collect_guest_files, collect_modules, collect_test_modules,
};
pub use isolated::{SubprocessCompiler, compile_isolated};
pub use limits::{Limits, MAX_MODULE_BYTES};
pub use lock::{LockMode, PlanLock};
pub use version::{VERSION, is_older, recorded_version};

/// Compiler extension for a host-resolved integrity requirement. The text
/// parameter names the policy whose certification the reader requires.
pub use commonfabric_core_ir::plan::atom_kind::POLICY_CERTIFIED;

pub const AUTHORING_MODULE: &str = "@commonfabric/pattern-language";

/// All inputs are explicit. Only the entry, modules and lock participate in
/// source identity.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct CompileRequest {
    pub entry: String,
    pub modules: BTreeMap<String, String>,
    pub lock: Option<PlanLock>,
    pub lock_mode: LockMode,
    pub limits: Limits,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edits: BTreeMap<String, lock::Edits>,
}

#[derive(Debug, Clone, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Notice,
}

/// Lines and UTF-16 columns are one-based. Diagnostics sort by their place in
/// the source.
#[derive(Debug, Clone, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Diagnostic {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub rule: String,
    pub severity: Severity,
    pub message: String,
}

impl Diagnostic {
    const SESSION_REQUEST: &str = "A reactive rule cannot read `PerSession` state. \
        Keep tab-only values out of both the request and the condition that triggers it. \
        Both `PerUser` and `PerSpace` persist. `PerUser` follows a person across tabs. \
        `PerSpace` belongs to the space. Neither scope sets confidentiality.";

    fn at(file: &str, source: &str, start: usize, rule: &str, message: impl Into<String>) -> Self {
        let prefix = &source[..source.floor_char_boundary(start.min(source.len()))];
        let mut line = 1;
        let mut column = 1;
        let mut previous_cr = false;
        for ch in prefix.chars() {
            match ch {
                '\n' if previous_cr => {}
                '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                    line += 1;
                    column = 1;
                }
                _ => column += ch.len_utf16(),
            }
            previous_cr = ch == '\r';
        }
        Self {
            file: file.into(),
            line,
            column,
            rule: rule.into(),
            severity: Severity::Error,
            message: message.into(),
        }
    }
    fn error(file: &str, rule: &str, message: impl Into<String>) -> Self {
        Self::at(file, "", 0, rule, message)
    }
}

// Temporary: another compiler than the one of the base commit.
/// Canonical executable bytes and the accompanying, unhashed compiler report.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct CompiledPlan {
    /// Declaration path of the selected entry in the shared lock.
    pub root: String,

    /// Other bundle declarations in dependency order. Application targets
    /// in the executable select these artifacts by content hash.
    pub links: Vec<LinkedPlan>,

    pub plan_bytes: Vec<u8>,
    pub plan_hash: [u8; 32],
    pub debug_frame: Vec<u8>,
    pub updated_lock: PlanLock,
    pub diagnostics: Vec<Diagnostic>,
    pub flows: Vec<flow::Verdict>,
}

/// A separately verified library executable with its own debug frame and flows.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct LinkedPlan {
    pub root: String,
    pub plan_bytes: Vec<u8>,
    pub plan_hash: [u8; 32],
    pub debug_frame: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
    pub flows: Vec<flow::Verdict>,
}

impl CompiledPlan {
    /// Includes the optional source-level debug section for tooling.
    pub fn with_debug(&self) -> Vec<u8> {
        [self.plan_bytes.as_slice(), self.debug_frame.as_slice()].concat()
    }
}

/// A source-only module or a type-only check has no executable.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub enum CompileResponse {
    Analyzed {
        lineage: String,
        bundle_hash: [u8; 32],
        analysis: Analysis,
        executable: Option<Box<CompiledPlan>>,
        /// Notices for the whole bundle, each once. A type-only check has the
        /// flow notices, and a build adds those about cost, prediction and
        /// lookups that no index serves.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        diagnostics: Vec<Diagnostic>,
    },
    Rejected(Vec<Diagnostic>),
}

/// Validates the entire bundle before parsing any module.
pub fn compile_in_process(request: &CompileRequest) -> CompileResponse {
    compile(request, Stage::Emit)
}

/// Checks types and declared handler flows without lowering.
pub fn check_types(request: &CompileRequest) -> CompileResponse {
    compile(request, Stage::Types)
}

/// Returns the witnesses behind the checker's handler diagnostics.
/// A handler outside the supported subset has a local residual. Type errors
/// and hard limits reject the request. No report authorizes a write.
pub fn explain_flows(
    request: &CompileRequest,
) -> Result<Vec<explanation::Handler>, Vec<Diagnostic>> {
    analyze(request, Stage::Explain).map(|(_, output)| output.handlers)
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Bind,
    Types,
    Explain,
    Emit,
}

struct Output {
    analysis: Analysis,
    executable: Option<Box<CompiledPlan>>,
    handlers: Vec<explanation::Handler>,
    diagnostics: Vec<Diagnostic>,
}

fn compile(request: &CompileRequest, stage: Stage) -> CompileResponse {
    match analyze(request, stage) {
        Ok((_, output))
            if output
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error) =>
        {
            CompileResponse::Rejected(output.diagnostics)
        }
        Ok((
            bundle_hash,
            Output {
                analysis,
                executable,
                diagnostics,
                ..
            },
        )) => CompileResponse::Analyzed {
            lineage: request.lineage(&analysis),
            executable,
            bundle_hash,
            analysis,
            diagnostics,
        },
        Err(errors) => CompileResponse::Rejected(errors),
    }
}

/// Runs only parsing and binding resolution for the source census.
pub fn resolve_bindings(request: &CompileRequest) -> Result<Analysis, Vec<Diagnostic>> {
    analyze(request, Stage::Bind).map(|(_, a)| a.analysis)
}
impl From<Diagnostic> for Vec<Diagnostic> {
    fn from(d: Diagnostic) -> Self {
        vec![d]
    }
}
fn analyze(request: &CompileRequest, stage: Stage) -> Result<([u8; 32], Output), Vec<Diagnostic>> {
    if stage == Stage::Emit
        && let Some(file) = request.modules.keys().find(|p| pattern_test::is_test(p))
    {
        return Err(Diagnostic::error(
            file,
            "LIFE-78",
            "a test module cannot be saved as a pattern",
        )
        .into());
    }
    let mut budget = limits::validate(request)?;
    request
        .lock_mode
        .validate(request.lock.as_ref())
        .map_err(|e| Diagnostic::error(&request.entry, "PLAN-11", format!("{e:?}")))?;
    let hash = request
        .bundle_hash()
        .map_err(|_| Diagnostic::error(&request.entry, "D16", "bundle encoding failed"))?;
    let analysis = parser_stack(&request.entry, || {
        frontend::analyze(request, &mut budget, stage)
    })??;
    Ok((hash, analysis))
}

/// Keeps recursive syntax on a bounded parser stack independent of the caller.
fn parser_stack<T: Send>(entry: &str, work: impl FnOnce() -> T + Send) -> Result<T, Diagnostic> {
    let fault = || Diagnostic::error(entry, "SERVER-36", "analysis failed");
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(limits::STACK_BYTES)
            .spawn_scoped(scope, work)
            .map_err(|_| fault())?
            .join()
            .map_err(|_| fault())
    })
}
