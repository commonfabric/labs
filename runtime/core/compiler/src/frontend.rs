//! Links lexical symbols across the closed module graph. Only an import edge
//! to the authoring module can introduce an authoring identity.

use std::collections::{BTreeMap, BTreeSet};

#[cfg(not(feature = "oxc-0-158"))]
use {
    compat_oxc_allocator as oxc_allocator, compat_oxc_ast as oxc_ast,
    compat_oxc_parser as oxc_parser, compat_oxc_semantic as oxc_semantic,
    compat_oxc_span as oxc_span, compat_oxc_syntax as oxc_syntax,
};

use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{BindingPattern, Expression, PropertyKey, StringLiteral},
};
use oxc_parser::Parser;
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::{
    module_record::{ExportExportName, ExportImportName, ImportImportName},
    symbol::SymbolId,
};
use serde::{Deserialize, Serialize};

use crate::{AUTHORING_MODULE, CompileRequest, Diagnostic, limits::Budget};

pub type Analysis = BTreeMap<String, ModuleAnalysis>;

/// References use byte offsets into the original module, including aliases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthoringReference {
    pub start: u32,
    pub end: u32,
    pub export: String,
    pub called: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleAnalysis {
    /// Bindings of calls resolved to the authoring module's pattern export.
    pub pattern_names: Vec<String>,
    pub symbols: usize,
    /// LANG-100 type shapes by declaration or type argument byte offset.
    pub types: BTreeMap<u32, String>,
    pub imports: Vec<String>,
    pub references: Vec<AuthoringReference>,
}

#[derive(Debug, Clone)]
struct Access {
    symbol: SymbolId,
    properties: Vec<String>,
}

fn access(mut expr: &Expression<'_>, scopes: &Scoping) -> Option<Access> {
    let mut properties = vec![];
    loop {
        expr = expr.get_inner_expression();
        if let Expression::Identifier(id) = expr {
            let symbol = scopes.get_reference(id.reference_id.get()?).symbol_id()?;
            properties.reverse();
            return Some(Access { symbol, properties });
        }
        let member = expr.as_member_expression()?;
        let name = member.static_property_name()?;
        #[cfg(feature = "oxc-0-158")]
        let name = name.as_str()?;
        properties.push(name.to_string());
        expr = member.object();
    }
}

struct Import {
    source: String,
    name: Option<String>,
    start: u32,
}

enum Binding {
    Local(Access),
    Import(Import),
    Other,
}

#[derive(Default)]
struct Module {
    bindings: BTreeMap<u32, String>,
    symbols: usize,
    requests: BTreeMap<String, u32>,
    imports: Vec<(SymbolId, Import)>,
    aliases: BTreeMap<SymbolId, Access>,
    exports: BTreeMap<String, Binding>,
    stars: Vec<String>,
    uses: Vec<(u32, u32, Access, bool)>,
}

// The two oxc versions expose different label containers and offset widths.
macro_rules! diagnostic_offset {
    ($error:expr) => {{
        #[cfg(feature = "oxc-0-158")]
        let label = $error.labels.first();
        #[cfg(not(feature = "oxc-0-158"))]
        let label = $error.labels.as_ref().and_then(|labels| labels.first());
        #[cfg(feature = "oxc-0-158")]
        let offset = label.map_or(0, |l| l.offset() as usize);
        #[cfg(not(feature = "oxc-0-158"))]
        let offset = label.map_or(0, |l| l.offset());
        offset
    }};
}

pub(crate) fn literal(s: &StringLiteral<'_>) -> String {
    #[cfg(feature = "oxc-0-158")]
    let text = s.value.as_str().unwrap_or_default();
    #[cfg(not(feature = "oxc-0-158"))]
    let text = s.value.as_str();
    text.to_string()
}

