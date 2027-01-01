//! Stage 1b. Symbol IDs are local to one parsed module. A linked name keeps
//! its defining module throughout substitution and body checking.
use crate::{
    AUTHORING_MODULE, Analysis, Diagnostic,
    frontend::{Exports, Origin, literal},
    limits::Budget,
    lines::Lines,
    resolve::Path,
    table,
};
use oxc_ast::{AstKind, ast::*};
use oxc_span::{GetSpan, Span};
pub(crate) use oxc_syntax::symbol::SymbolId;
use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    rc::Rc,
};
#[cfg(not(feature = "oxc-0-158"))]
use {
    compat_oxc_ast as oxc_ast, compat_oxc_semantic as oxc_semantic, compat_oxc_span as oxc_span,
    compat_oxc_syntax as oxc_syntax,
};
mod annotations;
mod bodies;
mod calls;
pub(crate) mod exchange;
mod expressions;
mod groups;
pub(crate) mod matches;
mod temporal;
pub(crate) use bodies::finite;
pub(crate) use calls::{OPENS_ONE_TYPE, plain};
pub(crate) use expressions::{is_const, negative_number_literal};
pub(crate) mod jsx;
pub(crate) use temporal::{DateUse, Temporal};
type Result<T> = std::result::Result<T, Diagnostic>;
pub(crate) type Key = (String, SymbolId);
pub(crate) type Fields = Map<String, Field>;
type Attributes = Vec<(String, Option<Ty>)>;
/// What to write instead of an operation that does not take `unknown`.
pub(crate) const UNKNOWN: &str =
    "Check a value of type `unknown` with `decode<Order>(item)`, and use its `value`.";

/// What to write instead of the `time` of a pattern's context as a value.
pub(crate) const TIME: &str = "Call `time` with its period where you need the time, as in `time({ minutes: 15 })`. It is not a value that a pattern can keep or pass on.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Field {
    pub ty: Ty,
    pub attributes: Attributes,
    readonly: bool,
    pub(crate) default: bool,
}
impl Field {
    /// A direct output or handler can repeat a state policy. An independent
    /// declaration of the same gesture must survive either order of composition.
    pub(crate) fn merge_attribute(&mut self, attr: &(String, Option<Ty>)) -> bool {
        if self.attributes.contains(attr) {
            return true;
        }
        let gesture = |role: &str| matches!(role, "pairedContract" | "uiContract");
        if gesture(&attr.0)
            && let Some((role, _)) = self
                .attributes
                .iter_mut()
                .find(|(name, value)| gesture(name) && value == &attr.1)
        {
            *role = "uiContract".into();
            return true;
        }
        false
    }

