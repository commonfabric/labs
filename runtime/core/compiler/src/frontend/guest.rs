//! Discovers guest files from declarations without evaluating the guest or pattern.

use super::*;
use crate::ast_lib::ast::{ArrayExpressionElement, ObjectPropertyKind};
use commonfabric_core_ir::{
    bundle,
    plan::{GuestFile, GuestFrame, guest_media_type},
};
use std::{io::Read, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Declaration {
    document: String,
    script: String,
    assets: Option<String>,
    grants: Vec<Text>,
}

impl Declaration {
    pub(crate) fn parse(file: &str, e: &Expression) -> Result<Self, Diagnostic> {
        let error = |msg: &str| Diagnostic::error(file, "LANG-133", msg);
        let Expression::ObjectExpression(o) = e.get_inner_expression() else {
            return Err(error("guest requires a literal file declaration"));
        };
        let mut paths = BTreeMap::new();
        let mut grants = None;
        for item in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = item else {
                return Err(error("name each guest file"));
            };
            let key = p
                .key
                .static_name()
                .filter(|_| !p.computed)
                .ok_or_else(|| error("expected a guest property"))?;
            if key == "grants" && grants.is_none() {
                let Expression::ArrayExpression(list) = p.value.get_inner_expression() else {
                    return Err(error("expected a list of guest grants"));
                };
                let mut names = Vec::new();
                for entry in &list.elements {
                    let ArrayExpressionElement::StringLiteral(s) = entry else {
                        return Err(error("expected a guest grant name"));
                    };
                    let grant = literal(s);
                    if !matches!(
                        grant.index_key(),
                        b"autoplay" | b"pointer-lock" | b"gamepad"
                    ) || names.contains(&grant)
                    {
                        return Err(error("unknown or duplicate guest grant"));
                    }
                    names.push(grant);
                }
                grants = Some(names);
                continue;
            }
            if !matches!(key.as_ref(), "document" | "script" | "assets")
                || paths.contains_key(key.as_ref())
            {
                return Err(error("unknown or duplicate guest property"));
            }
            let Expression::StringLiteral(s) = p.value.get_inner_expression() else {
                return Err(error("expected a relative guest file"));
            };
            let raw = String::from_utf16(&literal(s).to_utf16())
                .map_err(|_| error("invalid guest file"))?;
            if !raw.starts_with("./") && !raw.starts_with("../") {
                return Err(error("guest paths must be module relative"));
            }
            let mut parts: Vec<_> = file.split('/').collect();
            parts.pop();
            for part in raw.split('/') {
                match part {
                    "." => {}
                    ".." => {
                        parts
                            .pop()
                            .ok_or_else(|| error("guest path outside bundle"))?;
                    }
                    name => parts.push(name),
                }
            }
            let path = parts.join("/");
            if !bundle::valid_path(&path) || crate::limits::valid_path(&path) {
                return Err(error("invalid guest file path"));
            }
            paths.insert(key.to_string(), path);
        }
        let document = paths
            .remove("document")
            .ok_or_else(|| error("missing guest document"))?;
        let script = paths
            .remove("script")
            .ok_or_else(|| error("missing guest script"))?;
        if document == script {
            return Err(error("duplicate guest file"));
        }
        Ok(Self {
            document,
            script,
            assets: paths.remove("assets"),
            grants: grants.unwrap_or_default(),
        })
    }

    pub(crate) fn includes(&self, path: &str) -> bool {
        path == self.document
            || path == self.script
            || self.assets.as_deref().is_some_and(|dir| {
                path.strip_prefix(dir)
                    .is_some_and(|part| part.starts_with('/'))
            })
    }

    pub(crate) fn frame(
        &self,
        modules: &BTreeMap<String, String>,
    ) -> Result<GuestFrame, Diagnostic> {
        let file = |name: &str, path: &str| {
            let error = |msg: &str| Diagnostic::error(name, "PLAN-104", msg);
            let text = modules
                .get(name)
                .ok_or_else(|| error("missing guest file"))?;
            let bytes =
                bundle::source_bytes(name, text).map_err(|_| error("invalid file bytes"))?;
            if path.is_empty() && str::from_utf8(&bytes).is_err() {
                return Err(error("guest document and script must be UTF-8"));
            }
            Ok::<_, Diagnostic>(GuestFile {
                specifier: name.into(),
                path: path.into(),
                hash: bundle::content_hash(&bytes),
                size: bytes.len() as u32,
                media_type: guest_media_type(name.as_bytes()).into(),
            })
        };
        let mut assets = vec![];
        if let Some(dir) = &self.assets {
            let prefix = format!("{dir}/");
            for name in modules.keys() {
                if let Some(relative) = name.strip_prefix(&prefix) {
                    if name == &self.document
                        || name == &self.script
                        || crate::limits::valid_path(name)
                    {
                        return Err(Diagnostic::error(
                            name,
                            "PLAN-104",
                            "duplicate guest file or module",
                        ));
                    }
                    assets.push(file(name, relative)?);
                }
            }
            if assets.is_empty() {
                return Err(Diagnostic::error(dir, "PLAN-104", "missing guest assets"));
            }
        }
        Ok(GuestFrame {
            version: 1,
            document: file(&self.document, "")?,
            script: file(&self.script, "")?,
            assets,
            grants: self.grants.clone(),
            bindings: vec![],
        })
    }

    /// Verifies that the declared guest script parses as a classic browser
    /// script, matching the inline `<script>` tag hosts build at runtime.
    pub(crate) fn validate_script(
        &self,
        modules: &BTreeMap<String, String>,
        limits: crate::Limits,
        budget: &mut Budget,
    ) -> Result<(), Diagnostic> {
        let error = |msg: &str| Diagnostic::error(&self.script, "PLAN-104", msg);
        let text = modules
            .get(&self.script)
            .ok_or_else(|| error("missing guest file"))?;
        let bytes =
            bundle::source_bytes(&self.script, text).map_err(|_| error("invalid file bytes"))?;
        let source =
            str::from_utf8(&bytes).map_err(|_| error("guest document and script must be UTF-8"))?;
        if let Some(offset) = source.find('\0').or_else(|| source.find("<!--")) {
            return Err(Diagnostic::at(
                &self.script,
                source,
                offset,
                "PLAN-104",
                "guest script cannot contain NUL bytes or HTML comment openers (`<!--`)",
            ));
        }
        crate::limits::check_guest_nesting(&self.script, source, limits)?;

        let options = ParseOptions {
            parse_regular_expression: true,
            ..ParseOptions::default()
        };
        let arena = Allocator::default();
        let parsed = Parser::new(&arena, source, SourceType::script())
            .with_options(options)
            .parse();
        #[cfg(feature = "oxc-0-158")]
        let (parse_errors, builder) = (
            parsed.diagnostics,
            SemanticBuilder::new_compiler().with_build_nodes(true),
        );
        #[cfg(not(feature = "oxc-0-158"))]
        let (parse_errors, builder) = (
            parsed.errors,
            SemanticBuilder::new().with_check_syntax_error(true),
        );
        let module_error = "guest script runs as a classic browser script, not an ES module or TypeScript file; bundle guest.ts into guest.js with `deno bundle --platform browser --minify` (or `--format iife`)";
        let parses_as = |ty, budget: &mut Budget| -> Result<bool, Diagnostic> {
            budget.charge(&self.script, source.len())?;
            let alt_arena = Allocator::default();
            let alt = Parser::new(&alt_arena, source, ty)
                .with_options(options)
                .parse();
            #[cfg(feature = "oxc-0-158")]
            let (alt_parse_ok, alt_builder) = (
                alt.diagnostics.is_empty(),
                SemanticBuilder::new_compiler().with_build_nodes(true),
            );
            #[cfg(not(feature = "oxc-0-158"))]
            let (alt_parse_ok, alt_builder) = (
                alt.errors.is_empty(),
                SemanticBuilder::new().with_check_syntax_error(true),
            );
            if !alt_parse_ok {
                return Ok(false);
            }
            let alt_sem = alt_builder.build(&alt.program);
            budget.charge(&self.script, alt_sem.semantic.nodes().len())?;
            #[cfg(feature = "oxc-0-158")]
            {
                Ok(alt_sem.diagnostics.is_empty())
            }
            #[cfg(not(feature = "oxc-0-158"))]
            {
                Ok(alt_sem.errors.is_empty())
            }
        };
        if let Some(err) = parse_errors.first() {
            let offset = diagnostic_offset!(err);
            let message =
                if parses_as(SourceType::mjs(), budget)? || parses_as(SourceType::ts(), budget)? {
                    module_error.to_string()
                } else {
                    format!("guest script must be valid classic JavaScript: {err}")
                };
            return Err(Diagnostic::at(
                &self.script,
                source,
                offset,
                "PLAN-104",
                message,
            ));
        }
        if let Some(span) = parsed.program.body.iter().find_map(|stmt| match stmt {
            crate::ast_lib::ast::Statement::ImportDeclaration(d) => Some(d.span),
            crate::ast_lib::ast::Statement::ExportAllDeclaration(d) => Some(d.span),
            crate::ast_lib::ast::Statement::ExportDefaultDeclaration(d) => Some(d.span),
            crate::ast_lib::ast::Statement::ExportNamedDeclaration(d) => Some(d.span),
            _ => None,
        }) {
            return Err(Diagnostic::at(
                &self.script,
                source,
                span.start as usize,
                "PLAN-104",
                module_error,
            ));
        }
        let semantic = builder.build(&parsed.program);
        budget.charge(&self.script, semantic.semantic.nodes().len())?;
        #[cfg(feature = "oxc-0-158")]
        let sem_errors = semantic.diagnostics;
        #[cfg(not(feature = "oxc-0-158"))]
        let sem_errors = semantic.errors;
        if let Some(err) = sem_errors.first() {
            let offset = diagnostic_offset!(err);
            let message = if parses_as(SourceType::mjs(), budget)? {
                module_error.to_string()
            } else {
                format!("guest script must be valid classic JavaScript: {err}")
            };
            return Err(Diagnostic::at(
                &self.script,
                source,
                offset,
                "PLAN-104",
                message,
            ));
        }
        Ok(())
    }
}