fn parse<'a>(
    file: &str,
    text: &'a str,
    budget: &mut Budget,
    arena: &'a Allocator,
) -> Result<(Module, crate::types::Source<'a>), Diagnostic> {
    let ty = if file.ends_with(".tsx") {
        SourceType::tsx()
    } else {
        SourceType::ts()
    };
    let parsed = Parser::new(arena, text, ty).parse();
    #[cfg(feature = "oxc-0-158")]
    let (errors, builder) = (
        parsed.diagnostics,
        SemanticBuilder::new_compiler().with_build_nodes(true),
    );
    #[cfg(not(feature = "oxc-0-158"))]
    let (errors, builder) = (
        parsed.errors,
        SemanticBuilder::new().with_check_syntax_error(true),
    );

    if let Some(error) = errors.first() {
        return Err(Diagnostic::at(
            file,
            text,
            diagnostic_offset!(error),
            "parse",
            error.to_string(),
        ));
    }
    let program = &*arena.alloc(parsed.program);
    let result = builder.build(program);
    #[cfg(feature = "oxc-0-158")]
    let errors = result.diagnostics;
    #[cfg(not(feature = "oxc-0-158"))]
    let errors = result.errors;
    if let Some(error) = errors.first() {
        return Err(Diagnostic::at(
            file,
            text,
            diagnostic_offset!(error),
            "scope",
            error.to_string(),
        ));
    }
    let scopes = result.semantic.scoping();
    let nodes = result.semantic.nodes();
    budget.charge(file, nodes.len())?;
    let record = parsed.module_record;
    let mut module = Module {
        symbols: scopes.symbols_len(),
        ..Default::default()
    };
    for (specifier, requests) in &record.requested_modules {
        module
            .requests
            .insert(specifier.to_string(), requests[0].span.start);
    }
    let mut source = crate::types::Source::new(program);
    for entry in &record.import_entries {
        let name = match &entry.import_name {
            ImportImportName::Name(n) => Some(n.name.to_string()),
            ImportImportName::Default(_) => Some("default".into()),
            ImportImportName::NamespaceObject => None,
        };
        if let Some(id) = scopes.get_root_binding(entry.local_name.name.into()) {
            if entry.is_type {
                source.type_only.insert(id);
            }
            module.imports.push((
                id,
                Import {
                    source: entry.module_request.name.to_string(),
                    name,
                    start: entry.local_name.span.start,
                },
            ));
        }
    }
    for entry in record
        .local_export_entries
        .iter()
        .chain(&record.indirect_export_entries)
    {
        let name = match &entry.export_name {
            ExportExportName::Name(n) => n.name.to_string(),
            ExportExportName::Default(_) => "default".into(),
            ExportExportName::Null => continue,
        };
        let binding = if let Some(source) = &entry.module_request {
            let imported = match &entry.import_name {
                ExportImportName::Name(n) => Some(n.name.to_string()),
                ExportImportName::All => None,
                _ => continue,
            };
            Binding::Import(Import {
                source: source.name.to_string(),
                name: imported,
                start: entry.span.start,
            })
        } else if let Some(symbol) = entry
            .local_name
            .name()
            .and_then(|n| scopes.get_root_binding(n.into()))
        {
            Binding::Local(Access {
                symbol,
                properties: vec![],
            })
        } else {
            Binding::Other
        };
        module.exports.insert(name, binding);
    }
    for entry in &record.star_export_entries {
        if let Some(source) = &entry.module_request {
            module.stars.push(source.name.to_string());
        }
    }
    for node in nodes.iter() {
        match node.kind() {
            #[cfg(not(feature = "oxc-0-158"))]
            AstKind::StringLiteral(l) if l.lone_surrogates => {
                return Err(Diagnostic::at(
                    file,
                    text,
                    l.span.start as usize,
                    "PLAN-55",
                    "use a well-formed Unicode string",
                ));
            }
            AstKind::VariableDeclarator(var) => {
                if let Some(binding) = var.id.get_binding_identifier()
                    && let Some(Expression::CallExpression(call)) =
                        var.init.as_ref().map(Expression::get_inner_expression)
                {
                    module
                        .bindings
                        .insert(call.callee.span().start, binding.name.to_string());
                }
                let Some(target) = var.init.as_ref().and_then(|init| access(init, scopes)) else {
                    continue;
                };
                let mut bindings = vec![(&var.id, target)];
                while let Some((binding, target)) = bindings.pop() {
                    match binding {
                        BindingPattern::BindingIdentifier(b) => {
                            if let Some(id) = b.symbol_id.get()
                                && scopes.symbol_flags(id).is_const_variable()
                            {
                                module.aliases.insert(id, target);
                            }
                        }
                        BindingPattern::ObjectPattern(object) => {
                            for field in &object.properties {
                                let name = match &field.key {
                                    PropertyKey::StaticIdentifier(n) => n.name.to_string(),
                                    PropertyKey::StringLiteral(s) => literal(s),
                                    _ => continue,
                                };
                                budget.charge(
                                    file,
                                    target.properties.iter().map(|s| s.len() + 1).sum(),
                                )?;
                                let mut member = target.clone();
                                member.properties.push(name);
                                bindings.push((&field.value, member));
                            }
                        }
                        _ => {}
                    }
                }
            }
            AstKind::ExportDefaultDeclaration(export) => {
                if let Some(target) = export
                    .declaration
                    .as_expression()
                    .and_then(|e| access(e, scopes))
                {
                    module
                        .exports
                        .insert("default".into(), Binding::Local(target));
                }
            }
            AstKind::IdentifierReference(id) => {
                if let Some(symbol) = id
                    .reference_id
                    .get()
                    .and_then(|r| scopes.get_reference(r).symbol_id())
                {
                    module.uses.push((
                        id.span.start,
                        id.span.end,
                        Access {
                            symbol,
                            properties: vec![],
                        },
                        false,
                    ));
                }
            }
            AstKind::CallExpression(call) => {
                if let Some(target) = access(&call.callee, scopes) {
                    let span = call.callee.span();
                    module.uses.push((span.start, span.end, target, true));
                }
            }
            AstKind::ImportExpression(import) => {
                let Expression::StringLiteral(s) = &import.source else {
                    return Err(Diagnostic::at(
                        file,
                        text,
                        import.span.start as usize,
                        "PLAN-3",
                        "nonliteral module request",
                    ));
                };
                module.requests.insert(literal(s), s.span.start);
            }
            AstKind::TSImportType(import) => {
                module
                    .requests
                    .insert(literal(&import.source), import.source.span.start);
            }
            AstKind::TSExternalModuleReference(import) => {
                module
                    .requests
                    .insert(literal(&import.expression), import.expression.span.start);
            }
            _ => {}
        }
    }
    for node in nodes.iter() {
        source.index(node.kind(), scopes);
    }
    Ok((module, source))
}