    pub(crate) fn new(ty: Ty) -> Self {
        Self {
            ty,
            attributes: vec![],
            readonly: false,
            default: false,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Mutable,
    Readonly,
    Collection,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ty {
    Bool,
    Number,
    Int,
    String,
    Text,
    Literal(commonfabric_core_ir::plan::Text),
    Numeric(String),
    IntLiteral(i64),
    Boolean(bool),
    Undefined,
    Null,
    Void,
    Opaque,
    Principal,
    CurrentPrincipal,
    AnyOf(Rc<Vec<Ty>>),
    Bytes,
    Blob,
    View,
    Regex(Rc<matches::Regex>),
    /// What a regular expression with these groups found in a text.
    Match(Rc<[matches::Group]>),
    Record(Rc<Fields>),
    /// The requested headers of a response, under the names of the request.
    Headers(Rc<Fields>),
    Row(Key, Rc<Fields>),
    Ref(Key),
    /// A row that a person dropped. The handler says which rows it takes, and
    /// the kernel refuses a row of another type.
    Dropped,
    Tuple(Rc<Vec<Ty>>),
    Array(Rc<Ty>, Mode),
    Union(Rc<Vec<Ty>>),
    Optional(Rc<Ty>),
    Nullable(Rc<Ty>),
    Map(Rc<Ty>, Rc<Ty>),
    Set(Rc<Ty>),
    Writable(Rc<Ty>),
    Available(Rc<Ty>),
    Vector(Rc<Ty>),
    Function(Rc<Vec<Ty>>, Rc<Ty>, Effect),
    Generic(Key),
    // Distinct, rigid types when checking a generic declaration (LANG-105).
    Parameter(Key, Option<Rc<Ty>>),
    Verb(Rc<Ty>),
    // Alias expansion preserves admission until the handler consumes it.
    AdmitsSender(Rc<Ty>),
    RequiresOwner(Rc<Ty>),
    Handler(Rc<Ty>, Rc<Ty>),
    Writer(Key),
    ReviewedWriter(Key, Rc<Ty>),
    Policy(Key),
    Pattern(Rc<Ty>, Rc<Ty>),
    Instance(Rc<Ty>),
    Guest(Rc<crate::frontend::GuestDeclaration>, Rc<Ty>),
    Author(String),
    Namespace(String),
    Builtin(String),
    Method(Rc<Ty>, String),
    /// A value of the standard `Temporal` object, and the constructor of one.
    Temporal(Temporal),
    Constructor(Temporal),
}
/// What a call of a function does besides giving a result, as a set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Effect(u8);
impl Effect {
    pub const PURE: Self = Self(0);
    /// A variable or an array of an enclosing function. Lowering follows an
    /// array through its aliases and refuses a change to a stored one.
    pub const LOCAL: Self = Self(1);
    /// Uses an operation that only the server has.
    pub const SERVER: Self = Self(2);
    pub const STATE: Self = Self(4);

    pub fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
    const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}
use Ty as T;

const COLLECTION_KEY_ERROR: &str =
    "Map and Set require a scalar key. Use a string, number or row reference instead of an object.";

pub(crate) fn literal_shape(text: &commonfabric_core_ir::plan::Text) -> String {
    match std::str::from_utf8(text.index_key()) {
        Ok(s) => serde_json::to_string(s).unwrap(),
        Err(_) => {
            let escaped: String = text
                .to_utf16()
                .iter()
                .map(|unit| format!("\\u{unit:04x}"))
                .collect();
            format!("\"{escaped}\"")
        }
    }
}

impl Ty {
    /// Whether this is the `time` of a pattern's context.
    pub(crate) fn is_time(&self) -> bool {
        matches!(self, Self::Author(name) if name == "time")
    }

    /// Finds the case selected by a literal on a discriminating field.
    pub(crate) fn tagged_case(
        cases: &[Ty],
        key: &str,
        value: &commonfabric_core_ir::plan::Text,
    ) -> Option<usize> {
        let mut seen = Set::new();
        let mut found = None;
        for (i, case) in cases.iter().enumerate() {
            let T::Literal(tag) = &case.fields()?.get(key)?.ty else {
                return None;
            };
            if !seen.insert(tag) {
                return None;
            }
            if tag == value {
                found = Some(i);
            }
        }
        found
    }

    // Mutable collections require the same row shape in both directions.
    // A narrower handler state may omit policies enforced by the stored row.
    fn same_element_type(&self, other: &Self) -> bool {
        if let (Self::Row(_, actual), Self::Row(_, expected)) = (self, other) {
            return actual.len() == expected.len()
                && expected.iter().all(|(name, want)| {
                    actual.get(name).is_some_and(|field| {
                        field.ty == want.ty
                            && field.readonly == want.readonly
                            && field.default == want.default
                            && want
                                .attributes
                                .iter()
                                .all(|attr| field.attributes.contains(attr))
                    })
                });
        }
        self == other
    }

    fn array(self) -> Self {
        Self::Array(self.into(), Mode::Mutable)
    }
    pub(crate) fn optional(self) -> Self {
        if matches!(self, Self::Optional(_) | Self::Undefined) {
            self
        } else {
            Self::Optional(self.into())
        }
    }
    pub(crate) fn present(&self) -> Self {
        match self {
            Self::Optional(x) | Self::Nullable(x) => x.present(),
            _ => self.clone(),
        }
    }
    /// Whether every value of the type is true in a condition.
    pub(crate) fn always_true(&self) -> bool {
        matches!(
            self,
            Self::Row(..)
                | Self::Ref(_)
                | Self::Record(_)
                | Self::Match(_)
                | Self::Tuple(_)
                | Self::Array(..)
                | Self::Map(..)
                | Self::Set(_)
                | Self::Bytes
                | Self::Vector(_)
                | Self::Headers(_)
        ) || matches!(self, Self::Union(parts) if parts.iter().all(Self::always_true))
    }
    /// Reports whether the type says that a value is there. A type parameter
    /// can stand for a type whose values can be absent.
    pub(crate) fn excludes_absence(&self) -> bool {
        !matches!(
            self,
            Self::Optional(_)
                | Self::Undefined
                | Self::Void
                | Self::Opaque
                | Self::View
                | Self::Available(_)
                | Self::Generic(_)
                | Self::Parameter(..)
        )
    }
    /// Reports whether `null` is one of the type's values.
    pub(crate) fn admits_null(&self) -> bool {
        match self {
            Self::Null | Self::Nullable(_) => true,
            Self::Optional(x) => x.admits_null(),
            _ => false,
        }
    }
    /// The type of `value` in `value ?? fallback` where the fallback is not
    /// used. LANG-96 replaces absence only, so a `null` stays. JavaScript
    /// replaces both.
    pub(crate) fn without_absence(&self) -> Self {
        match self {
            Self::Optional(x) => (**x).clone(),
            _ => self.clone(),
        }
    }
    pub(crate) fn string_enum(&self) -> bool {
        matches!(self, Self::Union(items) if items.iter().all(|item| matches!(item, Self::Literal(_))))
    }
    /// Whether a page can show this value in one place: elements, or an instance
    /// that can be absent or `null`.
    pub(crate) fn placed(&self) -> bool {
        matches!(self, Self::View) || self.shows_instance()
    }
    /// Whether this is an instance, or nothing in its place.
    pub(crate) fn shows_instance(&self) -> bool {
        matches!(self.present(), Self::Instance(_))
    }
    pub(crate) fn nullable_view(&self) -> bool {
        matches!(self, Self::Nullable(t) if **t == Self::View)
    }
    /// Whether this is a list of elements or of instances.
    pub(crate) fn placed_list(&self) -> bool {
        matches!(self.present(), Self::Array(item, _) if item.placed() || item.nullable_view())
    }
    pub(crate) fn printable(&self) -> bool {
        match self {
            Self::Union(items) => items.iter().all(Self::printable),
            _ => matches!(
                self.wide(),
                Self::String | Self::Number | Self::Int | Self::Bool
            ),
        }
    }

    /// Collection equality requires value keys. Only lowering knows which
    /// interfaces resolve to a single row relation.
    pub(crate) fn check_collection_key(
        &self,
        linked: impl FnOnce(&Key) -> bool,
    ) -> std::result::Result<(), &'static str> {
        let (Self::Map(key, _) | Self::Set(key)) = self else {
            return Ok(());
        };
        let mut key = key.as_ref();
        while let Self::Optional(inner) | Self::Nullable(inner) = key {
            key = inner;
        }
        match key {
            Self::Null => true,
            Self::Row(id, _) | Self::Ref(id) => linked(id),
            Self::Principal | Self::Blob | Self::Instance(_) => true,
            _ => key.printable(),
        }
        .then_some(())
        .ok_or(COLLECTION_KEY_ERROR)
    }

    /// Operators can use a constraint, but storing a parameter in a local
    /// must preserve its identity when the inferred type is widened.
    fn upper_bound(&self) -> &Self {
        let mut ty = self;
        while let Self::Parameter(_, Some(bound)) = ty {
            ty = bound;
        }
        ty
    }
    fn wide(&self) -> Self {
        match self {
            Self::Literal(_) | Self::Text => Self::String,
            Self::Numeric(_) => Self::Number,
            Self::IntLiteral(_) => Self::Int,
            Self::Boolean(_) => Self::Bool,
            _ => self.clone(),
        }
    }
    pub(crate) fn text_change() -> Self {
        Self::record([
            ("from", T::Number),
            ("insert", T::String),
            ("to", T::Number),
        ])
    }
    pub(crate) fn record<const N: usize>(pairs: [(&str, Self); N]) -> Self {
        Self::Record(Rc::new(
            pairs
                .into_iter()
                .map(|(k, t)| (k.into(), Field::new(t)))
                .collect(),
        ))
    }
    pub(crate) fn fields(&self) -> Option<&Fields> {
        match self {
            Self::Record(f) | Self::Row(_, f) => Some(f),
            Self::Instance(t) => t.fields(),
            _ => None,
        }
    }
    pub(crate) fn item(&self) -> Option<Ty> {
        match self {
            Self::Array(t, _) | Self::Set(t) => Some((**t).clone()),
            Self::Map(k, v) => Some(Self::Tuple(Rc::new(vec![(**k).clone(), (**v).clone()]))),
            Self::String | Self::Text | Self::Literal(_) => Some(Self::String),
            _ => None,
        }
    }
    // Keep field names and element types in the analysis. A recursive row
    // reference terminates the expansion at its nominal boundary.
    pub(crate) fn shape(&self) -> String {
        self.shape_in_union(false)
    }
    fn shape_in_union(&self, tagged: bool) -> String {
        let kind = self.plan();
        match self {
            T::Record(fs) | T::Headers(fs) | T::Row(_, fs) => {
                let fields = fs
                    .iter()
                    .map(|(name, field)| {
                        let name = serde_json::Value::String(name.clone());
                        let ty = match &field.ty {
                            T::Literal(value) if tagged => literal_shape(value),
                            t => t.shape(),
                        };
                        format!("{name}:{ty}")
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{kind}{{{fields}}}")
            }
            T::Tuple(ts) => {
                let fields = ts
                    .iter()
                    .enumerate()
                    .map(|(i, t)| format!("\"{i}\":{}", t.shape()))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("Record{{{fields}}}")
            }
            T::Union(xs) => {
                let mut items = xs
                    .iter()
                    .map(|t| match t {
                        T::Literal(s) => literal_shape(s),
                        _ => t.shape_in_union(true),
                    })
                    .collect::<Vec<_>>();
                items.sort();
                items.dedup();
                format!("{kind}<{}>", items.join(","))
            }
            T::AdmitsSender(t) | T::RequiresOwner(t) => t.shape_in_union(tagged),
            T::Optional(t) | T::Nullable(t) | T::Array(t, _) | T::Writable(t) | T::Set(t) => {
                format!("{kind}<{}>", t.shape())
            }
            T::Map(k, v) => format!("Map<{},{}>", k.shape(), v.shape()),
            _ => kind.into(),
        }
    }
    fn plan(&self) -> &'static str {
        match self {
            Self::Bool | Self::Boolean(_) => "Bool",
            Self::Number | Self::Numeric(_) => "Number",
            Self::Int | Self::IntLiteral(_) => "Int",
            Self::Literal(_) | Self::String => "String",
            Self::Text => "Text",
            Self::Union(_) if self.string_enum() => "Enum",
            Self::Union(_) => "Union",
            Self::Record(_) | Self::Headers(_) | Self::Tuple(_) => "Record",
            Self::Row(..) | Self::Ref(_) => "Row",
            Self::Dropped => "Dropped row",
            Self::Array(_, Mode::Collection) => "Collection",
            Self::Array(..) => "Array",
            Self::Optional(_) => "Optional",
            Self::Nullable(_) | Self::Null => "Nullable",
            Self::Opaque => "Opaque",
            Self::Undefined | Self::Void => "Unit",
            Self::Writable(_) => "FieldRef",
            Self::AnyOf(_) => "AnyOf",
            Self::Policy(_) => "PolicyOf",
            Self::CurrentPrincipal => "CurrentPrincipal",
            Self::Principal => "Principal",
            Self::Bytes => "Bytes",
            Self::Blob => "Blob",
            Self::Map(..) => "Map",
            Self::Set(_) => "Set",
            Self::Handler(..) | Self::Writer(_) | Self::ReviewedWriter(..) => "Handler",
            Self::Pattern(..) => "PatternRef",
            Self::Verb(_) => "Verb",
            Self::AdmitsSender(t) | Self::RequiresOwner(t) => t.plan(),
            Self::Instance(_) => "InstanceRef",
            Self::Guest(..) => "Guest",
            Self::View => "Template",
            Self::Vector(_) => "Vector",
            Self::Available(_) => "Available",
            Self::Regex(_) => "RegExp",
            Self::Match(_) => "RegExp match",
            Self::Function(..) | Self::Generic(_) => "Function",
            Self::Parameter(..) => "Type parameter",
            Self::Author(_) | Self::Namespace(_) | Self::Builtin(_) | Self::Method(..) => "Binding",
            Self::Temporal(kind) => kind.name(),
            Self::Constructor(_) => "Binding",
        }
    }
}
/// A variable that a pattern declares, or the variable of a loop.
pub(crate) struct Taken<'a> {
    pub pattern: &'a BindingPattern<'a>,
    pub value: &'a Expression<'a>,

    /// Whether the variable takes one item of `value` after another.
    pub each: bool,

    pub kind: VariableDeclarationKind,
}

/// A variable that a parameter declares.
pub(crate) struct Parameter<'a> {
    pub pattern: &'a BindingPattern<'a>,

    /// The place of the parameter in its function.
    pub index: usize,

    /// How many functions are around the variable.
    pub functions: usize,
}

pub(crate) struct Source<'a> {
    pub program: &'a Program<'a>,
    lines: Lines,
    pub refs: Map<u32, SymbolId>,
    pub accesses: Map<u32, &'a StaticMemberExpression<'a>>,
    pub decls: Map<SymbolId, AstKind<'a>>,