pub(crate) fn declarations(
    entry: &str,
    modules: &BTreeMap<String, String>,
) -> Result<Vec<Declaration>, Diagnostic> {
    if !modules.values().any(|s| s.contains("guest")) {
        return Ok(vec![]);
    }
    crate::parser_stack(entry, || {
        let arena = Allocator::default();
        let Linked {
            sources, analysis, ..
        } = link_sources(
            entry,
            modules,
            &arena,
            &mut Budget(crate::Limits::default().work_budget),
            crate::pattern_test::is_test(entry),
        )?;
        let mut declarations = vec![];
        for (file, source) in sources {
            if crate::pattern_test::is_test(file) {
                continue;
            }
            let calls: BTreeSet<_> = analysis[file]
                .references
                .iter()
                .filter(|r| r.called && r.export == "guest")
                .map(|r| r.start)
                .collect();
            for node in source.decls.values() {
                if let AstKind::VariableDeclarator(d) = node
                    && let Some(Expression::CallExpression(call)) =
                        d.init.as_ref().map(Expression::get_inner_expression)
                    && calls.contains(&call.callee.span().start)
                    && let [arg] = call.arguments.as_slice()
                    && let Some(e) = arg.as_expression()
                {
                    declarations.push(Declaration::parse(file, e)?);
                }
            }
        }
        Ok(declarations)
    })?
}

