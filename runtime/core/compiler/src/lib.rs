//! Deterministic source analysis for the native compiler. Only the isolated
//! client and its binary own process I/O.

#![cfg(not(target_arch = "wasm32"))]
#![deny(unsafe_code)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod bundle;
pub mod emit;
mod frontend;
pub mod isolated;
mod limits;
pub mod lock;

pub use bundle::{SourceBundle, WireError};
pub use frontend::{Analysis, AuthoringReference, ModuleAnalysis};
pub use isolated::{SubprocessCompiler, compile_isolated};
pub use limits::Limits;
pub use lock::{LockMode, PlanLock};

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
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub enum Severity {
    Error,
}

/// Lines and UTF-16 columns are one-based.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub rule: String,
    pub severity: Severity,
    pub message: String,
}

impl Diagnostic {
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

/// Analysis is the last available source stage. It carries no executable or
/// claim of type correctness.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub enum CompileResponse {
    Analyzed {
        lineage: String,
        bundle_hash: [u8; 32],
        analysis: Analysis,
    },
    Rejected(Vec<Diagnostic>),
}

/// Stage 1b receives source and resolved binding locations. Lowering supplies
/// the complete declaration set to `LockMode::reconcile` after typing.
pub trait TypeChecker {
    type Typed;
    fn check(
        &self,
        request: &CompileRequest,
        analysis: &Analysis,
    ) -> Result<Self::Typed, Vec<Diagnostic>>;
}

/// Validates the entire bundle before parsing any module.
pub fn compile_in_process(request: &CompileRequest) -> CompileResponse {
    match analyze(request) {
        Ok((bundle_hash, analysis)) => CompileResponse::Analyzed {
            lineage: request
                .lock
                .as_ref()
                .map(|lock| lock.lineage.clone())
                .unwrap_or_else(|| lock::default_lineage(&analysis, &request.entry)),
            bundle_hash,
            analysis,
        },
        Err(error) => CompileResponse::Rejected(vec![error]),
    }
}

fn analyze(request: &CompileRequest) -> Result<([u8; 32], Analysis), Diagnostic> {
    let mut budget = limits::validate(request)?;
    request
        .lock_mode
        .validate(request.lock.as_ref())
        .map_err(|e| Diagnostic::error(&request.entry, "PLAN-11", format!("{e:?}")))?;
    let hash = request
        .bundle_hash()
        .map_err(|_| Diagnostic::error(&request.entry, "D16", "bundle encoding failed"))?;
    // The server's caller may run on a small executor stack. Keep the parser
    // stack independent of that caller, even for flat, left-associative syntax.
    let fault = || Diagnostic::error(&request.entry, "SERVER-36", "analysis failed");
    let analysis = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(limits::STACK_BYTES)
            .spawn_scoped(scope, || frontend::analyze(request, &mut budget))
            .map_err(|_| fault())?
            .join()
            .map_err(|_| fault())?
    })?;
    Ok((hash, analysis))
}