    /// The variable declarators, object properties, attributes of elements and
    /// assignments, by their start.
    pub holders: Map<u32, AstKind<'a>>,

    /// The ends of the texts, template parts and regular expressions, by their
    /// start. A text also has its value.
    pub literals: Map<u32, (u32, Option<&'a str>)>,

    /// The variables that take a part of a value, as in `const { name } = row`,
    /// and those of loops.
    pub taken: Map<SymbolId, Taken<'a>>,

    pub parameters: Map<SymbolId, Parameter<'a>>,

    /// The ends of the assignments to variables, by their start.
    writes: Map<u32, u32>,

    pub origins: Map<SymbolId, Origin>,
    pub type_only: Set<SymbolId>,
    pub value_exports: Map<SymbolId, Vec<String>>,
    pub constant: Set<SymbolId>,
    /// The symbols declared outside every function.
    module: Set<SymbolId>,
    pub early_read: Option<&'a IdentifierReference<'a>>,
    /// The names that nothing assigns after their declaration.
    pub stable: Set<SymbolId>,
    /// The variables that assignments write, by the position of the assignment.
    assigned: Map<u32, SymbolId>,
    /// The variables that a function inside their own function assigns.
    captured: Set<SymbolId>,
    forbidden: Vec<(Span, &'static str)>,
    calls: Map<u32, usize>,
}
impl<'a> Source<'a> {
    /// An error at the start of `span` in this source, which `file` names.
    pub(crate) fn error(
        &self,
        file: &str,
        span: Span,
        rule: &str,
        message: impl Into<String>,
    ) -> Diagnostic {
        let text = self.program.source_text;
        let position = self.lines.position(text, span.start as usize);
        Diagnostic::positioned(file, position, rule, message)
    }

    pub(crate) fn symbol(&self, file: &str, id: &IdentifierReference) -> Option<Key> {
        Some((file.into(), *self.refs.get(&id.span.start)?))
    }

    /// The assignments to a variable, such as `to = "/a"` and `page++`.
    pub fn assignments(&self, variable: SymbolId) -> impl Iterator<Item = Span> {
        let assigned = self.assigned.iter();
        let names = assigned.filter(move |(_, symbol)| **symbol == variable);
        names.filter_map(|(&name, _)| {
            let mut writes = self.writes.range(..=name).rev();
            let write = writes.find(|(_, end)| **end > name);
            write.map(|(&start, &end)| Span::new(start, end))
        })
    }

    pub fn new(program: &'a Program<'a>) -> Self {
        Self {
            program,
            lines: Lines::new(program.source_text),
            refs: Map::new(),
            accesses: Map::new(),
            decls: Map::new(),
            holders: Map::new(),
            literals: Map::new(),
            taken: Map::new(),
            parameters: Map::new(),
            writes: Map::new(),
            origins: Map::new(),
            type_only: Set::new(),
            value_exports: Map::new(),
            constant: Set::new(),
            module: Set::new(),
            early_read: None,
            stable: Set::new(),
            assigned: Map::new(),
            captured: Set::new(),
            forbidden: vec![],
            calls: Map::new(),
        }
    }
    pub fn index(&mut self, node: AstKind<'a>, scopes: &oxc_semantic::Scoping) {
        if matches!(
            node,
            AstKind::VariableDeclarator(_)
                | AstKind::ObjectProperty(_)
                | AstKind::JSXAttribute(_)
                | AstKind::AssignmentExpression(_)
        ) {
            self.holders.insert(node.span().start, node);
        }
        let span = node.span();
        match node {
            AstKind::StringLiteral(text) => {
                let value = Some(text.value.as_str());
                self.literals.insert(span.start, (span.end, value));
            }
            AstKind::TemplateElement(_) | AstKind::RegExpLiteral(_) => {
                self.literals.insert(span.start, (span.end, None));
            }
            AstKind::AssignmentExpression(_) | AstKind::UpdateExpression(_) => {
                self.writes.insert(span.start, span.end);
            }
            AstKind::VariableDeclarator(v) if v.id.get_binding_identifier().is_none() => {
                if let Some(value) = &v.init {
                    self.take(v, value, false);
                }
            }
            AstKind::ForOfStatement(f) => {
                if let ForStatementLeft::VariableDeclaration(left) = &f.left {
                    for v in &left.declarations {
                        self.take(v, &f.right, true);
                    }
                }
            }
            _ => {}
        }
        let name = match node {
            AstKind::BindingIdentifier(id) => {
                if let Some(symbol) = id.symbol_id.get() {
                    if !scopes.symbol_is_mutated(symbol) {
                        self.stable.insert(symbol);
                    }
                    if scopes.symbol_scope_id(symbol) == scopes.root_scope_id() {
                        self.module.insert(symbol);
                    }
                }
                None
            }
            AstKind::FormalParameters(parameters) => {
                for (index, p) in parameters.items.iter().enumerate() {
                    let names = p.pattern.get_binding_identifiers();
                    for symbol in names.iter().filter_map(|id| id.symbol_id.get()) {
                        let around = scopes.scope_ancestors(scopes.symbol_scope_id(symbol));
                        let functions =
                            around.filter(|scope| scopes.scope_flags(*scope).is_function());
                        let parameter = Parameter {
                            pattern: &p.pattern,
                            index,
                            functions: functions.count(),
                        };
                        self.parameters.insert(symbol, parameter);
                    }
                }
                None
            }
            AstKind::IdentifierReference(id) => {
                if let Some(reference) = id.reference_id.get().map(|r| scopes.get_reference(r))
                    && let Some(s) = reference.symbol_id()
                {
                    self.refs.insert(id.span.start, s);
                    if reference.is_write() {
                        self.assigned.insert(id.span.start, s);
                        let declared = scopes.symbol_scope_id(s);
                        if scopes
                            .scope_ancestors(reference.scope_id())
                            .take_while(|scope| *scope != declared)
                            .any(|scope| scopes.scope_flags(scope).is_function())
                        {
                            self.captured.insert(s);
                        }
                    }
                }
                None
            }
            AstKind::StaticMemberExpression(m)
                if matches!(m.object.get_inner_expression(), Expression::Identifier(_)) =>
            {
                self.accesses.insert(m.span.start, m);
                None
            }
            AstKind::CallExpression(c) => {
                self.calls.insert(
                    c.callee.span().start,
                    c.type_arguments.as_ref().map_or(0, |t| t.params.len()),
                );
                None
            }
            AstKind::TSInterfaceDeclaration(d) => Some(&d.id),
            AstKind::TSTypeAliasDeclaration(d) => Some(&d.id),
            AstKind::Function(f) => f.id.as_ref(),
            AstKind::VariableDeclarator(v) => v.id.get_binding_identifier(),
            AstKind::VariableDeclaration(v) if v.kind == VariableDeclarationKind::Var => {
                self.forbidden
                    .push((v.span, "use const or let instead of var"));
                None
            }
            AstKind::TSConditionalType(_) => {
                self.forbidden
                    .push((node.span(), "conditional type; write a concrete type"));
                None
            }
            AstKind::TSNonNullExpression(_) => {
                self.forbidden.push((
                    node.span(),
                    "nothing checks `!` when the pattern runs. Put the value into a `const` and \
                     test that, or give another value with `??`",
                ));
                None
            }
            AstKind::TSAnyKeyword(_)
            | AstKind::TSMappedType(_)
            | AstKind::TSIndexSignature(_)
            | AstKind::TSTemplateLiteralType(_)
            | AstKind::Decorator(_) => {
                self.forbidden
                    .push((node.span(), "write a concrete type or narrow the value"));
                None
            }
            _ => None,
        };
        if let Some(s) = name.and_then(|n| n.symbol_id.get()) {
            self.decls.insert(s, node);
            if scopes.symbol_flags(s).is_const_variable() {
                self.constant.insert(s);
            }
        }
    }

    fn take(&mut self, v: &'a VariableDeclarator<'a>, value: &'a Expression<'a>, each: bool) {
        let names = v.id.get_binding_identifiers();
        for symbol in names.iter().filter_map(|id| id.symbol_id.get()) {
            let taken = Taken {
                pattern: &v.id,
                value,
                each,
                kind: v.kind,
            };
            self.taken.insert(symbol, taken);
        }
    }
}
/// The types that tests and assignments show for variables and fields.
type FactMap = Map<Path, Ty>;

/// What is known at one place in a function.
#[derive(Default, Clone)]
struct Known {
    facts: FactMap,
    /// Only a test that the facts exclude leads here.
    unreachable: bool,
}
impl std::ops::Deref for Known {
    type Target = FactMap;
    fn deref(&self) -> &FactMap {
        &self.facts
    }
}
impl std::ops::DerefMut for Known {
    fn deref_mut(&mut self) -> &mut FactMap {
        &mut self.facts
    }
}

/// Keeps what holds on both of two ways to the same place.
fn meet(known: &mut Known, other: &Known) {
    if known.unreachable {
        known.clone_from(other);
    } else if !other.unreachable {
        known.retain(|path, ty| other.get(path) == Some(ty));
    }
}

/// Adds one more way to a place that several ways reach.
fn arrive(place: &mut Option<Known>, from: &Known) {
    match place {
        _ if from.unreachable => {}
        Some(known) => meet(known, from),
        None => *place = Some(from.clone()),
    }
}

#[derive(Default, Clone)]
struct Flow {
    facts: Known,
    /// The effects so far, and the first place with the strongest of them.
    effect: Option<(Effect, Span)>,
}
type CheckedCall<'a> = (&'a CallExpression<'a>, Ty, Vec<Ty>);

#[derive(Default)]
pub(crate) struct Facts<'a> {
    pub presentations: Map<(String, u32), commonfabric_core_ir::plan::UiTarget>,
    pub declarations: Map<(String, u32), Rc<crate::frontend::GuestDeclaration>>,
    pub guests: Map<(String, u32), (Rc<crate::frontend::GuestDeclaration>, Rc<Ty>)>,
    pub expressions: Map<(String, u32, u32), Ty>,
    /// The `&&` and `||` of which only the truth matters. Their operands need
    /// no type in common.
    pub conditions: Set<(String, u32, u32)>,
    /// The type of each variable and parameter, by the position of its name.
    pub bindings: Map<(String, u32), Ty>,
    pub calls: Map<(String, u32, u32), CheckedCall<'a>>,
    /// Arguments in an event arrow that hold a value of the event, by their
    /// place, with the name under which the host sends the value.
    pub event_values: Map<(String, u32, u32), String>,
    /// Calls and properties that `dates.ts` answers, by their place.
    pub dates: Map<(String, u32, u32), DateUse<'a>>,
    pub public_boundary: bool,
    pub regions: Map<(String, u32), usize>,
    /// Calls of `map` that a page shows and that give instances.
    pub shown: Set<(String, u32, u32)>,
    pub applications: Map<(String, u32), Key>,
    /// The inputs that each element or call of a pattern gives.
    pub given: Map<(String, u32), Set<String>>,
    pub slots: Map<(String, u32), (Key, Option<String>)>,
    pub bound_contracts: Map<(String, u32), (Ty, Ty)>,
    pub instance_args: Map<(String, u32), Ty>,
    pub instance_sites: Map<(String, u32), String>,
    pub listing_permissions: Set<(String, u32)>,
    /// Patterns that a runtime update must never loosen.
    pub never_relax: Set<(String, u32)>,
    pub issue_attributes: Map<(String, u32), Attributes>,
    pub record_policies: Map<(String, u32), (String, Option<Ty>)>,
    pub decorated_records: Map<(String, u32), String>,
    pub sender_handlers: Set<(String, u32)>,
    /// The operand of each `return` of a handler, and whether it calls `open`.
    pub handler_returns: Map<(String, u32, u32), bool>,
    /// The handlers that return what `open` gives (LANG-139).
    pub opened_handlers: Set<(String, u32)>,
    /// The bodies of functions that can end in more than one place.
    pub several_ends: Set<(String, u32)>,
    /// The result of each handler that returns a value before its end, or that
    /// can end in more than one place.
    pub handler_results: Map<(String, u32), Ty>,
    pub owner_handlers: Set<(String, u32)>,
    pub writes: Set<(String, u32)>,
    /// The calls of `map` over groups that each have a first row (LANG-128).
    pub group_maps: Set<(String, u32)>,
    pub instance_writes: Map<(String, u32), (Key, String)>,
    /// What an author should know about declarations that compile.
    pub notices: Vec<Diagnostic>,
    /// The uses of each generic function. The fields above hold the types in
    /// its body for one use at a time.
    pub generic: Map<Key, Generic<'a>>,
}

/// What the checker found in a generic function, for each list of type
/// arguments. The first use is the declaration, with its type parameters open.
pub(crate) struct Generic<'a> {
    span: Span,
    /// The use whose types the fields of `Facts` hold.
    selected: usize,
    uses: Vec<Instantiation<'a>>,
}