/// Collects the reachable sources with the compiler's default limits and
/// resolution order. The reader returns `None` for absent candidates.
pub fn collect_modules(
    entry: &str,
    mut read: impl FnMut(&str) -> std::io::Result<Option<String>> + Send,
) -> Result<BTreeMap<String, String>, Diagnostic> {
    use crate::limits::{self, Limits};
    crate::parser_stack(entry, || {
        let limits = Limits::default();
        let mut remaining = limits.max_total_bytes;
        let mut budget = Budget(limits.work_budget);
        let mut modules = BTreeMap::new();
        let mut pending = Vec::new();
        let mut seen = BTreeSet::new();
        let mut load = |name: &str, pending: &mut Vec<(String, String)>| {
            if seen.contains(name) {
                return Ok(true);
            }
            let Some(source) =
                read(name).map_err(|e| Diagnostic::error(name, "PLAN-3", e.to_string()))?
            else {
                return Ok(false);
            };
            if seen.len() >= limits.max_modules {
                return Err(Diagnostic::error(name, "D16", "too many modules"));
            }
            limits::validate_module(name, &source, limits, &mut remaining)?;
            seen.insert(name.to_owned());
            pending.push((name.to_owned(), source));
            Ok(true)
        };
        if !limits::valid_path(entry) || !load(entry, &mut pending)? {
            return Err(Diagnostic::error(
                entry,
                "PLAN-3",
                "invalid or missing entry",
            ));
        }
        while let Some((file, text)) = pending.pop() {
            budget.charge(&file, text.len())?;
            let arena = Allocator::default();
            let (module, _) = parse(&file, &text, &mut budget, &arena)?;
            for (spec, start) in module.requests {
                let path = resolve(&file, &text, &spec, start, |name| load(name, &mut pending))?;
                budget.charge(&file, path.len())?;
            }
            modules.insert(file, text);
        }
        Ok(modules)
    })?
}

