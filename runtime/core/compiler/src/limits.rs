//! Checks all paths and source sizes and screens recursive syntax before oxc.

use serde::{Deserialize, Serialize};

use crate::{CompileRequest, Diagnostic};

pub(crate) const STACK_BYTES: usize = 64 * 1024 * 1024;

/// Maximum UTF-8 length of one source module.
pub const MAX_MODULE_BYTES: usize = 64 * 1024;

const MAX_DEPTH: usize = 128;

/// The default work budget and the most that a request can ask for.
pub(crate) const MAX_WORK: usize = 8 * 1024 * 1024;

const MAX_MODULE_MARKERS: usize = 2048;
const MAX_CHAIN: usize = MAX_DEPTH * 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Source bytes across the bundle, capped at 4 MiB and 64 KiB per module.
    pub max_total_bytes: usize,
    /// At most 4096 modules per request.
    pub max_modules: usize,
    /// Lexical nesting, capped at 128 even for trusted callers.
    pub max_nesting_depth: usize,
    /// Charges source bytes, syntax nodes and link work, including the
    /// size of copied names, capped at the default of 8 Mi units.
    pub work_budget: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_total_bytes: 1024 * 1024,
            max_modules: 256,
            max_nesting_depth: MAX_DEPTH,
            work_budget: MAX_WORK,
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
    let mut budget = Budget(limits.work_budget.min(MAX_WORK));
    let has_guest = request
        .modules
        .iter()
        .any(|(file, text)| valid_path(file) && text.contains("guest"));
    for (file, text) in &request.modules {
        if has_guest && !valid_path(file) && commonfabric_core_ir::bundle::valid_path(file) {
            if text.len() > 8 << 20 {
                return Err(Diagnostic::error(file, "D16", "guest file limit exceeded"));
            }
            let size = commonfabric_core_ir::bundle::source_bytes(file, text)
                .map_err(|_| Diagnostic::error(file, "PLAN-104", "invalid guest file"))?
                .len();
            remaining = remaining
                .checked_sub(size)
                .ok_or_else(|| Diagnostic::error(file, "D16", "bundle byte limit exceeded"))?;
            continue;
        }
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
    check_syntax(file, text, limits, false)
}

/// Rejects deeply nested classic JavaScript before passing a guest script to oxc.
/// Bundled guest scripts can be hundreds of kilobytes of minified JS, so this
/// enforces delimiter, prefix, and operator-chain depth without the syntax marker
/// per-module cap or TypeScript generic angle tracking.
pub(crate) fn check_guest_nesting(
    file: &str,
    text: &str,
    limits: Limits,
) -> Result<(), Diagnostic> {
    check_syntax(file, text, limits, true)
}