struct Instantiation<'a> {
    arguments: Vec<Ty>,
    signature: Ty,
    /// Empty while this use is selected.
    body: BodyFacts<'a>,
}

/// The facts about the body of a generic function that can depend on its type
/// arguments.
#[derive(Default)]
struct BodyFacts<'a> {
    expressions: Map<(String, u32, u32), Ty>,
    bindings: Map<(String, u32), Ty>,
    calls: Map<(String, u32, u32), CheckedCall<'a>>,
    dates: Map<(String, u32, u32), DateUse<'a>>,
    shown: Set<(String, u32, u32)>,
    issue_attributes: Map<(String, u32), Attributes>,
    writes: Set<(String, u32)>,
}

/// The work of moving one fact.
const FACT_WORK: usize = 32;

impl<'a> Facts<'a> {
    /// Whether `e` is an assignment, or a call that changes stored data, a
    /// `Map` or a `Set`. A function that ends with one gives no value.
    pub fn only_changes(&self, file: &str, e: &Expression) -> bool {
        match e.get_inner_expression() {
            Expression::AssignmentExpression(_) | Expression::UpdateExpression(_) => true,
            Expression::CallExpression(c) => {
                let call = self
                    .calls
                    .get(&(file.into(), c.span.start, c.span.end))
                    .map(|(_, called, _)| called);
                let Some(Ty::Method(of, name)) = call else {
                    return false;
                };
                match (&**of, name.as_str()) {
                    (Ty::Map(..), "set") | (Ty::Set(_), "add") => true,
                    // These give a value, such as the length after a `push`.
                    (Ty::Array(_, Mode::Mutable), _) => false,
                    _ => self.writes.contains(&(file.into(), c.span.start)),
                }
            }
            _ => false,
        }
    }

    /// Removes the facts about a part of a file that can depend on a type
    /// argument, and returns them. The pattern names every field, so that a new
    /// one has to go to one of the two groups.
    fn take(&mut self, file: &str, span: Span) -> BodyFacts<'a> {
        let Self {
            expressions,
            bindings,
            calls,
            dates,
            shown,
            issue_attributes,
            writes,
            // These are about patterns, handlers and views, which no generic
            // function gives, or are the same for every type argument.
            presentations: _,
            never_relax: _,
            declarations: _,
            guests: _,
            conditions: _,
            event_values: _,
            public_boundary: _,
            regions: _,
            applications: _,
            given: _,
            slots: _,
            bound_contracts: _,
            instance_args: _,
            instance_sites: _,
            listing_permissions: _,
            record_policies: _,
            decorated_records: _,
            sender_handlers: _,
            handler_returns: _,
            opened_handlers: _,
            several_ends: _,
            handler_results: _,
            owner_handlers: _,
            group_maps: _,
            instance_writes: _,
            notices: _,
            generic: _,
        } = self;
        let names = (file.to_owned(), span.start)..(file.to_owned(), span.end);
        let sites = (file.to_owned(), span.start, 0)..(file.to_owned(), span.end, 0);
        BodyFacts {
            expressions: expressions.extract_if(sites.clone(), |_, _| true).collect(),
            bindings: bindings.extract_if(names.clone(), |_, _| true).collect(),
            calls: calls.extract_if(sites.clone(), |_, _| true).collect(),
            dates: dates.extract_if(sites.clone(), |_, _| true).collect(),
            shown: shown.extract_if(sites, |_| true).collect(),
            issue_attributes: issue_attributes
                .extract_if(names.clone(), |_, _| true)
                .collect(),
            writes: writes.extract_if(names, |_| true).collect(),
        }
    }

    /// Adds facts that `take` removed. Returns the work.
    fn put(&mut self, body: BodyFacts<'a>) -> usize {
        let BodyFacts {
            expressions,
            bindings,
            calls,
            dates,
            shown,
            issue_attributes,
            writes,
        } = body;
        let count = expressions.len()
            + bindings.len()
            + calls.len()
            + dates.len()
            + shown.len()
            + issue_attributes.len()
            + writes.len();
        self.expressions.extend(expressions);
        self.bindings.extend(bindings);
        self.calls.extend(calls);
        self.dates.extend(dates);
        self.shown.extend(shown);
        self.issue_attributes.extend(issue_attributes);
        self.writes.extend(writes);
        FACT_WORK * count
    }

    /// Adds a use of a generic function whose body was just checked. `selected`
    /// holds the types of the selected use. Returns the work.
    fn record(
        &mut self,
        key: &Key,
        span: Span,
        selected: BodyFacts<'a>,
        arguments: Vec<Ty>,
        signature: Ty,
    ) -> usize {
        let mut body = BodyFacts::default();
        let mut work = 0;
        if self.generic.contains_key(key) {
            body = self.take(&key.0, span);
            work = self.put(selected);
        }
        let generic = self.generic.entry(key.clone()).or_insert(Generic {
            span,
            selected: 0,
            uses: vec![],
        });
        generic.uses.push(Instantiation {
            arguments,
            signature,
            body,
        });
        work
    }

    /// Selects the use of a generic function with these parameter types. The
    /// checker makes one signature for each list of type arguments, so its
    /// identity tells the uses apart. Returns the work, or nothing for a
    /// signature that the checker did not make.
    pub fn select(&mut self, key: &Key, parameters: &Rc<Vec<Ty>>) -> Option<usize> {
        let Some(mut generic) = self.generic.remove(key) else {
            return Some(0);
        };
        let mut work = generic.uses.len();
        let found = generic.uses.iter().position(
            |use_| matches!(&use_.signature, Ty::Function(own, ..) if Rc::ptr_eq(own, parameters)),
        );
        if let Some(found) = found
            && found != generic.selected
        {
            let selected = &mut generic.uses[generic.selected];
            selected.body = self.take(&key.0, generic.span);
            work += self.put(std::mem::take(&mut generic.uses[found].body));
            generic.selected = found;
        }
        self.generic.insert(key.clone(), generic);
        found.map(|_| work)
    }
}

