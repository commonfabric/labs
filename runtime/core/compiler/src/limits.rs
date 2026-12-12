//! Checks all paths and source sizes and screens recursive syntax before oxc.

use serde::{Deserialize, Serialize};

use crate::{CompileRequest, Diagnostic};

pub(crate) const STACK_BYTES: usize = 64 * 1024 * 1024;

/// Maximum UTF-8 length of one source module.
pub const MAX_MODULE_BYTES: usize = 64 * 1024;

const MAX_DEPTH: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Source bytes across the bundle, capped at 4 MiB and 64 KiB per module.
    pub max_total_bytes: usize,
    /// At most 4096 modules per request.
    pub max_modules: usize,
    /// Lexical nesting, capped at 128 even for trusted callers.
    pub max_nesting_depth: usize,
    /// Charges source bytes, syntax nodes and link work, including the
    /// size of copied names. Hard ceiling of 8 Mi units.
    pub work_budget: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_total_bytes: 1024 * 1024,
            max_modules: 256,
            max_nesting_depth: MAX_DEPTH,
            work_budget: 4 * 1024 * 1024,
        }
    }
}

pub(crate) struct Budget(pub(crate) usize);
impl Budget {
    pub(crate) fn charge(&mut self, file: &str, amount: usize) -> Result<(), Diagnostic> {
        self.0 = self
            .0
            .checked_sub(amount)
            .ok_or_else(|| Diagnostic::error(file, "D16", "work budget exhausted"))?;
        Ok(())
    }
}

pub(crate) fn valid_path(path: &str) -> bool {
    commonfabric_core_ir::bundle::valid_path(path)
        && (path.ends_with(".ts") || path.ends_with(".tsx"))
}

pub(crate) fn validate(request: &CompileRequest) -> Result<Budget, Diagnostic> {
    let limits = request.limits;
    if request.modules.len() > limits.max_modules.min(4096) {
        return Err(Diagnostic::error(&request.entry, "D16", "too many modules"));
    }
    if !valid_path(&request.entry) || !request.modules.contains_key(&request.entry) {
        return Err(Diagnostic::error(
            &request.entry,
            "PLAN-3",
            "invalid or missing entry",
        ));
    }
    let mut remaining = limits.max_total_bytes.min(4 * 1024 * 1024);
    let mut budget = Budget(limits.work_budget.min(8 * 1024 * 1024));
    for (file, text) in &request.modules {
        validate_module(file, text, limits, &mut remaining)?;
        budget.charge(file, text.len())?;
    }
    Ok(budget)
}

/// Charges one source before parsing it, including during import discovery.
pub(crate) fn validate_module(
    file: &str,
    text: &str,
    limits: Limits,
    remaining: &mut usize,
) -> Result<(), Diagnostic> {
    if !valid_path(file) {
        return Err(Diagnostic::error(file, "PLAN-3", "invalid module path"));
    }
    if text.len() > *remaining || text.len() > MAX_MODULE_BYTES {
        return Err(Diagnostic::error(file, "D16", "source byte limit exceeded"));
    }
    *remaining -= text.len();
    if let Some(offset) = too_deep(
        text.as_bytes(),
        limits.max_nesting_depth.min(MAX_DEPTH),
        file.ends_with(".tsx"),
    ) {
        return Err(Diagnostic::at(
            file,
            text,
            offset,
            "D16",
            "nesting limit exceeded",
        ));
    }
    Ok(())
}

/// Tracks delimiters and template substitutions iteratively. A separate
/// ceiling catches long operator and prefix chains with no open delimiters.
fn too_deep(bytes: &[u8], max: usize, tsx: bool) -> Option<usize> {
    // Lexing slash, quotes and angle brackets depends on parser context.
    // Bound recursion candidates even in regions the scanner treats as opaque.
    let mut markers = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b"([{<!~+-*/%&|^?.=:`".contains(&b) {
            markers += 1;
            if markers > 2048 {
                return Some(i);
            }
        }
    }
    let mut jsx = 0usize;
    let mut prefix = 0;
    let mut last = None;

    let mut stack = Vec::new();
    let mut quoted = None;
    let mut chain = 0;
    let mut angles = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if let Some(q) = quoted {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quoted = None;
            } else if q == b'`' && b == b'$' && next == Some(b'{') {
                quoted = None;
                stack.push(b'$');
                if stack.len() > max {
                    return Some(i);
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while bytes
                .get(i)
                .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
            {
                i += 1;
            }
            let word = &bytes[start..i];
            if matches!(
                word,
                b"new"
                    | b"void"
                    | b"typeof"
                    | b"delete"
                    | b"await"
                    | b"yield"
                    | b"keyof"
                    | b"readonly"
            ) {
                prefix += 1;
                if prefix > max {
                    return Some(start);
                }
            } else {
                prefix = 0;
            }
            last = Some(if word == b"return" { b'=' } else { b'a' });
            continue;
        }
        match b {
            b'/' if next == Some(b'/') => {
                i += 2;
                while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
                    i += 1;
                }
                continue;
            }
            b'/' if next == Some(b'*') => {
                i += 2;
                while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" {
                    i += 1;
                }
                i += 2;
                continue;
            }
            b'\'' | b'"' | b'`' => quoted = Some(b),
            b'(' | b'[' | b'{' => stack.push(b),
            b')' | b']' | b'}' => {
                if stack.pop() == Some(b'$') {
                    quoted = Some(b'`');
                }
            }
            b'<' if tsx && next == Some(b'/') => jsx = jsx.saturating_sub(1),
            b'<' if tsx
                && (next == Some(b'>') || next.is_some_and(|b| b.is_ascii_alphabetic()))
                && (last.is_none()
                    || matches!(
                        last,
                        Some(b'=' | b'(' | b'{' | b'>' | b':' | b'?' | b'[' | b',' | b'&' | b'|')
                    )
                    || jsx > 0 && stack.is_empty()) =>
            {
                jsx += 1;
            }
            b'<' => angles += 1,
            b'>' if tsx && last == Some(b'/') => jsx = jsx.saturating_sub(1),
            b'>' => angles = angles.saturating_sub(1),
            b';' | b',' => chain = 0,
            b'!' | b'~' | b'+' | b'-' | b'.' | b'?' | b'=' | b'*' | b'&' | b'|' => chain += 1,
            _ => {}
        }
        if matches!(b, b'!' | b'~') {
            prefix += 1;
        } else {
            prefix = 0;
        }
        last = Some(b);
        if stack.len() + jsx > max || angles > max || prefix > max || chain > MAX_DEPTH * 2 {
            return Some(i);
        }
        i += 1;
    }
    None
}