fn resolve(
    file: &str,
    text: &str,
    spec: &str,
    start: u32,
    mut exists: impl FnMut(&str) -> Result<bool, Diagnostic>,
) -> Result<String, Diagnostic> {
    let error = |message| {
        Diagnostic::at(
            file,
            text,
            start as usize,
            "PLAN-3",
            format!("{message} `{spec}`"),
        )
    };
    if spec == AUTHORING_MODULE {
        return Ok(spec.into());
    }
    if !spec.starts_with("./") && !spec.starts_with("../") {
        return Err(error("external module"));
    }
    let mut parts: Vec<_> = file.split('/').collect();
    parts.pop();
    for part in spec.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop().ok_or_else(|| error("outside bundle"))?;
            }
            "" => return Err(error("invalid module")),
            name => parts.push(name),
        }
    }
    let base = parts.join("/");
    for suffix in ["", ".ts", ".tsx", "/index.ts", "/index.tsx"] {
        let candidate = format!("{base}{suffix}");
        if crate::limits::valid_path(&candidate) && exists(&candidate)? {
            return Ok(candidate);
        }
    }
    Err(error("missing module"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    Author(String),
    Namespace(String),
    Local(String, SymbolId),
    Other,
    Ambiguous,
}

impl Origin {
    fn cost(&self) -> usize {
        1 + match self {
            Self::Author(name) | Self::Namespace(name) | Self::Local(name, _) => name.len(),
            _ => 0,
        }
    }
}

#[derive(Default)]
pub(crate) struct Exports {
    pub(crate) names: BTreeMap<String, Origin>,
    pub(crate) author_star: bool,
}

struct Linker<'a> {
    file: &'a str,
    text: &'a str,
    paths: BTreeMap<String, String>,
    linked: &'a BTreeMap<String, Exports>,
    locals: BTreeMap<SymbolId, Origin>,
}

impl Linker<'_> {
    fn lookup(&self, path: &str, name: &str) -> Option<Origin> {
        if path == AUTHORING_MODULE {
            return Some(Origin::Author(name.into()));
        }
        let exports = self.linked.get(path)?;
        exports.names.get(name).cloned().or_else(|| {
            (exports.author_star && name != "default").then(|| Origin::Author(name.into()))
        })
    }

    fn import(&self, import: &Import) -> Result<Origin, Diagnostic> {
        let path = &self.paths[&import.source];
        let Some(name) = &import.name else {
            return Ok(Origin::Namespace(path.clone()));
        };
        self.lookup(path, name)
            .filter(|o| *o != Origin::Ambiguous)
            .ok_or_else(|| {
                Diagnostic::at(
                    self.file,
                    self.text,
                    import.start as usize,
                    "PLAN-4",
                    format!("missing or ambiguous export `{name}`"),
                )
            })
    }

    fn follow(&self, access: &Access) -> Origin {
        let mut origin = self
            .locals
            .get(&access.symbol)
            .cloned()
            .unwrap_or_else(|| Origin::Local(self.file.into(), access.symbol));
        for property in &access.properties {
            let Origin::Namespace(path) = origin else {
                return Origin::Other;
            };
            origin = self.lookup(&path, property).unwrap_or(Origin::Other);
        }
        origin
    }

    /// Resolves const chains in dependency order, independent of source order.
    fn link(
        &mut self,
        module: Module,
        budget: &mut Budget,
    ) -> Result<(Exports, ModuleAnalysis), Diagnostic> {
        for (id, import) in module.imports {
            self.locals.insert(id, self.import(&import)?);
        }
        let mut pending = module.aliases;
        while let Some((&id, _)) = pending.first_key_value() {
            let mut chain = vec![];
            let mut current = id;
            while let Some(target) = pending.remove(&current) {
                budget.charge(self.file, 1)?;
                let next = target.symbol;
                chain.push((current, target));
                current = next;
            }
            for (id, target) in chain.into_iter().rev() {
                let origin = self.follow(&target);
                budget.charge(self.file, origin.cost())?;
                self.locals.insert(id, origin);
            }
        }
        let mut exports = Exports::default();
        for star in module.stars {
            let from = &self.paths[&star];
            if from == AUTHORING_MODULE {
                exports.author_star = true;
                continue;
            }
            let inherited = &self.linked[from];
            exports.author_star |= inherited.author_star;
            for (name, value) in &inherited.names {
                if name == "default" {
                    continue;
                }
                budget.charge(self.file, name.len() + value.cost())?;
                let prior = exports
                    .names
                    .entry(name.clone())
                    .or_insert_with(|| value.clone());
                if prior != value {
                    *prior = Origin::Ambiguous;
                }
            }
        }
        for (name, binding) in module.exports {
            let value = match binding {
                Binding::Local(target) => self.follow(&target),
                Binding::Import(import) => self.import(&import)?,
                Binding::Other => Origin::Other,
            };
            budget.charge(self.file, value.cost())?;
            exports.names.insert(name, value);
        }
        let mut references = BTreeMap::new();
        for (start, end, target, called) in module.uses {
            if let Origin::Author(export) = self.follow(&target) {
                budget.charge(self.file, export.len() + 32)?;
                let entry = references
                    .entry((start, end))
                    .or_insert(AuthoringReference {
                        start,
                        end,
                        export,
                        called,
                    });
                entry.called |= called;
            }
        }
        let pattern_names = references
            .values()
            .filter(|r| r.called && r.export == "pattern")
            .map(|r| {
                module
                    .bindings
                    .get(&r.start)
                    .cloned()
                    .unwrap_or_else(|| "default".into())
            })
            .collect();
        Ok((
            exports,
            ModuleAnalysis {
                pattern_names,
                symbols: module.symbols,
                types: Default::default(),
                imports: self.paths.values().cloned().collect(),
                references: references.into_values().collect(),
            },
        ))
    }
}