/// What to do about a value that can be `undefined`. A test of `list[i]` says
/// nothing about the next `list[i]`, so the test needs a name.
const ABSENT: &str = "The value can be undefined here. Put it into a `const` and test that, use \
                      `?.`, or give another value with `??`.";

struct Checker<'a, 'b> {
    facts: Facts<'a>,
    attributes: Attributes,
    alias_attributes: Map<Key, Attributes>,
    file: String,
    sources: &'b Map<&'a str, Source<'a>>,
    exports: &'b Map<String, Exports>,
    analysis: &'b mut Analysis,
    budget: &'b mut Budget,
    table: table::Table,
    values: Map<Key, Ty>,
    exchange: Map<Key, exchange::DeclarationKind>,
    aliases: Map<Key, Ty>,
    state_rows: Set<Key>,
    key_rows: Map<Key, (String, Span)>,
    active: Set<Key>,
    params: Map<Key, Ty>,
    flow: Flow,
    /// Whether the checker reads a test again to narrow what it tested.
    narrows: bool,
    /// The number of loops around the code being checked.
    loops: usize,
    /// What holds at every `continue` of the innermost loop.
    continues: Option<Known>,
    /// What holds at every `break` of the innermost loop or `switch`.
    breaks: Option<Known>,
    /// What held before a loop and not at the end of its rounds, by the
    /// position of the loop.
    dropped: Map<(String, u32), FactMap>,
    /// Comparisons in a loop that can only have one result. Checking the loop
    /// again removes those that depend on what a round does not keep.
    comparisons: Vec<Diagnostic>,
    /// The places that change a field, and whether each is a call of a function
    /// that can also assign captured variables.
    changes: Map<(String, u32), bool>,
    /// The parameters that hold the event of a handler.
    events: Set<Key>,
    // A request depends on the reads of its options and the branch that selects it.
    session_reads: usize,
    session_bindings: Set<Key>,
    session_guard: bool,
    /// The expression that stands as a child of an element, just before it is
    /// checked. A page can show another kind of value in each arm of it.
    place: Option<Span>,
    /// What the callback of each `map` that stands as a child returns. Each row
    /// shows it as a child too.
    placed_results: Set<(String, u32, u32)>,
    /// The left side of a logical expression that stands as a child, just before
    /// it is checked, and the operator.
    left_side: Option<(Span, &'a str)>,
    /// The spread arguments of calls, by the position of the list.
    spreads: Set<(String, u32)>,
    /// The reads of the first row of a group that has one (only the group of
    /// `NaN` may have none), by position.
    first_rows: Set<(String, u32)>,
    depth: usize,
    bodies: Vec<Span>,

    /// Whether the function being checked gives no value where it ends with a
    /// change.
    gives_no_change: bool,

    /// Whether nothing uses the result of the next function to check: a handler
    /// or a callback of `forEach`.
    result_unused: bool,
    for_each: Option<Span>,
    inline_reducer: Option<&'a FunctionBody<'a>>,
    functions: Vec<(Key, bool)>,
    /// The function declarations and arrow constants being checked, with the
    /// innermost last.
    defining: Vec<Key>,
}
pub(crate) fn check<'a>(
    sources: &Map<&'a str, Source<'a>>,
    exports: &Map<String, Exports>,
    analysis: &mut Analysis,
    budget: &mut Budget,
) -> std::result::Result<Facts<'a>, Vec<Diagnostic>> {
    let mut c = Checker {
        facts: Facts::default(),
        attributes: vec![],
        alias_attributes: Map::new(),
        file: String::new(),
        sources,
        exports,
        analysis,
        budget,
        table: table::language(),
        values: Map::new(),
        exchange: Map::new(),
        aliases: Map::new(),
        state_rows: Set::new(),
        key_rows: Map::new(),
        active: Set::new(),
        params: Map::new(),
        flow: Flow::default(),
        narrows: false,
        loops: 0,
        continues: None,
        breaks: None,
        dropped: Map::new(),
        comparisons: vec![],
        changes: Map::new(),
        events: Set::new(),
        session_reads: 0,
        session_bindings: Set::new(),
        session_guard: false,
        place: None,
        placed_results: Set::new(),
        left_side: None,
        spreads: Set::new(),
        first_rows: Set::new(),
        depth: 0,
        bodies: vec![],
        gives_no_change: false,
        result_unused: false,
        for_each: None,
        inline_reducer: None,
        functions: vec![],
        defining: vec![],
    };
    let mut errors = vec![];
    for (&file, s) in sources {
        c.file = file.into();
        if file.ends_with(".d.ts") {
            return Err(vec![c.bad(s.program.span, "bundle a source module")]);
        }
        for &(span, msg) in &s.forbidden {
            c.budget.charge(file, span.start as usize + 1)?;
            errors.push(c.bad(span, msg));
        }
        for r in &c.analysis[file].references {
            if r.called && r.export == "handler" && s.calls.get(&r.start).is_some_and(|n| *n == 0) {
                c.budget.charge(file, r.start as usize + 1)?;
                errors.push(c.bad(
                    Span::new(r.start, r.end),
                    &format!("write type arguments for {}", r.export),
                ));
            }
        }
        for o in s.origins.values().chain(exports[file].names.values()) {
            if let Origin::Author(n) = o
                && !c.table.exports.contains_key(n.as_str())
            {
                return Err(vec![
                    c.bad(s.program.span, &format!("no authoring export {n}")),
                ]);
            }
        }
    }
    if !errors.is_empty() {
        errors.sort_by(|a, b| (&a.file, a.line, a.column).cmp(&(&b.file, b.line, b.column)));
        return Err(errors);
    }
    for &file in sources.keys() {
        c.file = file.into();
        c.exchange_declarations()?;
    }
    for (&file, s) in sources {
        c.file = file.into();
        if let Some(id) = s.early_read {
            return Err(vec![
                c.error(id.span, &format!("declare `{}` before using it", id.name)),
            ]);
        }
        c.flow = Flow::default();
        for st in &s.program.body {
            c.statement(st, None, &mut vec![])?;
        }
    }
    // A helper can precede the state declaration that gives its key a row identity.
    for (key, (file, span)) in std::mem::take(&mut c.key_rows) {
        if !c.state_rows.contains(&key) {
            c.file = file;
            return Err(vec![c.error(span, COLLECTION_KEY_ERROR)]);
        }
    }
    Ok(c.facts)
}
/// The expressions that write a value in place. None are given for a value that
/// comes from somewhere else, such as a variable or a call.
type Written<'e, 'a> = Vec<&'e Expression<'a>>;