/// Tracks delimiters and template substitutions iteratively. A separate
/// ceiling catches long operator and prefix chains with no open delimiters.
fn check_syntax(file: &str, text: &str, limits: Limits, guest: bool) -> Result<(), Diagnostic> {
    let bytes = text.as_bytes();
    let max = limits.max_nesting_depth.min(MAX_DEPTH);
    let tsx = !guest && file.ends_with(".tsx");
    let depth_error = |offset| Diagnostic::at(file, text, offset, "D16", "nesting limit exceeded");
    let chain_error = |offset| {
        Diagnostic::at(
            file,
            text,
            offset,
            "D16",
            format!(
                "operator chain exceeds {MAX_CHAIN} operator markers. Split the expression into smaller parts"
            ),
        )
    };
    let mut markers = 0;
    // Each element records the delimiter depth of its opening tag.
    // At that depth its children are JSX text until a tag or expression.
    let mut closing = false;
    let mut jsx = Vec::<(usize, bool)>::new();
    let mut prefix = 0;
    let mut last = None;

    let mut stack = Vec::new();
    let mut guest_chains = Vec::<(usize, bool)>::new();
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
                if guest {
                    guest_chains.push((chain, false));
                    chain = 0;
                }
                last = Some(b'{');
                if stack.len() + jsx.len() > max {
                    return Err(depth_error(i));
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        let child_text = jsx.last() == Some(&(stack.len(), false));
        if child_text && !matches!(b, b'<' | b'{') {
            i += 1;
            continue;
        }
        if !guest
            && b"([{<!~+-*/%&|^?.=:`".contains(&b)
            && !(b == b'/' && matches!(next, Some(b'/' | b'*')))
        {
            markers += 1;
            if markers > MAX_MODULE_MARKERS {
                return Err(Diagnostic::at(
                    file,
                    text,
                    i,
                    "D16",
                    format!(
                        "module syntax limit exceeded ({markers} markers, maximum {MAX_MODULE_MARKERS}). Move part of this module into a separate imported file"
                    ),
                ));
            }
        }
        if b.is_ascii_whitespace() {
            if guest
                && matches!(b, b'\n' | b'\r')
                && matches!(stack.last(), None | Some(b'{'))
                && !matches!(
                    last,
                    None | Some(
                        b'+' | b'-'
                            | b'*'
                            | b'/'
                            | b'%'
                            | b'&'
                            | b'|'
                            | b'^'
                            | b'='
                            | b'?'
                            | b':'
                            | b'<'
                            | b'>'
                            | b'.'
                            | b'!'
                            | b'~'
                            | b','
                    )
                )
            {
                let mut look = i + 1;
                while bytes.get(look).is_some_and(u8::is_ascii_whitespace) {
                    look += 1;
                }
                let next_continues = match bytes.get(look).copied() {
                    Some(b'+' | b'-') => bytes.get(look + 1) != bytes.get(look),
                    Some(
                        b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'=' | b'?' | b':' | b'<' | b'>'
                        | b'.' | b'(' | b'[' | b'`',
                    ) => true,
                    _ => false,
                };
                if !next_continues {
                    chain = 0;
                }
                i = look;
                continue;
            }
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
            // A constrained generic arrow can omit the trailing comma.
            if word == b"extends" && jsx.last() == Some(&(stack.len(), true)) {
                jsx.pop();
                angles += 1;
            }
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
                    return Err(depth_error(start));
                }
            } else {
                prefix = 0;
            }
            last = Some(if word == b"return" { b'=' } else { b'a' });
            continue;
        }
        if b == b'/'
            && !matches!(next, Some(b'/' | b'*'))
            && matches!(
                last,
                None | Some(b'=' | b'(' | b'[' | b'{' | b',' | b':' | b'?' | b'|' | b'&' | b'!')
            )
            && let Some(end) = regex_end(bytes, i + 1)
        {
            i = end;
            last = Some(b'a');
            continue;
        }
        match b {
            b'/' if next == Some(b'/') => {
                i += 2;
                while i < bytes.len()
                    && !matches!(bytes[i], b'\n' | b'\r')
                    && !matches!(bytes.get(i..i + 3), Some([0xe2, 0x80, 0xa8 | 0xa9]))
                {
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
            b'(' | b'[' | b'{' => {
                stack.push(b);
                if guest {
                    let is_block = b == b'{'
                        && !matches!(
                            last,
                            Some(
                                b'+' | b'-'
                                    | b'*'
                                    | b'/'
                                    | b'%'
                                    | b'&'
                                    | b'|'
                                    | b'^'
                                    | b'='
                                    | b'?'
                                    | b':'
                                    | b'<'
                                    | b'>'
                                    | b'!'
                                    | b'~'
                                    | b'('
                                    | b'['
                                    | b','
                            )
                        );
                    guest_chains.push((chain, is_block));
                    chain = 0;
                }
            }
            b')' | b']' | b'}' => {
                if stack.pop() == Some(b'$') {
                    quoted = Some(b'`');
                }
                if guest && let Some((outer_chain, is_block)) = guest_chains.pop() {
                    chain = if b == b'}' && is_block {
                        0
                    } else {
                        outer_chain
                    };
                }
            }
            b'<' if tsx && next == Some(b'/') => {
                if let Some((_, tag)) = jsx.last_mut() {
                    *tag = true;
                    closing = true;
                }
            }
            b'<' if tsx
                && (next == Some(b'>') || next.is_some_and(|b| b.is_ascii_alphabetic()))
                && (last.is_none()
                    || matches!(
                        last,
                        Some(b'=' | b'(' | b'{' | b'>' | b':' | b'?' | b'[' | b',' | b'&' | b'|')
                    )
                    || child_text) =>
            {
                jsx.push((stack.len(), true));
            }
            b'<' if guest => chain += 1,
            b'<' => angles += 1,
            b'>' if jsx.last() == Some(&(stack.len(), true)) => {
                if last == Some(b'/') || closing {
                    closing = false;
                    jsx.pop();
                } else if let Some((_, tag)) = jsx.last_mut() {
                    *tag = false;
                }
            }
            // A trailing comma distinguishes a TSX generic arrow parameter.
            b',' if jsx.last() == Some(&(stack.len(), true)) => {
                jsx.pop();
                chain = 0;
            }
            b'>' if guest => chain += 1,
            b'>' => angles = angles.saturating_sub(1),
            b';' | b',' => chain = 0,
            b'+' | b'-' if guest && next == Some(b) => {
                // `++` and `--` cannot continue a binary expression across a newline.
                chain += 1;
                prefix = 0;
                last = Some(b'a');
                if chain > MAX_CHAIN {
                    return Err(chain_error(i));
                }
                i += 2;
                continue;
            }
            b'/' | b'%' | b'^' if guest => chain += 1,
            b'!' | b'~' | b'+' | b'-' | b'.' | b'?' | b'=' | b'*' | b'&' | b'|' => chain += 1,
            _ => {}
        }
        if matches!(b, b'!' | b'~') {
            prefix += 1;
        } else {
            prefix = 0;
        }
        last = Some(b);
        if stack.len() + jsx.len() > max || angles > max || prefix > max {
            return Err(depth_error(i));
        }
        if chain > MAX_CHAIN {
            return Err(chain_error(i));
        }
        i += 1;
    }
    Ok(())
}

// Quotes in a regular expression cannot open a JavaScript string.
fn regex_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut class = false;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'\n' | b'\r' => return None,
            b'\\' => i += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}
