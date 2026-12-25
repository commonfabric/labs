//! Links lexical symbols across the closed module graph. Only an import edge
//! to the authoring module can introduce an authoring identity.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::plan::Text;

#[cfg(not(feature = "oxc-0-158"))]
use {
    compat_oxc_allocator as oxc_allocator, compat_oxc_ast as oxc_ast,
    compat_oxc_parser as oxc_parser, compat_oxc_semantic as oxc_semantic,
    compat_oxc_span as oxc_span, compat_oxc_syntax as oxc_syntax,
};

use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{
        Argument, BindingPattern, CallExpression, ChainElement, ComputedMemberExpression,
        Expression, MemberExpression, PropertyKey, StringLiteral, SwitchCase, SwitchStatement,
        TemplateElement,
    },
};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::{
    module_record::{ExportExportName, ExportImportName, ImportImportName},
    symbol::{SymbolFlags, SymbolId},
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
    /// Static declarations and references resolved during type checking.
    #[serde(default, skip_serializing_if = "ExchangeAnalysis::is_empty")]
    pub exchange: ExchangeAnalysis,
}

/// Subject-independent templates and the defining pair selected at each `PolicyOf` byte offset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeAnalysis {
    pub policies: BTreeMap<String, PolicyManifest>,
    pub references: BTreeMap<u32, PolicyReference>,
}

impl ExchangeAnalysis {
    fn is_empty(&self) -> bool {
        self.policies.is_empty() && self.references.is_empty()
    }
}

/// The module and export that own a template, before binding a concrete space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyReference {
    pub module: String,
    pub symbol: String,
    pub policy_digest: [u8; 32],
}

/// Analysis of a static declaration. Installation and evidence belong to the host and kernel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyManifest {
    pub manifest: serde_json::Value,
    pub policy_digest: [u8; 32],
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
pub(crate) struct Module {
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

/// The cases of a `switch` in groups that share statements, which the last case
/// of a group has, and the position of the group with `default`.
pub(crate) fn cases<'a, 's>(
    sw: &'s SwitchStatement<'a>,
) -> (Vec<&'s [SwitchCase<'a>]>, Option<usize>) {
    let groups = sw.cases.split_inclusive(|case| !case.consequent.is_empty());
    let groups = Vec::from_iter(groups);
    let default = groups
        .iter()
        .position(|group| group.iter().any(|case| case.test.is_none()));
    (groups, default)
}

/// Reconstructs JavaScript code units before interning a value or a literal type.
pub(crate) fn literal(s: &StringLiteral<'_>) -> Text {
    #[cfg(feature = "oxc-0-158")]
    return Text::from_utf16(&s.value.encode_utf16().collect::<Vec<_>>());

    #[cfg(not(feature = "oxc-0-158"))]
    decode_units(s.value.as_str(), s.lone_surrogates)
}

pub(crate) fn template(element: &TemplateElement<'_>) -> Option<Text> {
    let value = element.value.cooked.as_ref()?;
    #[cfg(feature = "oxc-0-158")]
    return Some(Text::from_utf16(&value.encode_utf16().collect::<Vec<_>>()));
    #[cfg(not(feature = "oxc-0-158"))]
    Some(decode_units(value.as_str(), element.lone_surrogates))
}

#[cfg(not(feature = "oxc-0-158"))]
fn decode_units(value: &str, lone_surrogates: bool) -> Text {
    if !lone_surrogates {
        return value.into();
    }
    // In flagged strings Oxc escapes every surrogate and U+FFFD as
    // U+FFFD followed by the four hexadecimal digits of the code unit.
    let mut parts = value.split('\u{fffd}');
    let mut units: Vec<_> = parts.next().unwrap().encode_utf16().collect();
    for part in parts {
        units.push(u16::from_str_radix(&part[..4], 16).expect("Oxc surrogate escape"));
        units.extend(part[4..].encode_utf16());
    }
    Text::from_utf16(&units)
}