/// The expressions of which `e` gives one. `null` and `undefined` count too.
fn in_place<'e, 'a>(e: &'e Expression<'a>) -> Written<'e, 'a> {
    let mut found = vec![];
    let mut open = vec![e];
    while let Some(e) = open.pop() {
        match e.get_inner_expression() {
            Expression::ConditionalExpression(c) => open.extend([&c.consequent, &c.alternate]),
            e => found.push(e),
        }
    }
    found
}

/// The expressions that write one of two values in place.
fn both<'e, 'a>(mut some: Written<'e, 'a>, others: Written<'e, 'a>) -> Written<'e, 'a> {
    if some.is_empty() || others.is_empty() {
        return vec![];
    }
    some.extend(others);
    some
}

/// Whether `e` writes `null` or `undefined`.
fn writes_nothing(source: &Source, e: &Expression) -> bool {
    match e {
        Expression::NullLiteral(_) => true,
        Expression::Identifier(id) => {
            id.name == "undefined" && !source.refs.contains_key(&id.span.start)
        }
        _ => false,
    }
}

/// Whether each record that the expressions give is written there.
fn writes_record(source: &Source, written: &[&Expression]) -> bool {
    let mut values = written
        .iter()
        .filter(|e| !writes_nothing(source, e))
        .peekable();
    values.peek().is_some() && values.all(|e| matches!(e, Expression::ObjectExpression(_)))
}

/// What each of the expressions, which write records, writes for the field
/// `name`.
fn field_of<'e, 'a>(
    source: &Source,
    records: &[&'e Expression<'a>],
    name: &str,
) -> Written<'e, 'a> {
    let mut found = vec![];
    for &record in records.iter().filter(|e| !writes_nothing(source, e)) {
        let Expression::ObjectExpression(record) = record else {
            return vec![];
        };
        let last = record.properties.iter().rev().find(|p| match p {
            ObjectPropertyKind::ObjectProperty(p) => p.key.static_name().is_some_and(|n| n == name),
            ObjectPropertyKind::SpreadProperty(_) => true,
        });
        let Some(ObjectPropertyKind::ObjectProperty(property)) = last else {
            return vec![];
        };
        found.extend(in_place(&property.value));
    }
    found
}

/// What each of the expressions, which write lists, writes for the item at
/// `place`, or for all items.
fn items_of<'e, 'a>(
    source: &Source,
    lists: &[&'e Expression<'a>],
    place: Option<usize>,
) -> Written<'e, 'a> {
    let mut found = vec![];
    for &list in lists.iter().filter(|e| !writes_nothing(source, e)) {
        let Expression::ArrayExpression(list) = list else {
            return vec![];
        };
        let mut remaining: Vec<_> = list.elements.iter().rev().collect();
        let mut n = 0;
        while let Some(item) = remaining.pop() {
            if let ArrayExpressionElement::SpreadElement(spread) = item {
                let Expression::ArrayExpression(nested) = spread.argument.get_inner_expression()
                else {
                    return vec![];
                };
                remaining.extend(nested.elements.iter().rev());
                continue;
            }
            let Some(item) = item.as_expression() else {
                return vec![];
            };
            if place.is_none_or(|place| place == n) {
                found.extend(in_place(item));
            }
            n += 1;
        }
    }
    found
}

/// Whether `all` names a field, at any depth, that a value of type `some` could
/// have although `some` does not name it. TypeScript knows that a record lacks
/// the field if the record is written in place. One of the two types is
/// assignable to the other.
fn leaves_out(source: &Source, some: &Ty, all: &Ty, given: &[&Expression]) -> bool {
    let (some, all) = (some.present(), all.present());
    if some == all {
        return false;
    }
    match (&some, &all) {
        (T::Row(..), T::Row(..)) => false,
        (T::Array(some, _), T::Array(all, _)) => {
            leaves_out(source, some, all, &items_of(source, given, None))
        }
        (T::Tuple(some), T::Tuple(all)) => {
            let mut items = some.iter().zip(all.iter()).enumerate();
            items.any(|(n, (some, all))| {
                leaves_out(source, some, all, &items_of(source, given, Some(n)))
            })
        }
        (T::Record(some) | T::Row(_, some), T::Record(all) | T::Row(_, all)) => {
            let absent = writes_record(source, given);
            all.iter().any(|(name, field)| match some.get(name) {
                None => !absent,
                Some(own) if own.ty == field.ty => false,
                Some(own) => leaves_out(source, &own.ty, &field.ty, &field_of(source, given, name)),
            })
        }
        _ => false,
    }
}

/// Whether `joined` leaves out a field of `declared`, at any depth, that `value`
/// has.
fn loses(joined: &Ty, declared: &Ty, value: &Ty) -> bool {
    match (joined.present(), declared.present(), value.present()) {
        (T::Array(joined, _), T::Array(declared, _), T::Array(value, _)) => {
            loses(&joined, &declared, &value)
        }
        (T::Tuple(joined), T::Tuple(declared), T::Tuple(value)) => joined
            .iter()
            .zip(declared.iter().zip(value.iter()))
            .any(|(joined, (declared, value))| loses(joined, declared, value)),
        (joined, declared, value) => {
            let (Some(joined), Some(declared), Some(value)) =
                (joined.fields(), declared.fields(), value.fields())
            else {
                return false;
            };
            declared
                .iter()
                .any(|(name, field)| match (joined.get(name), value.get(name)) {
                    (None, Some(_)) => true,
                    (Some(joined), Some(value)) => loses(&joined.ty, &field.ty, &value.ty),
                    _ => false,
                })
        }
    }
}