/// Adds only files named by a guest declaration. The caller supplies any
/// additional restrictions on which directories a test may read.
pub fn collect_guest_files(
    root: &Path,
    entry: &str,
    modules: &mut BTreeMap<String, String>,
    allowed: impl Fn(&Path) -> bool + Sync,
) -> Result<(), Diagnostic> {
    let declarations = declarations(entry, modules)?;
    let limits = crate::Limits::default();
    let mut left = limits
        .max_total_bytes
        .saturating_sub(modules.values().map(String::len).sum());
    let mut pending = Vec::new();
    for d in declarations {
        pending.push((d.document, false));
        pending.push((d.script, false));
        if let Some(dir) = d.assets {
            pending.push((dir, true));
        }
    }
    let mut seen = BTreeSet::new();
    while let Some((name, directory)) = pending.pop() {
        let error = |msg: &str| Diagnostic::error(&name, "PLAN-104", msg);
        if !seen.insert((name.clone(), directory)) {
            continue;
        }
        if !bundle::valid_path(&name) || crate::limits::valid_path(&name) {
            return Err(error("invalid guest path"));
        }
        let path = root.join(&name);
        let real = path
            .canonicalize()
            .map_err(|_| error("missing guest file"))?;
        if real != path || !allowed(&real) {
            return Err(error(
                "guest files must be inside the bundle without symlinks",
            ));
        }
        if directory {
            for entry in real
                .read_dir()
                .map_err(|_| error("expected an assets directory"))?
            {
                let child = entry.map_err(|_| error("cannot read asset"))?;
                let ty = child
                    .file_type()
                    .map_err(|_| error("cannot read asset type"))?;
                let child = child.file_name();
                let child = child.to_str().ok_or_else(|| error("invalid asset name"))?;
                pending.push((format!("{name}/{child}"), ty.is_dir()));
                if pending.len() + seen.len() > limits.max_modules * 2 {
                    return Err(error("guest file count limit exceeded"));
                }
            }
        } else {
            if !real.is_file() || modules.len() >= limits.max_modules {
                return Err(error("invalid guest file or file count limit exceeded"));
            }
            let mut bytes = Vec::new();
            std::fs::File::open(real)
                .and_then(|f| f.take(left as u64 + 1).read_to_end(&mut bytes))
                .map_err(|_| error("cannot read guest file"))?;
            left = left
                .checked_sub(bytes.len())
                .ok_or_else(|| error("bundle byte limit exceeded"))?;
            let text =
                bundle::source_text(&name, &bytes).map_err(|_| error("invalid guest file"))?;
            modules.insert(name, text);
        }
    }
    Ok(())
}