/// Uses an explicit traversal stack so module chains never recurse on the host.
pub(crate) fn analyze(
    request: &CompileRequest,
    budget: &mut Budget,
    stage: crate::Stage,
) -> Result<crate::Output, Vec<Diagnostic>> {
    let arena = Allocator::default();
    let mut sources = BTreeMap::new();
    let mut modules = BTreeMap::new();
    for (file, text) in &request.modules {
        let (module, source) = parse(file, text, budget, &arena)?;
        sources.insert(file.as_str(), source);
        let mut paths = BTreeMap::new();
        for (spec, start) in &module.requests {
            let path = resolve(file, text, spec, *start, |path| {
                Ok(request.modules.contains_key(path))
            })?;
            budget.charge(file, path.len())?;
            paths.insert(spec.clone(), path);
        }
        modules.insert(file.clone(), (module, paths));
    }
    let mut visiting = BTreeSet::new();
    let mut linked = BTreeMap::new();
    let mut analysis = Analysis::new();
    for root in request.modules.keys() {
        let mut stack = vec![(root.clone(), false)];
        while let Some((file, exit)) = stack.pop() {
            if linked.contains_key(&file) {
                continue;
            }
            if exit {
                let (module, paths) = modules.remove(&file).unwrap();
                let mut linker = Linker {
                    file: &file,
                    text: &request.modules[&file],
                    paths,
                    linked: &linked,
                    locals: BTreeMap::new(),
                };
                let (exports, result) = linker.link(module, budget)?;
                sources.get_mut(file.as_str()).unwrap().origins = linker.locals;
                visiting.remove(&file);
                analysis.insert(file.clone(), result);
                linked.insert(file, exports);
            } else {
                visiting.insert(file.clone());
                stack.push((file.clone(), true));
                let (module, paths) = &modules[&file];
                for (spec, path) in paths {
                    if path == AUTHORING_MODULE {
                        continue;
                    }
                    if visiting.contains(path) {
                        return Err(Diagnostic::at(
                            &file,
                            &request.modules[&file],
                            module.requests[spec] as usize,
                            "PLAN-3",
                            "cyclic import",
                        )
                        .into());
                    }
                    stack.push((path.clone(), false));
                }
            }
        }
    }
    let mut executable = None;
    if stage != crate::Stage::Bind {
        let facts = crate::types::check(&sources, &linked, &mut analysis, budget)?;
        if stage == crate::Stage::Emit {
            let graph = crate::resolve::Graph {
                request,
                sources: &sources,
                exports: &linked,
                facts,
                analysis: &analysis,
                budget,
            };
            executable = crate::lower::compile(graph)?.map(Box::new);
        }
    }
    Ok(crate::Output {
        analysis,
        executable,
    })
}