/// Decodes entity references in JSX syntax. Expression strings stay literal.
pub(crate) fn jsx_text(input: &str) -> String {
    let mut parts = input.split('&');
    let mut output = parts.next().unwrap().to_owned();
    for part in parts {
        let decoded = part.split_once(';').and_then(|(name, tail)| {
            let ch = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let digits = name.strip_prefix('#')?;
                    let (digits, radix) = digits
                        .strip_prefix(['x', 'X'])
                        .map_or((digits, 10), |s| (s, 16));
                    if digits.starts_with('+') {
                        return None;
                    }
                    char::from_u32(u32::from_str_radix(digits, radix).ok()?)?
                }
            };
            Some((ch, tail))
        });
        let (ch, tail) = decoded.unwrap_or(('&', part));
        output.push(ch);
        output.push_str(tail);
    }
    output
}

pub(crate) fn jsx_attribute(s: &StringLiteral<'_>) -> Text {
    // JSX quoted attributes have no JavaScript escape sequences.
    let raw = s.raw.as_ref().expect("parsed JSX attribute").as_str();
    jsx_text(&raw[1..raw.len() - 1]).as_str().into()
}

pub(crate) fn parse<'a>(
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
            if !entry.is_type {
                source
                    .value_exports
                    .entry(symbol)
                    .or_default()
                    .push(name.clone());
            }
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
    let name = |s: &StringLiteral| {
        String::from_utf16(&literal(s).to_utf16()).map_err(|_| {
            Diagnostic::at(
                file,
                text,
                s.span.start as usize,
                "PLAN-3",
                "expected a Unicode name",
            )
        })
    };
    let refused = |start: u32, message: &str| {
        Err(Diagnostic::at(
            file,
            text,
            start as usize,
            "LANG-35",
            message,
        ))
    };
    for node in nodes.iter() {
        match node.kind() {
            AstKind::LabeledStatement(st) => {
                return refused(
                    st.span.start,
                    "a label is not supported, move the inner loop to a function and leave it with `return`",
                );
            }
            AstKind::ForInStatement(st) => {
                return refused(
                    st.span.start,
                    "`for … in` is not supported, write `for (const key of Object.keys(record))`",
                );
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
                                    PropertyKey::StringLiteral(s) => name(s)?,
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
                if let Some(reference) = id.reference_id.get().map(|r| scopes.get_reference(r))
                    && let Some(symbol) = reference.symbol_id()
                {
                    let before_initialization = || {
                        let binding = scopes.symbol_span(symbol);
                        if id.span.start < binding.start {
                            return true;
                        }
                        let AstKind::VariableDeclarator(decl) =
                            nodes.kind(scopes.symbol_declaration(symbol))
                        else {
                            return false;
                        };
                        if id.span.start >= decl.span.end {
                            return false;
                        }
                        // The initializer runs before any binding. Inside a
                        // destructuring default, earlier bindings are ready.
                        if let Some(init) = &decl.init
                            && init.span().contains_inclusive(id.span)
                        {
                            return true;
                        }
                        nodes.ancestor_kinds(node.id()).any(|kind| {
                            matches!(kind, AstKind::AssignmentPattern(p)
                                if p.left.span().contains_inclusive(binding)
                                    && p.right.span().contains_inclusive(id.span))
                        })
                    };
                    // Function bodies and instance initializers can capture
                    // a later binding. Only check immediate lexical reads.
                    if reference.is_value()
                        && scopes
                            .symbol_flags(symbol)
                            .contains(SymbolFlags::BlockScopedVariable)
                        && before_initialization()
                        && !matches!(nodes.parent_kind(node.id()), AstKind::ExportSpecifier(_))
                        && !nodes.ancestor_kinds(node.id()).any(
                            |kind| matches!(kind, AstKind::PropertyDefinition(p) if !p.r#static),
                        )
                    {
                        let owner = scopes.symbol_scope_id(symbol);
                        if scopes.scope_ancestors(node.scope_id()).find(|&scope| {
                            scope == owner || scopes.scope_flags(scope).is_function()
                        }) == Some(owner)
                        {
                            source.early_read.get_or_insert(id);
                        }
                    }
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
                module.requests.insert(name(s)?, s.span.start);
            }
            AstKind::TSImportType(import) => {
                module
                    .requests
                    .insert(name(&import.source)?, import.source.span.start);
            }
            AstKind::TSExternalModuleReference(import) => {
                module
                    .requests
                    .insert(name(&import.expression)?, import.expression.span.start);
            }
            _ => {}
        }
    }
    for node in nodes.iter() {
        if let AstKind::JSXOpeningElement(open) = node.kind()
            && let oxc_ast::ast::JSXElementName::Identifier(id) = &open.name
            && let Some(symbol) = scopes.find_binding(node.scope_id(), id.name.into())
        {
            source.refs.insert(id.span.start, symbol);
        }
        source.index(node.kind(), scopes);
    }
    Ok((module, source))
}

mod guest;
pub use guest::collect_guest_files;
pub(crate) use guest::{Declaration as GuestDeclaration, declarations as guest_declarations};

/// Collects the reachable sources with the compiler's default limits and
/// resolution order. The reader returns `None` for absent candidates.
pub fn collect_modules(
    entry: &str,
    mut read: impl FnMut(&str) -> std::io::Result<Option<String>> + Send,
) -> Result<BTreeMap<String, String>, Diagnostic> {
    collect(entry, &mut read, false)
}

/// Like `collect_modules`, with the test API built in for the entry alone.
/// The reader resolves bundle-relative paths under the caller's source root.
pub fn collect_test_modules(
    entry: &str,
    mut read: impl FnMut(&str) -> std::io::Result<Option<String>> + Send,
) -> Result<BTreeMap<String, String>, Diagnostic> {
    collect(entry, &mut read, true)
}

fn collect(
    entry: &str,
    read: &mut (impl FnMut(&str) -> std::io::Result<Option<String>> + Send),
    test: bool,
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
                if test && file == entry && spec == "@commonfabric/pattern-language/test" {
                    continue;
                }
                let path = resolve(&file, &text, &spec, start, |name| load(name, &mut pending))?;
                budget.charge(&file, path.len())?;
            }
            modules.insert(file, text);
        }
        Ok(modules)
    })?
}