impl<'a> Checker<'a, '_> {
    fn source(&self) -> &Source<'a> {
        &self.sources[self.file.as_str()]
    }
    fn bad(&self, s: Span, msg: &str) -> Diagnostic {
        self.source().error(&self.file, s, "Unresolved type", msg)
    }
    fn error(&self, s: Span, msg: &str) -> Diagnostic {
        self.source().error(&self.file, s, "Type error", msg)
    }
    fn step<V>(&mut self, f: impl FnOnce(&mut Self) -> Result<V>) -> Result<V> {
        self.budget.charge(&self.file, 1)?;
        if self.depth >= 128 {
            return Err(Diagnostic::error(
                &self.file,
                "D16",
                "Limit exceeded: type nesting",
            ));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }
    fn key(&self, id: &BindingIdentifier) -> Result<Key> {
        id.symbol_id
            .get()
            .map(|s| (self.file.clone(), s))
            .ok_or_else(|| self.bad(id.span, "missing declaration"))
    }
    fn symbol(&self, id: &IdentifierReference) -> Option<Key> {
        self.source().symbol(&self.file, id)
    }
    fn origin(&self, id: &IdentifierReference) -> Option<Origin> {
        self.origin_in(&self.file, id)
    }
    /// What the name `id` in the module `file` stands for.
    fn origin_in(&self, file: &str, id: &IdentifierReference) -> Option<Origin> {
        let source = &self.sources[file];
        let (file, s) = source.symbol(file, id)?;
        Some(
            source
                .origins
                .get(&s)
                .filter(|o| !matches!(o, Origin::Other) && !source.decls.contains_key(&s))
                .cloned()
                .unwrap_or(Origin::Local(file, s)),
        )
    }
    fn lookup(&self, file: &str, n: &str) -> Option<Origin> {
        if file == AUTHORING_MODULE {
            return self
                .table
                .exports
                .contains_key(n)
                .then(|| Origin::Author(n.into()));
        }
        let e = self.exports.get(file)?;
        e.names.get(n).cloned().or_else(|| {
            (e.author_star && self.table.exports.contains_key(n)).then(|| Origin::Author(n.into()))
        })
    }
    fn at<V>(&mut self, file: &str, f: impl FnOnce(&mut Self) -> Result<V>) -> Result<V> {
        let prior = std::mem::replace(&mut self.file, file.into());
        let result = self.step(f);
        self.file = prior;
        result
    }
    fn recursive(&self, key: &Key, s: Span) -> Result<()> {
        if let Some(i) = self.functions.iter().position(|(k, _)| k == key)
            && self.functions[i..].iter().any(|(_, written)| !written)
        {
            return Err(self.bad(
                s,
                "write an explicit return type for each recursive function",
            ));
        }
        Ok(())
    }
    // Bound structural comparisons even for a linear chain of aliases
    // whose expanded records double in size at every step.
    fn charge_type(&mut self, t: &Ty) -> Result<()> {
        self.step(|c| {
            match t {
                T::Record(fs) | T::Headers(fs) | T::Row(_, fs) => {
                    for (k, f) in fs.iter() {
                        c.budget.charge(&c.file, k.len())?;
                        c.charge_type(&f.ty)?;
                    }
                }
                T::Tuple(xs) | T::Union(xs) => {
                    for t in xs.iter() {
                        c.charge_type(t)?;
                    }
                }
                T::Function(ps, r, _) => {
                    for t in ps.iter() {
                        c.charge_type(t)?;
                    }
                    c.charge_type(r)?;
                }
                T::Handler(x, y) | T::Map(x, y) | T::Pattern(x, y) => {
                    c.charge_type(x)?;
                    c.charge_type(y)?;
                }
                T::Array(x, _)
                | T::Parameter(_, Some(x))
                | T::Optional(x)
                | T::Nullable(x)
                | T::Writable(x)
                | T::Available(x)
                | T::Vector(x)
                | T::Instance(x)
                | T::Verb(x)
                | T::AdmitsSender(x)
                | T::RequiresOwner(x)
                | T::Set(x)
                | T::Method(x, _) => c.charge_type(x)?,
                T::Literal(s) => c.budget.charge(&c.file, s.index_key().len())?,
                T::Numeric(s) => c.budget.charge(&c.file, s.len())?,
                _ => {}
            }
            Ok(())
        })
    }
    fn save(&mut self, span: Span, t: &Ty) -> Result<()> {
        self.charge_type(t)?;
        if let Some(m) = self.analysis.get_mut(&self.file) {
            let shape = t.shape();
            self.budget.charge(&self.file, shape.len())?;
            m.types.insert(span.start, shape);
        }
        Ok(())
    }
    /// Checks that `a` can stand where `b` is expected.
    fn require(&mut self, a: &Ty, b: &Ty, s: Span) -> Result<()> {
        if self.assignable(a, b)? {
            Ok(())
        } else {
            // Both can be absent, or only `b`, so that is not the reason.
            let (value, target) = match b {
                T::Optional(target) => (a.without_absence(), (**target).clone()),
                _ => (a.clone(), b.clone()),
            };
            let mut message = format!("{} is not assignable to {}", value.plan(), target.plan());
            if let (T::Array(x, from), T::Array(y, to)) = (a, b)
                && *to != Mode::Readonly
                && self.assignable(x, y)?
            {
                message = if *from == Mode::Readonly {
                    "A readonly array is not assignable to a mutable one. Copy it with \
                     `.slice()`, or declare the target `readonly`."
                        .into()
                } else {
                    format!(
                        "An array of {} is not assignable to a mutable array of {}, because \
                         both could then change the same elements. Write the wider type where \
                         the array is created, or declare the target `readonly`.",
                        x.plan(),
                        y.plan()
                    )
                };
            } else if let T::Optional(value) = a
                && a.present() != T::Opaque
                && self.assignable(value, b)?
            {
                message.push_str(&format!(". {ABSENT}"));
            } else if a.present() == T::Opaque {
                message = if b.present() == T::Opaque {
                    "This value of type `unknown` can be absent. Compare it with `undefined` first."
                } else {
                    UNKNOWN
                }
                .into();
            } else if b.present() == T::Opaque {
                message = "Only a value from parsed JSON can have the type `unknown`, as in \
                           `const page: { items: unknown[] } = JSON.parse(text)`. Write the type \
                           of this value."
                    .into();
            } else if a.admits_null() && !b.admits_null() {
                message = match (a, b) {
                    (T::Null, T::Optional(_)) => {
                        "This type allows an absent value and not `null`. Write `undefined`, or \
                         leave the field out."
                    }
                    (T::Null, _) => "This type does not allow `null`.",
                    _ => {
                        "The value can be `null`, and this type does not allow it. Check the \
                         value with `=== null` first. `??` replaces an absent value and keeps \
                         `null`."
                    }
                }
                .into();
            } else if let Some(reason) = self.unfit(a, b)? {
                message = reason;
            }
            Err(self.error(s, &message))
        }
    }
    /// Names a field for which an instance or a pattern does not fit the
    /// interface that `b` asks for.
    fn unfit(&mut self, a: &Ty, b: &Ty) -> Result<Option<String>> {
        let b = match b {
            T::Optional(b) => &**b,
            b => b,
        };
        let ((T::Instance(given), T::Instance(asked))
        | (T::Pattern(_, given), T::Pattern(_, asked))) = (a, b)
        else {
            return Ok(None);
        };
        if let (T::Pattern(takes, _), T::Pattern(passes, _)) = (a, b)
            && let Some(reason) = self.unfit_input(takes, passes)?
        {
            return Ok(Some(reason));
        }
        for (name, field) in asked.fields().into_iter().flatten() {
            let Some(found) = given.fields().and_then(|fields| fields.get(name)) else {
                if matches!(field.ty, T::Optional(_)) {
                    continue;
                }
                return Ok(Some(format!(
                    "The pattern gives no `{name}`, and this interface asks for it. Return it \
                     from the pattern, or make it optional in the interface."
                )));
            };
            if !self.assignable(&found.ty, &field.ty)? {
                return Ok(Some(format!(
                    "The pattern's `{name}` does not have the type that this interface asks \
                     for: {} is not assignable to {}.",
                    found.ty.plan(),
                    field.ty.plan()
                )));
            }
        }
        Ok(None)
    }
    /// Names an input that a pattern `takes` otherwise than its interface `passes`.
    fn unfit_input(&mut self, takes: &Ty, passes: &Ty) -> Result<Option<String>> {
        let (Some(takes), Some(passes)) = (takes.fields(), passes.fields()) else {
            return Ok(None);
        };
        if let Some(name) = passes.keys().find(|name| !takes.contains_key(*name)) {
            return Ok(Some(format!(
                "The interface passes `{name}`, and the pattern has no such input. Remove it from \
                 the interface, or do not bind it."
            )));
        }
        for (name, field) in takes {
            let needed = !field.default && !matches!(field.ty, T::Optional(_));
            let Some(given) = passes.get(name) else {
                if needed {
                    return Ok(Some(format!(
                        "The pattern needs `{name}`, and this interface does not pass it. Bind it \
                         with `.bind`, give it a default, or add it to the interface."
                    )));
                }
                continue;
            };
            if given.default && needed {
                return Ok(Some(format!(
                    "The pattern needs `{name}`, and this interface can leave it out. Give it a \
                     default in the pattern, or require it in the interface."
                )));
            }
            if !self.assignable(&given.ty, &field.ty)? {
                return Ok(Some(format!(
                    "The pattern's input `{name}` does not have the type that this interface \
                     passes: {} is not assignable to {}.",
                    given.ty.plan(),
                    field.ty.plan()
                )));
            }
        }
        Ok(None)
    }
    fn assignable(&mut self, a: &Ty, b: &Ty) -> Result<bool> {
        self.step(|c| {
            Ok(match (a, b) {
                (T::Undefined, T::Void | T::Optional(_))
                | (T::Null, T::Nullable(_))
                | (T::Literal(_) | T::Text, T::String)
                | (T::Numeric(_), T::Number)
                | (T::IntLiteral(_), T::Int)
                | (T::Boolean(_), T::Bool) => true,
                (T::Parameter(_, Some(bound)), _) => {
                    // Preserve T's identity in an optional or union target
                    // before checking what its bound guarantees.
                    let mut target = b;
                    while let T::Optional(t) | T::Nullable(t) | T::Available(t) = target {
                        target = t;
                    }
                    a == target
                        || matches!(target, T::Union(xs) if xs.contains(a))
                        || c.assignable(bound, b)?
                }
                (T::Available(x), T::Available(y))
                | (T::Optional(x), T::Optional(y))
                | (T::Nullable(x), T::Nullable(y)) => c.assignable(x, y)?,
                // The host sends the row itself, so a choice of types has no use.
                (T::Dropped, T::Nullable(_) | T::Union(_)) => false,
                (_, T::Optional(y) | T::Nullable(y) | T::Available(y)) => c.assignable(a, y)?,
                (T::Union(xs), _) => {
                    for x in xs.iter() {
                        if !c.assignable(x, b)? {
                            return Ok(false);
                        }
                    }
                    true
                }
                (T::Bool, T::Union(xs))
                    if xs.contains(&T::Boolean(true)) && xs.contains(&T::Boolean(false)) =>
                {
                    true
                }
                (_, T::Union(xs)) => {
                    for x in xs.iter() {
                        if c.assignable(a, x)? {
                            return Ok(true);
                        }
                    }
                    false
                }
                (T::Array(x, m), T::Array(y, n)) => {
                    if *n == Mode::Readonly {
                        c.assignable(x, y)?
                    } else {
                        *m != Mode::Readonly
                            && (*n != Mode::Collection || *m == Mode::Collection)
                            && x.same_element_type(y)
                    }
                }
                (T::Tuple(x), T::Tuple(y)) => {
                    if x.len() != y.len() {
                        return Ok(false);
                    }
                    for (x, y) in x.iter().zip(y.iter()) {
                        if !c.assignable(x, y)? {
                            return Ok(false);
                        }
                    }
                    true
                }
                (T::Pattern(input, output), T::Pattern(expected, minimum)) => {
                    let (Some(parameters), Some(arguments), Some(required)) =
                        (input.fields(), expected.fields(), minimum.fields())
                    else {
                        return Ok(false);
                    };
                    // Calls through the minimum must supply every required parameter
                    // and may never supply a parameter already removed by bind().
                    if arguments.keys().any(|key| !parameters.contains_key(key)) {
                        return Ok(false);
                    }
                    for (name, field) in parameters {
                        if let Some(arg) = arguments.get(name) {
                            if (arg.default
                                && !field.default
                                && !matches!(field.ty, T::Optional(_)))
                                || !c.assignable(&arg.ty, &field.ty)?
                            {
                                return Ok(false);
                            }
                        } else if !field.default && !matches!(field.ty, T::Optional(_)) {
                            return Ok(false);
                        }
                    }
                    c.assignable(output, &T::Record(required.clone().into()))?
                }
                (T::Instance(actual), T::Instance(required)) => {
                    let Some(fields) = required.fields() else {
                        return Ok(false);
                    };
                    c.assignable(actual, &T::Record(fields.clone().into()))?
                }
                (T::Verb(actual), T::Verb(required)) => c.assignable(required, actual)?,
                (T::Row(k, _), T::Ref(l)) | (T::Ref(k), T::Row(l, _)) => k == l,
                (T::Dropped, T::Row(..) | T::Ref(_)) => true,
                (T::Handler(event, state), T::Function(params, result, _)) => {
                    matches!(params.as_slice(), [input] if input.fields() == state.fields())
                        && matches!(&**result, T::Verb(e) if e==event)
                }
                (_, T::Record(fs)) => {
                    let Some(g) = a.fields() else {
                        return Ok(false);
                    };
                    for (name, f) in fs.iter() {
                        if let Some(v) = g.get(name) {
                            if !c.assignable(&v.ty, &f.ty)? {
                                return Ok(false);
                            }
                        } else if !matches!(f.ty, T::Optional(_)) {
                            return Ok(false);
                        }
                    }
                    true
                }
                (T::Function(p, r, _), T::Function(q, s, _)) => p == q && c.assignable(r, s)?,
                _ => a == b,
            })
        })
    }
    /// The type of an expression that gives the value of `left` or of `right`.
    /// One of two records can leave out optional fields of the other, or of the
    /// record that `expected` declares.
    fn one_of(
        &mut self,
        (left, a): (&Expression<'a>, Ty),
        (right, b): (&Expression<'a>, Ty),
        expected: Option<&Ty>,
        s: Span,
    ) -> Result<Ty> {
        let (wrote_a, wrote_b) = (in_place(left), in_place(right));
        let joined = self.join_values((a.clone(), &wrote_a), (b.clone(), &wrote_b), s);
        let Some(declared) = expected else {
            return joined;
        };
        // Without a declared type, a field that only one record has is lost.
        let reads_declared = match &joined {
            Ok(joined) => {
                matches!(joined, T::Record(_) | T::Array(..) | T::Tuple(_))
                    && [&a, &b].iter().any(|value| loses(joined, declared, value))
            }
            // Two records can differ in a field that the declared type allows
            // both to have, such as one that can be `null`.
            Err(_) => true,
        };
        if reads_declared && self.assignable(&a, declared)? && self.assignable(&b, declared)? {
            return Ok(match joined {
                Ok(_) => declared.present(),
                Err(_) => declared.clone(),
            });
        }
        joined
    }

    fn join(&mut self, a: Ty, b: Ty, s: Span) -> Result<Ty> {
        self.join_values((a, &[]), (b, &[]), s)
    }

    /// The type of a value that has the type `a` or `b`. Each comes with the
    /// expressions that write such a value in this place.
    fn join_values(
        &mut self,
        (a, wrote_a): (Ty, &[&Expression<'a>]),
        (b, wrote_b): (Ty, &[&Expression<'a>]),
        s: Span,
    ) -> Result<Ty> {
        // If one of two records can leave out optional fields of the other,
        // TypeScript takes the type with fewer fields. For a record that is
        // written here it knows that the fields are absent, and takes the other.
        let (x, y) = (a.present(), b.present());
        for (all, some, written) in [(&x, &y, wrote_b), (&y, &x, wrote_a)] {
            if let (T::Record(fields), T::Record(fewer)) = (all, some)
                && fields.len() > fewer.len()
                && self.assignable(some, all)?
                && self.assignable(all, some)?
            {
                let joined = if writes_record(self.source(), written) {
                    all
                } else {
                    some
                };
                let ty = match a.admits_null() || b.admits_null() {
                    true => T::Nullable(joined.clone().into()),
                    false => joined.clone(),
                };
                let absent = a != a.without_absence() || b != b.without_absence();
                return Ok(if absent { ty.optional() } else { ty });
            }
        }
        // TypeScript reads no field through the joined type that one of the two
        // leaves out.
        if self.assignable(&a, &b)? && !leaves_out(self.source(), &a, &b, wrote_a) {
            return Ok(b);
        }
        if self.assignable(&b, &a)? && !leaves_out(self.source(), &b, &a, wrote_b) {
            return Ok(a);
        }
        if a == T::Undefined {
            return Ok(b.optional());
        }
        if b == T::Undefined {
            return Ok(a.optional());
        }
        if a.wide() == b.wide() && !matches!(a, T::Literal(_)) {
            return Ok(a.wide());
        }
        // One side can be absent, and the other `null`.
        let (value, optional) = (
            a.present(),
            a != a.without_absence() || b != b.without_absence(),
        );
        let common = (value == b.present()).then(|| {
            let value = match a.admits_null() || b.admits_null() {
                true => T::Nullable(value.into()),
                false => value,
            };
            if optional { value.optional() } else { value }
        });
        self.union(vec![a, b], s)
            .or_else(|error| common.ok_or(error))
    }

    /// Whether a value of one of these types is never one of the other type.
    fn differ(&mut self, a: &Ty, b: &Ty) -> Result<bool> {
        let (a, b) = (a.present().wide(), b.present().wide());
        let text = |ty: &Ty| *ty == T::String || ty.string_enum();
        Ok(!(text(&a) && text(&b)) && !self.assignable(&a, &b)? && !self.assignable(&b, &a)?)
    }

    /// The type of `a ?? b` and of `a || b`, whose sides are `sides`. A page
    /// shows each side in a place of its own if the two are never the same kind
    /// of value.
    fn fallback(
        &mut self,
        child: bool,
        sides: [(&'a Expression<'a>, Ty); 2],
        expected: Option<&Ty>,
        s: Span,
    ) -> Result<Ty> {
        let [(_, a), (_, b)] = &sides;
        if child && !matches!(b, T::Null | T::Undefined) && self.differ(a, b)? {
            for (side, ty) in &sides {
                self.showable(side, ty)?;
            }
            return Ok(T::View);
        }
        self.choice(child, sides, expected, s)
    }

    /// The type of an expression that gives one of two values. They need no
    /// common type if a page shows one of them in the place of the other.
    fn choice(
        &mut self,
        child: bool,
        [(first, a), (second, b)]: [(&'a Expression<'a>, Ty); 2],
        declared: Option<&Ty>,
        s: Span,
    ) -> Result<Ty> {
        // Instances with different interfaces stand in different places, also
        // where a text field would tell their records apart.
        if child
            && declared.is_none()
            && a.shows_instance()
            && b.shows_instance()
            && self.differ(&a, &b)?
        {
            return Ok(T::View);
        }
        if !(child && (a.placed_list() || b.placed_list())) {
            match (
                self.one_of((first, a.clone()), (second, b.clone()), declared, s),
                declared,
            ) {
                // Two records can differ in a field that the declared type
                // allows both to have, such as one that can be `null`.
                (Err(_), Some(declared))
                    if self.assignable(&a, declared)? && self.assignable(&b, declared)? =>
                {
                    return Ok(declared.clone());
                }
                (Err(_), _) if a.placed() && b.placed() => return Ok(T::View),
                (Err(_), _) if [&a, &b].iter().all(|t| t.placed() || t.nullable_view()) => {
                    return Ok(T::Nullable(T::View.into()));
                }
                (Err(error), _) if !child => return Err(error),
                (Err(_), _) => {}
                (Ok(ty), _) => {
                    let partial = child && ty != T::View && ty.present() == T::View;
                    return Ok(if partial && !ty.nullable_view() {
                        T::View
                    } else {
                        ty
                    });
                }
            }
        }
        self.showable(first, &a)?;
        self.showable(second, &b)?;
        Ok(T::View)
    }
}