pub(crate) fn resolve(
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
                exchange: ExchangeAnalysis::default(),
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
    analyze_with(request, budget, stage, None)
}

// A colon excludes this compiler module from all source bundle paths.
pub(crate) const DATES: &str = "compiler:dates.ts";

struct Linked<'a> {
    sources: BTreeMap<&'a str, crate::types::Source<'a>>,
    linked: BTreeMap<String, Exports>,
    analysis: Analysis,
}

fn link_sources<'a>(
    entry: &str,
    files: &'a BTreeMap<String, String>,
    arena: &'a Allocator,
    budget: &mut Budget,
    test: bool,
) -> Result<Linked<'a>, Diagnostic> {
    let mut sources = BTreeMap::<&str, crate::types::Source>::new();
    let mut modules = BTreeMap::new();
    let mut visiting = BTreeSet::new();
    let mut linked = BTreeMap::new();
    let mut analysis = Analysis::new();
    let mut stack = vec![(entry.to_owned(), false)];
    while let Some((file, exit)) = stack.pop() {
        if linked.contains_key(&file) {
            continue;
        }
        if exit {
            let (module, paths) = modules.remove(&file).unwrap();
            let mut linker = Linker {
                file: &file,
                text: &files[&file],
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
            let (file, text) = files.get_key_value(&file).unwrap();
            let (module, source) = parse(file, text, budget, arena)?;
            sources.insert(file.as_str(), source);
            let mut paths = BTreeMap::new();
            for (spec, start) in &module.requests {
                if test && file == entry && spec == "@commonfabric/pattern-language/test" {
                    paths.insert(spec.clone(), AUTHORING_MODULE.to_owned());
                    continue;
                }
                let path = resolve(
                    file,
                    text,
                    spec,
                    *start,
                    |path| Ok(files.contains_key(path)),
                )?;
                budget.charge(file, path.len())?;
                paths.insert(spec.clone(), path);
            }
            modules.insert(file.clone(), (module, paths));
            visiting.insert(file.clone());
            stack.push((file.clone(), true));
            let (module, paths) = &modules[file];
            for (spec, path) in paths {
                if path == AUTHORING_MODULE {
                    continue;
                }
                if visiting.contains(path) {
                    return Err(Diagnostic::at(
                        file,
                        text,
                        module.requests[spec] as usize,
                        "PLAN-3",
                        "cyclic import",
                    ));
                }
                stack.push((path.clone(), false));
            }
        }
    }

    if let Some(file) = files
        .keys()
        .find(|file| crate::limits::valid_path(file) && !linked.contains_key(*file))
    {
        return Err(Diagnostic::error(
            file,
            "PLAN-91",
            "module is unreachable from the entry",
        ));
    }
    Ok(Linked {
        sources,
        linked,
        analysis,
    })
}

pub(crate) fn analyze_with(
    request: &CompileRequest,
    budget: &mut Budget,
    stage: crate::Stage,
    types: Option<&mut crate::pattern_test::Interface>,
) -> Result<crate::Output, Vec<Diagnostic>> {
    let arena = Allocator::default();
    let Linked {
        mut sources,
        mut linked,
        mut analysis,
    } = link_sources(&request.entry, &request.modules, &arena, budget, false)?;
    let mut executable = None;
    let mut handlers = Vec::new();
    let mut diagnostics = Vec::new();
    if stage != crate::Stage::Bind {
        let mut facts = crate::types::check(&sources, &linked, &mut analysis, budget)?;
        let mut files = BTreeSet::new();
        for declaration in facts.declarations.values() {
            let frame = declaration.frame(&request.modules)?;
            for file in [&frame.document, &frame.script]
                .into_iter()
                .chain(&frame.assets)
            {
                budget.charge(&request.entry, file.size as usize)?;
                files.insert(file.specifier.index_key().to_vec());
            }
            declaration.validate_script(&request.modules, request.limits, budget)?;
        }
        if let Some(path) = request
            .modules
            .keys()
            .find(|path| !crate::limits::valid_path(path) && !files.contains(path.as_bytes()))
        {
            return Err(
                Diagnostic::error(path, "PLAN-104", "file outside guest declarations").into(),
            );
        }
        if stage == crate::Stage::Emit {
            // Link the pure helpers after bundle resolution so they cannot
            // change source identity or participate in authored imports.
            if !facts.dates.is_empty() {
                let text = include_str!("dates.ts");
                let (module, mut source) = parse(DATES, text, budget, &arena)?;
                let mut linker = Linker {
                    file: DATES,
                    text,
                    paths: BTreeMap::new(),
                    linked: &linked,
                    locals: BTreeMap::new(),
                };
                let (exports, info) = linker.link(module, budget)?;
                source.origins = linker.locals;
                linked.insert(DATES.into(), exports);
                let helpers = BTreeMap::from([(DATES, source)]);
                let checked = crate::types::check(
                    &helpers,
                    &linked,
                    &mut BTreeMap::from([(DATES.into(), info)]),
                    budget,
                )?;
                facts.calls.extend(checked.calls);
                facts.expressions.extend(checked.expressions);
                facts.bindings.extend(checked.bindings);
                facts.generic.extend(checked.generic);
                sources.extend(helpers);
            }
        }
        let mut graph = crate::resolve::Graph {
            request,
            sources: &sources,
            exports: &linked,
            facts,
            analysis: &analysis,
            budget,
        };
        let owners = graph.pattern_handlers()?;
        handlers =
            crate::explanation::handlers(&mut graph, &owners, stage == crate::Stage::Explain)?;
        for handler in &handlers {
            diagnostics.extend(handler.diagnostics.iter().cloned());
        }
        // Handlers that share a callback repeat its diagnostics.
        let mut seen = BTreeSet::new();
        diagnostics.retain(|d| seen.insert(d.clone()));
        diagnostics.sort_by_key(|d| d.severity == crate::Severity::Notice);
        if stage == crate::Stage::Emit {
            match crate::lower::compile(graph, types, owners, &handlers) {
                Ok(plan) => executable = plan.map(Box::new),
                Err(error) if error.rule == "D16" => return Err(vec![error]),
                Err(error) => {
                    // A source error already names the binding and call path.
                    // A notice at the same site can still fail after linking.
                    if let Some(i) = diagnostics.iter().position(|d| {
                        (d.file.as_str(), d.line, d.column, &d.rule)
                            == (error.file.as_str(), error.line, error.column, &error.rule)
                    }) {
                        if diagnostics[i].severity == crate::Severity::Error {
                            return Err(diagnostics);
                        }
                        diagnostics.remove(i);
                    }
                    diagnostics.insert(0, error);
                    return Err(diagnostics);
                }
            }
            if diagnostics
                .iter()
                .any(|d| d.severity == crate::Severity::Error)
            {
                return Err(diagnostics);
            }
            // A plan repeats the flow notices of its bound handlers.
            if let Some(plan) = &executable {
                diagnostics.extend(plan.links.iter().flat_map(|link| link.diagnostics.clone()));
                diagnostics.extend(plan.diagnostics.iter().cloned());
                diagnostics.sort();
                diagnostics.dedup();
            }
        }
    }
    Ok(crate::Output {
        analysis,
        executable,
        handlers,
        diagnostics,
    })
}

/// Whether `m` is `text.split(",", 1)[0]`. The first segment exists even for an
/// empty text, unless the separator is empty.
pub(crate) fn first_segment(m: &ComputedMemberExpression) -> bool {
    matches!(m.expression.get_inner_expression(), Expression::NumericLiteral(n) if n.value == 0.)
        && matches!(m.object.get_inner_expression(), Expression::CallExpression(call)
            if matches!(call.callee.get_inner_expression(),
                Expression::StaticMemberExpression(m) if m.property.name == "split")
                && matches!(call.arguments.as_slice(),
                    [Argument::StringLiteral(sep), Argument::NumericLiteral(limit)]
                        if !sep.value.is_empty() && limit.value == 1.))
}

/// The first optional access starts the short-circuit region. A nested
/// chain expression is a separate receiver.
/// The object and the field that `e` reads, as in `s.mine.items` or
/// `s.mine?.items`.
pub(crate) fn member_of<'e, 'a>(e: &'e Expression<'a>) -> Option<(&'e Expression<'a>, &'e str)> {
    let member = match e.get_inner_expression() {
        Expression::StaticMemberExpression(member) => member,
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::StaticMemberExpression(member) => member,
            _ => return None,
        },
        _ => return None,
    };
    Some((&member.object, &member.property.name))
}

/// The call that an expression is, also at the end of an optional chain.
pub(crate) fn called<'e, 'a>(e: &'e Expression<'a>) -> Option<&'e CallExpression<'a>> {
    match e.get_inner_expression() {
        Expression::CallExpression(call) => Some(call),
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::CallExpression(call) => Some(call),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn chain_links<'a>(
    mut member: &'a MemberExpression<'a>,
) -> Vec<&'a MemberExpression<'a>> {
    let mut links = vec![member];
    while let Some(inner) = member.object().as_member_expression() {
        links.push(inner);
        member = inner;
    }
    links.reverse();
    let start = links.iter().position(|m| m.optional()).unwrap_or(0);
    links.drain(..start);
    links
}

#[cfg(test)]
use crate::flow;
#[cfg(test)]
#[path = "../tests/lowering/nested.rs"]
mod nested;

#[cfg(test)]
#[test]
fn nested_join_keeps_only_the_static_flag_before_reference_verification() {
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), nested::HANDLER.into())].into(),
        limits: Default::default(),
        edits: Default::default(),
        lock: None,
        lock_mode: crate::LockMode::Init,
    };
    let mut budget = crate::limits::validate(&request).unwrap();
    let arena = Allocator::default();
    let Linked {
        sources,
        linked,
        mut analysis,
    } = link_sources(&request.entry, &request.modules, &arena, &mut budget, false).unwrap();
    let facts = crate::types::check(&sources, &linked, &mut analysis, &mut budget).unwrap();
    let mut graph = crate::resolve::Graph {
        request: &request,
        sources: &sources,
        exports: &linked,
        facts,
        analysis: &analysis,
        budget: &mut budget,
    };
    let mut inspected = false;
    // A loop-carried scalar field reference has no verified write origin.
    // Its flow verdict is available before the verifier checks the plan.
    let owners = graph.pattern_handlers().unwrap();
    let result = crate::lower::build(graph, None, owners, &[], |plan, flows| {
        use commonfabric_core_ir::plan::LabelExpr;
        let label = nested::check_write(flows, plan);
        assert!(
            matches!(label, LabelExpr::Join { terms } if matches!(terms.as_slice(), [LabelExpr::Field { .. }]))
        );
        inspected = true;
    });
    assert!(inspected, "{result:?}");
}
