//! Written types, instantiation, and the boundary between decoded and stored data.
use super::*;

/// Combining two declarations of the same field keeps an independent
/// gesture requirement from either declaration. All other details must match.
fn merge_field(fields: &mut Fields, name: String, mut field: Field) -> bool {
    if let Some(prior) = fields.get_mut(&name) {
        if prior == &field {
            return true;
        }
        for value in [&mut *prior, &mut field] {
            for (role, _) in &mut value.attributes {
                if role == "pairedContract" {
                    *role = "uiContract".into();
                }
            }
        }
        return prior == &field;
    }
    fields.insert(name, field);
    true
}

// LANG-9 orders the wrappers from the outside in. Policy types keep
// their relative order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Wrapper {
    Wish,
    Scope,
    Writable,
    Policy,
    Default,
}

fn wrapper(name: &str) -> Option<Wrapper> {
    Some(match name {
        "Wish" => Wrapper::Wish,
        "PerSpace" | "PerUser" | "PerSession" | "Presence" => Wrapper::Scope,
        "Writable" => Wrapper::Writable,
        "Confidential"
        | "Integrity"
        | "AddIntegrity"
        | "RequiresIntegrity"
        | "RequiresMemberIntegrity"
        | "MaxConfidentiality"
        | "WritePolicyAnyOf"
        | "WriteAuthorizedBy"
        | "Cfc"
        | "uiContract"
        | "ownerPrincipal"
        | "CommandByAction"
        | "TrustedActionWrite"
        | "TrustedActionWriteWithIntegrity"
        | "TrustedActionUiContract"
        | "Reclassified"
        | "ExactCopy"
        | "AuthoredByCurrentUser"
        | "AuthoredForCurrentUser"
        | "RepresentsCurrentUser" => Wrapper::Policy,
        "Default" => Wrapper::Default,
        _ => return None,
    })
}

// Cfc fields arrive in key order and nested wrappers in declaration
// order. Compare each adjacent writer and UI contract in the same order
// as TrustedActionWrite after expanding all aliases.
fn order_writer_contract(attributes: &mut [(String, Option<Ty>)]) {
    for i in 1..attributes.len() {
        if attributes[i - 1].0 == "uiContract" && attributes[i].0 == "WriteAuthorizedBy" {
            attributes.swap(i - 1, i);
        }
    }
}

impl Ty {
    pub(crate) fn policy_fields(&self) -> Option<&Fields> {
        let (T::Record(fields) | T::Row(_, fields)) = self else {
            return None;
        };
        fields
            .values()
            .all(|f| f.attributes.is_empty())
            .then_some(fields)
    }

    pub(crate) fn principal_claim(&self) -> Option<&str> {
        let fields = self.policy_fields()?;
        if fields.len() != 2 || fields.get("subject")?.ty != T::CurrentPrincipal {
            return None;
        }
        let T::Literal(kind) = &fields.get("kind")?.ty else {
            return None;
        };
        std::str::from_utf8(kind.index_key()).ok()
    }

    fn ui_contract(&self) -> bool {
        let Some(fields) = self.policy_fields() else {
            return false;
        };
        let get = |name: &str| fields.get(name).map(|f| &f.ty);
        let literal = |t: &Ty| matches!(t, T::Literal(name) if !name.index_key().is_empty());
        fields.len() == 4 + usize::from(self.gives_command())
            && matches!(get("helper"), Some(T::Literal(helper)) if helper.index_key() == b"UiAction")
            && get("action").is_some_and(literal)
            && get("trustedPattern").is_some_and(literal)
            && matches!(
                get("requiredEventIntegrity"),
                Some(T::Tuple(items)) if !items.is_empty() && items.iter().all(literal)
            )
    }
}

/// The part of a UI contract that says that the press gives a command.
const COMMAND: &str = "command";

impl Ty {
    /// Whether this is the UI contract of a `CommandByAction`.
    pub(crate) fn gives_command(&self) -> bool {
        let marker = self.policy_fields().and_then(|fields| fields.get(COMMAND));
        matches!(marker.map(|field| &field.ty), Some(T::Literal(value)) if value.index_key() == COMMAND.as_bytes())
    }
}

impl<'a> Checker<'a, '_> {
    pub(super) fn annotation(&mut self, t: &'a TSType<'a>) -> Result<Ty> {
        let ty = self.outer_annotation(t)?;
        self.data_type(ty, t.span())
    }

    fn data_type(&self, ty: Ty, span: Span) -> Result<Ty> {
        if matches!(ty, T::RequiresOwner(_)) {
            return Err(Diagnostic::at(
                &self.file,
                self.source().program.source_text,
                span.start as usize,
                "SHARE-23",
                "Use `RequiresOwner<T>` only as the outermost event type of a handler",
            ));
        }
        if matches!(ty, T::AdmitsSender(_)) {
            return Err(Diagnostic::at(
                &self.file,
                self.source().program.source_text,
                span.start as usize,
                "SHARE-22",
                "Use `AdmitsSender<T>` only as the outermost event type of a handler",
            ));
        }
        Ok(ty)
    }

    /// Preserves the event declaration through parentheses and type aliases.
    /// Nested annotations must each be valid data types on their own.
    pub(super) fn outer_annotation(&mut self, t: &'a TSType<'a>) -> Result<Ty> {
        use TSType::*;
        let s = t.span();
        self.step(|c| {
            Ok(match t {
                TSBooleanKeyword(_) => T::Bool,
                TSNumberKeyword(_) => T::Number,
                TSStringKeyword(_) => T::String,
                TSBigIntKeyword(_) => T::Int,
                TSUnknownKeyword(_) => T::Opaque,
                TSNullKeyword(_) => T::Null,
                TSUndefinedKeyword(_) => T::Undefined,
                TSVoidKeyword(_) => T::Void,
                TSParenthesizedType(p) => c.outer_annotation(&p.type_annotation)?,
                TSArrayType(a) => c.annotation(&a.element_type)?.array(),
                TSTypeOperatorType(op) if op.operator == TSTypeOperatorOperator::Readonly => {
                    match c.annotation(&op.type_annotation)? {
                        T::Array(t, _) => T::Array(t, Mode::Readonly),
                        t @ T::Tuple(_) => t,
                        _ => return Err(c.bad(s, "write readonly T[]")),
                    }
                }
                TSTupleType(t) => T::Tuple(Rc::new(
                    t.element_types
                        .iter()
                        .map(|e| {
                            c.type_argument(
                                e.as_ts_type()
                                    .ok_or_else(|| c.bad(s, "write a fixed tuple"))?,
                            )
                        })
                        .collect::<Result<_>>()?,
                )),
                TSLiteralType(l) => match &l.literal {
                    oxc_ast::ast::TSLiteral::StringLiteral(x) => T::Literal(literal(x)),
                    oxc_ast::ast::TSLiteral::NumericLiteral(x) => T::Numeric(x.value.to_string()),
                    oxc_ast::ast::TSLiteral::BooleanLiteral(x) => T::Boolean(x.value),
                    _ => return Err(c.bad(s, "write a scalar type")),
                },
                TSIntersectionType(i) => {
                    // Diagnose a union operand before following recursive aliases in other operands.
                    for operand in &i.types {
                        let mut inner = operand;
                        while let TSParenthesizedType(p) = inner {
                            inner = &p.type_annotation;
                        }
                        if matches!(inner, TSUnionType(_)) {
                            return Err(
                                c.bad(inner.span(), "intersection requires records or rows")
                            );
                        }
                    }
                    let mut fields = Fields::new();
                    for operand in &i.types {
                        let t = c.annotation(operand)?;
                        let (T::Record(fs) | T::Row(_, fs)) = &t else {
                            return Err(
                                c.bad(operand.span(), "intersection requires records or rows")
                            );
                        };
                        c.charge_type(&t)?;
                        for (name, field) in fs.iter() {
                            if !merge_field(&mut fields, name.clone(), field.clone()) {
                                return Err(c.bad(
                                    operand.span(),
                                    &format!("incompatible intersection field {name}"),
                                ));
                            }
                        }
                    }
                    T::Record(fields.into())
                }
                TSUnionType(u) => {
                    let ts = u
                        .types
                        .iter()
                        .map(|t| c.annotation(t))
                        .collect::<Result<_>>()?;
                    c.union(ts, s)?
                }
                TSTypeLiteral(t) => {
                    T::Record(c.properties(&t.members, Fields::new(), false)?.into())
                }
                TSIndexedAccessType(i) => {
                    let obj = c.annotation(&i.object_type)?;
                    let T::Literal(n) = c.annotation(&i.index_type)? else {
                        return Err(c.bad(s, "write a constant field name"));
                    };
                    let n = std::str::from_utf8(n.index_key())
                        .map_err(|_| c.bad(s, "expected a Unicode field name"))?;
                    if let Some(field) = obj.fields().and_then(|fields| fields.get(n)) {
                        c.budget.charge(&c.file, field.attributes.len())?;
                        c.attributes.extend_from_slice(&field.attributes);
                    }
                    c.member(obj, n, s)?
                }
                TSTypeQuery(q) => {
                    let TSTypeQueryExprName::IdentifierReference(id) = &q.expr_name else {
                        return Err(c.bad(s, "write typeof name"));
                    };
                    c.identifier(id)?
                }
                TSFunctionType(f) => {
                    let args = c.parameters(&f.params, &[])?;
                    let result = c.annotation(&f.return_type.type_annotation)?;
                    T::Function(args.into(), result.into(), Effect::PURE)
                }
                TSTypeReference(r) => {
                    let origin = c.type_name(&r.type_name);
                    if matches!(&origin, Some(Origin::Author(n)) if n == "PolicyOf") {
                        return c.policy_reference(r);
                    }
                    let wrapped =
                        matches!(&origin, Some(Origin::Author(n)) if wrapper(n).is_some());
                    let mut args = Vec::new();
                    for arg in r.type_arguments.iter().flat_map(|a| a.params.iter()) {
                        // A declaration describes the wrapper. Its own
                        // attributes never decorate the field's value.
                        let start = c.attributes.len();
                        let value = if args.len() == 1
                            && matches!(&origin, Some(Origin::Author(n)) if n == "WritePolicyAnyOf")
                        {
                            let TSTupleType(items) = arg else {
                                return Err(c.error(s, "expected a tuple of write policies"));
                            };
                            let mut writers = vec![];
                            for item in &items.element_types {
                                let ty = c.type_argument(
                                    item.as_ts_type()
                                        .ok_or_else(|| c.bad(s, "expected a write policy"))?,
                                )?;
                                order_writer_contract(&mut c.attributes[start..]);
                                let invalid =
                                    || c.error(s, "expected a single writer policy over unknown");
                                if ty != T::Opaque {
                                    return Err(invalid());
                                }
                                let writer = match &c.attributes[start..] {
                                    [
                                        (
                                            name,
                                            Some(writer @ (T::Writer(_) | T::ReviewedWriter(..))),
                                        ),
                                    ] if name == "WriteAuthorizedBy" => writer.clone(),
                                    [(name, Some(T::Writer(key))), (role, Some(contract))]
                                        if name == "WriteAuthorizedBy"
                                            && matches!(
                                                role.as_str(),
                                                "pairedContract" | "uiContract"
                                            ) =>
                                    {
                                        T::ReviewedWriter(key.clone(), contract.clone().into())
                                    }
                                    _ => return Err(invalid()),
                                };
                                writers.push(writer);
                                c.attributes.truncate(start);
                            }
                            if writers.is_empty() {
                                return Err(c.error(s, "expected at least one write policy"));
                            }
                            T::Tuple(writers.into())
                        } else if args.len() == 1
                            && matches!(&origin, Some(Origin::Author(n)) if n == "Cfc")
                            && let TSTypeLiteral(meta) = arg
                        {
                            T::Record(c.properties(&meta.members, Fields::new(), true)?.into())
                        } else {
                            c.type_argument(arg)?
                        };
                        if wrapped && !args.is_empty() && c.attributes.len() != start {
                            return Err(c.error(
                                arg.span(),
                                "write a literal, policy tuple, or handler declaration here",
                            ));
                        }
                        args.push(value);
                    }
                    if let Some(o) = origin {
                        c.named(o, &args, s)?
                    } else if let TSTypeName::QualifiedName(q) = &r.type_name
                        && let TSTypeName::IdentifierReference(id) = &q.left
                        && id.name == "Temporal"
                        && c.symbol(id).is_none()
                        && args.is_empty()
                    {
                        let name = q.right.name.as_str();
                        T::Temporal(
                            Temporal::named(name)
                                .ok_or_else(|| c.error(s, &temporal::missing(name)))?,
                        )
                    } else if let TSTypeName::IdentifierReference(id) = &r.type_name {
                        c.intrinsic(id.name.as_str(), &args, s)?
                    } else {
                        return Err(c.bad(s, "unresolved qualified type"));
                    }
                }
                TSObjectKeyword(_) => {
                    return Err(c.bad(
                        s,
                        "object is outside LANG-100, write a record type or JSX.Element",
                    ));
                }
                TSAnyKeyword(_)
                | TSIntrinsicKeyword(_)
                | TSNeverKeyword(_)
                | TSSymbolKeyword(_)
                | TSConditionalType(_)
                | TSConstructorType(_)
                | TSImportType(_)
                | TSInferType(_)
                | TSMappedType(_)
                | TSNamedTupleMember(_)
                | TSTemplateLiteralType(_)
                | TSThisType(_)
                | TSTypeOperatorType(_)
                | TSTypePredicate(_)
                | JSDocNullableType(_)
                | JSDocNonNullableType(_)
                | JSDocUnknownType(_) => {
                    return Err(c.bad(s, "write a scalar, record or array type"));
                }
            })
        })
    }
    pub(super) fn type_name(&self, n: &TSTypeName) -> Option<Origin> {
        match n {
            TSTypeName::IdentifierReference(id) => self.origin(id),
            TSTypeName::QualifiedName(q) => match self.type_name(&q.left)? {
                Origin::Namespace(f) => self.lookup(&f, q.right.name.as_str()),
                Origin::Author(a) if a == "JSX" && q.right.name == "Element" => {
                    Some(Origin::Author("JSX.Element".into()))
                }
                _ => None,
            },
            TSTypeName::ThisExpression(_) => None,
        }
    }
    // A writer can mention the row being declared in its own signature.
    // Keep its binding through generic policy aliases without checking the
    // handler body recursively.
    fn type_argument(&mut self, arg: &'a TSType<'a>) -> Result<Ty> {
        if let TSType::TSTypeQuery(q) = arg
            && let TSTypeQueryExprName::IdentifierReference(id) = &q.expr_name
            && let Some(Origin::Local(file, symbol)) = self.origin(id)
            && let Some(AstKind::VariableDeclarator(v)) =
                self.sources[file.as_str()].decls.get(&symbol)
            && let Some(Expression::CallExpression(call)) = &v.init
            && self.analysis[&file]
                .references
                .iter()
                .any(|r| r.start == call.callee.span().start && r.export == "handler" && r.called)
        {
            return Ok(T::Writer((file, symbol)));
        }
        self.annotation(arg)
    }

    pub(super) fn arguments(
        &mut self,
        params: Option<&'a TSTypeParameterInstantiation<'a>>,
    ) -> Result<Vec<Ty>> {
        params
            .into_iter()
            .flat_map(|p| p.params.iter())
            .map(|t| self.annotation(t))
            .collect()
    }
    // Recover the spelling behind a named field or a non-generic alias
    // when the suggested edit needs to move a wrapper across that name.
    fn field_spelling(&self, t: &'a TSType<'a>) -> Option<(String, &'a TSType<'a>)> {
        let (reference, key) = match t {
            TSType::TSTypeReference(r) if r.type_arguments.is_none() => (r, None),
            TSType::TSIndexedAccessType(i) => {
                let TSType::TSTypeReference(r) = &i.object_type else {
                    return None;
                };
                let TSType::TSLiteralType(l) = &i.index_type else {
                    return None;
                };
                let TSLiteral::StringLiteral(key) = &l.literal else {
                    return None;
                };
                (r, Some(literal(key)))
            }
            _ => return None,
        };
        let Origin::Local(file, id) = self.type_name(&reference.type_name)? else {
            return None;
        };
        let decl = self.sources[file.as_str()].decls.get(&id).copied()?;
        let ty = match (decl, key) {
            (AstKind::TSTypeAliasDeclaration(a), None) => &a.type_annotation,
            (AstKind::TSInterfaceDeclaration(i), Some(name)) => {
                i.body.body.iter().find_map(|p| {
                    let TSSignature::TSPropertySignature(p) = p else {
                        return None;
                    };
                    if p.key.static_name()?.as_bytes() != name.index_key() {
                        return None;
                    }
                    Some(&p.type_annotation.as_ref()?.type_annotation)
                })?
            }
            _ => return None,
        };
        Some((file, ty))
    }

    fn check_wrapper_order(
        &mut self,
        written: &'a TSType<'a>,
        attributes: &[(String, Option<Ty>)],
    ) -> Result<()> {
        // Attributes accumulate inside out, including those from aliases.
        let mut seen = Set::new();
        let mut ranks = Vec::new();
        for rank in attributes
            .iter()
            .rev()
            .filter_map(|(name, _)| wrapper(name))
        {
            if rank != Wrapper::Policy && !seen.insert(rank) {
                return Err(self.error(
                    written.span(),
                    "a field has at most one wish, scope, `Writable`, and default",
                ));
            }
            ranks.push(rank);
        }
        if ranks.is_sorted() {
            return Ok(());
        }
        let mut file = self.file.clone();
        let mut inner = written;
        let mut layers = Vec::new();
        let text =
            |file: &str, span: Span| span.source_text(self.sources[file].program.source_text);
        let mut expanded = Set::new();
        while let Some(&rank) = ranks.get(layers.len()) {
            if !expanded.insert((file.clone(), inner.span().start, inner.span().end)) {
                break;
            }
            while let TSType::TSParenthesizedType(p) = inner {
                inner = &p.type_annotation;
            }
            if let Some((module, ty)) = self.at(&file, |c| Ok(c.field_spelling(inner)))? {
                file = module;
                inner = ty;
                continue;
            }
            let TSType::TSTypeReference(r) = inner else {
                break;
            };
            let Some(args) = &r.type_arguments else { break };
            let Some((value, extra)) = args.params.split_first() else {
                break;
            };
            let mut suffix = String::new();
            for arg in extra {
                suffix.push_str(", ");
                suffix.push_str(text(&file, arg.span()));
            }
            layers.push((rank, text(&file, r.type_name.span()), suffix));
            inner = value;
        }
        layers.sort_by_key(|(rank, ..)| *rank);
        let mut fix = text(&file, inner.span()).to_owned();
        for (_, name, suffix) in layers.into_iter().rev() {
            fix = format!("{name}<{fix}{suffix}>");
        }
        let order = "field wrappers follow `Wish`, scope, `Writable`, policies, and `Default`";
        Err(self.error(written.span(), &format!("{order}. Write `{fix}`")))
    }

    fn properties(
        &mut self,
        props: &'a [TSSignature<'a>],
        mut fields: Fields,
        policy_metadata: bool,
    ) -> Result<Fields> {
        let mut declared = Set::new();
        for prop in props {
            let TSSignature::TSPropertySignature(p) = prop else {
                return Err(self.bad(prop.span(), "write a named field"));
            };
            let name = self.property_key(&p.key)?;
            if name.starts_with("[UI.") {
                return Err(self.error(
                    p.span,
                    "write a named presentation only on a pattern result",
                ));
            }
            if !declared.insert(name.clone()) {
                return Err(self.error(p.span, &format!("duplicate field `{name}`")));
            }
            if name == "[TITLE]" {
                return Err(self.error(p.span, "write [TITLE] only in a pattern result"));
            }
            let a = p
                .type_annotation
                .as_ref()
                .ok_or_else(|| self.bad(p.span, "write the field type"))?;
            let written = &a.type_annotation;
            let outer = std::mem::take(&mut self.attributes);
            let mut ty = if policy_metadata && name == "writeAuthorizedBy" {
                self.type_argument(written)?
            } else {
                self.annotation(written)?
            };
            let mut attributes = std::mem::replace(&mut self.attributes, outer);
            self.check_wrapper_order(written, &attributes)?;
            attributes.retain(|(n, _)| n != "Writable");
            order_writer_contract(&mut attributes);
            let default = attributes.iter().any(|(n, _)| n == "Default");
            if attributes.iter().any(|(n, _)| n == "Presence") {
                let mut pending = vec![&ty];
                while let Some(t) = pending.pop() {
                    self.budget.charge(&self.file, 1)?;
                    match t {
                        T::Optional(t) => pending.push(t),
                        T::Record(fields) | T::Row(_, fields) => {
                            pending.extend(fields.values().map(|f| &f.ty))
                        }
                        T::Union(cases) => pending.extend(cases.iter()),
                        T::Ref(_)
                        | T::Number
                        | T::String
                        | T::Bool
                        | T::Int
                        | T::IntLiteral(_)
                        | T::Principal
                        | T::Bytes
                        | T::Literal(_)
                        | T::Numeric(_)
                        | T::Boolean(_)
                        | T::Temporal(_)
                        | T::Undefined => {}
                        _ => {
                            return Err(Diagnostic::at(
                                &self.file,
                                self.source().program.source_text,
                                p.span.start as usize,
                                "PLAN-80",
                                "Presence requires a scalar, a literal union or a record of those values, without `null`",
                            ));
                        }
                    }
                }
                if attributes.iter().any(|(n, t)| {
                    n == "WriteAuthorizedBy"
                        || matches!(n.as_str(), "uiContract" | "pairedContract")
                        || matches!(t, Some(T::Writer(_) | T::ReviewedWriter(..)))
                }) {
                    return Err(Diagnostic::at(
                        &self.file,
                        self.source().program.source_text,
                        p.span.start as usize,
                        "PLAN-80",
                        "Presence cannot require a handler",
                    ));
                }
                ty = ty.optional();
            }
            if p.optional {
                ty = ty.optional()
            }
            let field = Field {
                ty,
                attributes,
                readonly: p.readonly,
                default,
            };
            if !merge_field(&mut fields, name.clone(), field) {
                let message = format!("keep the inherited type and wrappers of `{name}` unchanged");
                return Err(self.error(p.span, &message));
            }
        }
        Ok(fields)
    }
    pub(super) fn property_key(&mut self, k: &'a PropertyKey<'a>) -> Result<String> {
        if let Some(n) = k.static_name() {
            return Ok(n.into_owned());
        }
        if let PropertyKey::StaticMemberExpression(member) = k
            && !member.optional
            && let Expression::Identifier(id) = member.object.get_inner_expression()
            && matches!(self.origin(id), Some(Origin::Author(n)) if n == "UI")
            && matches!(self.identifier(id)?, T::Author(_))
        {
            let target =
                commonfabric_core_ir::plan::UiTarget::member(member.property.name.as_str())
                    .ok_or_else(|| self.bad(k.span(), "unknown UI target"))?;
            let name = target.name().to_owned();
            self.facts
                .presentations
                .insert((self.file.clone(), k.span().start), target);
            return Ok(name);
        }
        if let PropertyKey::Identifier(id) = k
            && matches!(self.origin(id), Some(Origin::Author(_)))
            && let T::Author(n) = self.identifier(id)?
            && matches!(n.as_str(), "UI" | "TITLE")
        {
            return Ok(format!("[{n}]"));
        }
        Err(self.bad(k.span(), "write a constant property name"))
    }
    pub(super) fn union(&mut self, ts: Vec<Ty>, s: Span) -> Result<Ty> {
        let mut optional = false;
        let mut null = false;
        let mut items = vec![];
        let mut pending = ts;
        pending.reverse();
        while let Some(t) = pending.pop() {
            match t {
                T::Undefined => optional = true,
                T::Null => null = true,
                T::Optional(t) => {
                    optional = true;
                    pending.push((*t).clone())
                }
                T::Nullable(t) => {
                    null = true;
                    pending.push((*t).clone())
                }
                T::Union(xs) => {
                    self.budget.charge(&self.file, xs.len())?;
                    items.extend(xs.iter().cloned())
                }
                _ => items.push(t),
            }
        }
        if items.contains(&T::Opaque) {
            // Every value of parsed JSON has this type, also `null`.
            if null || items.iter().any(|item| *item != T::Opaque) {
                return Err(self.error(
                    s,
                    "`unknown` covers every value of parsed JSON, also `null`. Write it alone, \
                     and do not mix such values with others in a list or a choice.",
                ));
            }
            items.truncate(1);
        }
        let mut t = if items.len() == 1 {
            items.remove(0)
        } else if items.is_empty() {
            let empty = if null { T::Null } else { T::Undefined };
            return Ok(if null && optional {
                empty.optional()
            } else {
                empty
            });
        } else {
            if !items.iter().all(|item| item.upper_bound().printable()) {
                let Some(fields) = items[0].fields() else {
                    return Err(self.bad(s, "write a string enum or tagged record union"));
                };
                let mut tag = None;
                for k in fields.keys() {
                    self.budget.charge(&self.file, items.len())?;
                    let mut tags = Set::new();
                    if items.iter().all(|x| {
                        let field = x.fields().and_then(|f| f.get(k));
                        match field.map(|f| &f.ty) {
                            Some(T::Literal(l)) => tags.insert(l),
                            Some(T::Union(variants)) => variants
                                .iter()
                                .all(|v| matches!(v,T::Literal(l) if tags.insert(l))),
                            _ => false,
                        }
                    }) {
                        tag = Some(k.clone());
                        break;
                    }
                }
                let Some(tag) = tag else {
                    return Err(self.bad(s, "give each record a distinct literal tag"));
                };
                // Each literal has a distinct case in the plan. Split here so
                // narrowing, construction and switch dispatch use the same cases.
                let mut cases = Vec::new();
                for item in items {
                    if let T::Record(fields) = &item
                        && let T::Union(tags) = &fields[&tag].ty
                    {
                        for literal in tags.iter() {
                            self.charge_type(&item)?;
                            let mut fields = (**fields).clone();
                            fields.get_mut(&tag).unwrap().ty = literal.clone();
                            cases.push(T::Record(fields.into()));
                        }
                    } else {
                        cases.push(item);
                    }
                }
                items = cases;
            }
            T::Union(items.into())
        };
        if null {
            t = T::Nullable(t.into())
        }
        if optional {
            t = t.optional()
        }
        Ok(t)
    }
    fn intrinsic(&mut self, n: &str, args: &[Ty], s: Span) -> Result<Ty> {
        Ok(match (n, args) {
            ("Uint8Array" | "Bytes", []) => T::Bytes,
            ("Array", [t]) => t.clone().array(),
            ("Map", [k, v]) => {
                self.checked_collection(T::Map(k.clone().into(), v.clone().into()), s)?
            }
            ("Set", [t]) => self.checked_collection(T::Set(t.clone().into()), s)?,
            ("Partial" | "Required" | "Readonly", [t]) | ("Pick" | "Omit", [t, _]) => {
                let mut fs = t
                    .fields()
                    .ok_or_else(|| self.bad(s, "apply a utility to a record"))?
                    .clone();
                if let Some(keys) = args.get(1) {
                    let keys = match keys {
                        T::Union(xs) => xs.as_slice(),
                        _ => std::slice::from_ref(keys),
                    };
                    let mut names = Set::new();
                    for key in keys {
                        let T::Literal(k) = key else {
                            return Err(self.bad(s, "write literal keys"));
                        };
                        let k = std::str::from_utf8(k.index_key())
                            .map_err(|_| self.bad(s, "expected a Unicode field name"))?;
                        if n == "Pick" && !fs.contains_key(k) {
                            return Err(self.error(s, "unknown Pick key"));
                        }
                        names.insert(k);
                    }
                    fs.retain(|k, _| names.contains(k.as_str()) == (n == "Pick"));
                }
                for f in fs.values_mut() {
                    match n {
                        "Readonly" => f.readonly = true,
                        "Partial" => f.ty = f.ty.clone().optional(),
                        "Required" => {
                            if let T::Optional(t) = &f.ty {
                                f.ty = (**t).clone()
                            }
                        }
                        _ => {}
                    }
                }
                T::Record(fs.into())
            }
            _ => return Err(self.bad(s, &format!("unsupported type {n}; write a concrete type"))),
        })
    }
    fn ui_requirement(action: &Ty, surface: &Ty, evidence: Ty) -> Ty {
        T::record([
            ("helper", T::Literal("UiAction".into())),
            ("action", action.clone()),
            ("trustedPattern", surface.clone()),
            ("requiredEventIntegrity", evidence),
        ])
    }

    /// The contract of a writer wrapper. The evidence is the name of the surface
    /// if the wrapper names none.
    fn action_requirement(wrapper: &str, action: &Ty, surface: &Ty, evidence: Option<&Ty>) -> Ty {
        let own = || T::Tuple(Rc::new(vec![surface.clone()]));
        let evidence = evidence.cloned().unwrap_or_else(own);
        let mut contract = Self::ui_requirement(action, surface, evidence);
        if wrapper == "CommandByAction"
            && let T::Record(fields) = &mut contract
        {
            Rc::make_mut(fields).insert(COMMAND.into(), Field::new(T::Literal(COMMAND.into())));
        }
        contract
    }

    fn trusted_contract(
        &mut self,
        action: &Ty,
        surface: &Ty,
        evidence: Ty,
        span: Span,
    ) -> Result<()> {
        let contract = Self::ui_requirement(action, surface, evidence);
        self.policy_metadata(&T::record([("uiContract", contract)]), span)
    }

    /// Resolves policy aliases before handler and state declarations are compared.
    fn policy_metadata(&mut self, meta: &Ty, span: Span) -> Result<()> {
        let fail = |message: &str| {
            Diagnostic::at(
                &self.file,
                self.source().program.source_text,
                span.start as usize,
                "PLAN-50",
                message,
            )
        };
        let Some(fields) = meta.policy_fields().filter(|fields| !fields.is_empty()) else {
            return Err(fail(
                "Cfc requires a nonempty record of policy declarations",
            ));
        };
        let mut attributes = Vec::new();
        for (key, field) in fields {
            let role = match key.as_str() {
                "confidentiality" => "Confidential",
                "maxConfidentiality" => "MaxConfidentiality",
                "requiredIntegrity" | "integrity" => "RequiresIntegrity",
                "writeAuthorizedBy" => "WriteAuthorizedBy",
                "ownerPrincipal"
                    if field.ty == T::CurrentPrincipal
                        || matches!(&field.ty,T::Literal(s) if !s.index_key().is_empty()) =>
                {
                    "ownerPrincipal"
                }
                "uiContract" if field.ty.ui_contract() => "uiContract",
                "addIntegrity" => {
                    let items = match &field.ty {
                        T::Tuple(items) => items.as_slice(),
                        value => std::slice::from_ref(value),
                    };
                    if items.is_empty() {
                        return Err(fail("AddIntegrity requires at least one claim"));
                    }
                    let mut tags = Vec::new();
                    for item in items {
                        let wrapper = match item.principal_claim() {
                            Some("authored-by") => "AuthoredByCurrentUser",
                            Some("authored-for") => "AuthoredForCurrentUser",
                            Some("represents-principal") => "RepresentsCurrentUser",
                            _ => {
                                tags.push(item.clone());
                                continue;
                            }
                        };
                        attributes.push((wrapper.into(), None));
                    }
                    if !tags.is_empty() {
                        attributes.push(("AddIntegrity".into(), Some(T::Tuple(Rc::new(tags)))));
                    }
                    continue;
                }
                _ => {
                    return Err(fail(&format!(
                        "invalid or unsupported Cfc declaration `{key}`"
                    )));
                }
            };
            attributes.push((role.into(), Some(field.ty.clone())));
        }
        self.budget.charge(&self.file, attributes.len())?;
        self.attributes.extend(attributes);
        Ok(())
    }

    pub(super) fn named(&mut self, o: Origin, args: &[Ty], s: Span) -> Result<Ty> {
        match o {
            Origin::Local(file, id) => self.at(&file, |c| c.expand(id, args, s)),
            Origin::Author(n) => Ok(match (n.as_str(), args) {
                ("JSX.Element", []) => T::View,
                ("AdmitsSender", [event]) => T::AdmitsSender(event.clone().into()),
                ("RequiresOwner", [event]) => T::RequiresOwner(event.clone().into()),
                ("UserRole", [T::Literal(input)]) => T::record([
                    (
                        "type",
                        T::Literal("https://commonfabric.org/cfc/atom/User".into()),
                    ),
                    ("subject", T::record([("input", T::Literal(input.clone()))])),
                ]),
                ("AnyOf", [T::Tuple(items)]) if !items.is_empty() => T::AnyOf(items.clone()),
                ("CurrentPrincipal", []) => T::CurrentPrincipal,

                ("Access", []) => T::access(),
                ("Principal", []) => T::Principal,
                ("Profile", []) => {
                    T::record([("principal", T::Principal), ("displayName", T::String)])
                }
                ("BlobRef", []) => T::Blob,
                ("Statement", []) => {
                    let mut f = Field::new(T::Principal);
                    f.readonly = true;
                    f.default = true;
                    T::Record(Rc::new(Map::from([("issuer".into(), f)])))
                }
                ("HandlerContext", []) => T::record([
                    ("issuer", T::Principal),
                    ("sessionKey", T::Principal),
                    ("time", T::Number),
                    ("utcDay", T::Number),
                    (
                        "random",
                        T::Function(vec![].into(), T::Number.into(), Effect::PURE),
                    ),
                ]),
                ("PatternOptions", []) => {
                    let mut f = Field::new(T::Literal("never-relax".into()));
                    f.readonly = true;
                    T::Record(Rc::new(Map::from([("runtimeUpdates".into(), f)])))
                }
                ("PatternContext", []) => T::record([
                    ("viewer", T::Principal),
                    ("utcDay", T::Number),
                    ("time", T::Author("time".into())),
                ]),
                (
                    "PerUser"
                    | "PerSpace"
                    | "PerSession"
                    | "Presence"
                    | "AllowListingSkip"
                    | "Kept"
                    | "AuthoredByCurrentUser"
                    | "AuthoredForCurrentUser"
                    | "RepresentsCurrentUser",
                    [t],
                )
                | (
                    "Confidential" | "RequiresIntegrity" | "MaxConfidentiality"
                    | "WriteAuthorizedBy" | "Reclassified" | "ExactCopy",
                    [t, _],
                ) => {
                    self.attributes.push((n.clone(), args.get(1).cloned()));
                    t.clone()
                }
                ("RequiresMemberIntegrity", [t, T::Literal(_), T::Literal(_), _]) => {
                    self.attributes
                        .push((n.clone(), Some(T::Tuple(args[1..].to_vec().into()))));
                    t.clone()
                }
                ("Cfc", [t, meta]) => {
                    self.policy_metadata(meta, s)?;
                    t.clone()
                }
                ("Integrity", [t, claims]) => {
                    self.attributes
                        .push(("RequiresIntegrity".into(), Some(claims.clone())));
                    t.clone()
                }
                ("AddIntegrity", [t, claims]) => {
                    self.policy_metadata(&T::record([("addIntegrity", claims.clone())]), s)?;
                    t.clone()
                }
                (
                    "TrustedActionWrite",
                    [t @ T::Array(element, _), T::Writer(key), action, surface],
                )
                | (
                    "TrustedActionWriteWithIntegrity" | "CommandByAction",
                    [t @ T::Array(element, _), T::Writer(key), action, surface, _],
                )
                | (
                    "CommandByAction",
                    [t @ T::Array(element, _), T::Writer(key), action, surface],
                ) if !matches!(element.as_ref(), T::Instance(_)) && element.fields().is_some() => {
                    // Collection membership is checked at each write. It has no
                    // singleton column on which to install a field condition.
                    let contract = Self::action_requirement(&n, action, surface, args.get(4));
                    if !contract.ui_contract() {
                        return Err(self.error(s, "expected literal action and surface names"));
                    }
                    self.attributes.push((
                        "WriteAuthorizedBy".into(),
                        Some(T::ReviewedWriter(key.clone(), contract.into())),
                    ));
                    t.clone()
                }
                ("WritePolicyAnyOf", [t, writers @ T::Tuple(_)]) => {
                    self.attributes
                        .push(("WriteAuthorizedBy".into(), Some(writers.clone())));
                    t.clone()
                }
                // Generic aliases are checked with an open writer parameter.
                // Lowering each use still requires the concrete handler.
                (
                    "TrustedActionWrite",
                    [
                        t,
                        writer @ (T::Writer(_) | T::Parameter(..)),
                        action,
                        surface,
                    ],
                )
                | (
                    "CommandByAction",
                    [
                        t,
                        writer @ (T::Writer(_) | T::Parameter(..)),
                        action,
                        surface,
                    ],
                )
                | (
                    "TrustedActionWriteWithIntegrity" | "CommandByAction",
                    [
                        t,
                        writer @ (T::Writer(_) | T::Parameter(..)),
                        action,
                        surface,
                        _,
                    ],
                ) => {
                    let contract = Self::action_requirement(&n, action, surface, args.get(4));
                    if !contract.ui_contract() {
                        return Err(self.error(s, "expected literal action and surface names"));
                    }
                    self.attributes
                        .push(("WriteAuthorizedBy".into(), Some(writer.clone())));
                    // Preserve the distinction between a writer's own pair
                    // and an independently declared field condition.
                    self.attributes
                        .push(("pairedContract".into(), Some(contract)));
                    t.clone()
                }
                ("TrustedActionUiContract", [t, action, surface]) => {
                    self.trusted_contract(
                        action,
                        surface,
                        T::Tuple(Rc::new(vec![surface.clone()])),
                        s,
                    )?;
                    t.clone()
                }
                ("TrustedActionUiContract", [t, action, surface, evidence]) => {
                    self.trusted_contract(action, surface, evidence.clone(), s)?;
                    t.clone()
                }
                ("Wish", [t, T::Literal(from), T::Literal(name)])
                    if [stringify!(space).as_bytes(), stringify!(home).as_bytes()]
                        .contains(&from.index_key()) =>
                {
                    self.attributes.push((
                        "Wish".into(),
                        Some(T::Tuple(Rc::new(vec![
                            T::Literal(from.clone()),
                            T::Literal(name.clone()),
                        ]))),
                    ));
                    t.clone()
                }
                ("Wish", _) => {
                    return Err(self.error(s, "Wish requires a literal source and export name"));
                }
                ("Text", []) => T::Text,
                ("Anchor", []) => T::record([("offset", T::Number)]),
                ("TextChange", []) => T::text_change(),
                ("TextRange", []) => T::record([("from", T::Number), ("to", T::Number)]),
                ("FieldAnchors", []) => T::Map(T::String.into(), T::Number.into()),
                ("Default", [t, d]) => {
                    self.attributes.push((n.clone(), Some(d.clone())));
                    if let (T::Array(element, _), T::Tuple(rows)) = (t, d) {
                        for row in rows.iter() {
                            let (Some(expected), T::Record(actual)) = (element.fields(), row)
                            else {
                                return Err(self.error(
                                    s,
                                    "write a tuple of literal records for a collection default",
                                ));
                            };
                            for (name, field) in actual.iter() {
                                let Some(column) = expected.get(name) else {
                                    return Err(self.error(
                                        s,
                                        &format!("unknown collection default field {name}"),
                                    ));
                                };
                                if !field.attributes.is_empty()
                                    || !matches!(
                                        field.ty,
                                        T::Literal(_) | T::Numeric(_) | T::Boolean(_) | T::Null
                                    )
                                {
                                    return Err(
                                        self.error(s, "collection defaults require literal fields")
                                    );
                                }
                                if matches!(column.ty.present(), T::Text) {
                                    return Err(self.error(
                                        s,
                                        &format!(
                                            "collection defaults require plain scalar columns. Use string for {name}"
                                        ),
                                    ));
                                }
                                self.require(&field.ty, &column.ty, s)?;
                            }
                            for (name, column) in expected {
                                if !matches!(column.ty, T::Optional(_))
                                    && !actual.contains_key(name)
                                {
                                    return Err(self.error(
                                        s,
                                        &format!("missing collection default field {name}"),
                                    ));
                                }
                            }
                        }
                    } else {
                        if !matches!(d, T::Literal(_) | T::Numeric(_) | T::Boolean(_) | T::Null) {
                            return Err(self.error(s, "write a literal default or `[]`"));
                        }
                        let value = if let T::Writable(inner) = t { inner } else { t };
                        self.require(d, if value == &T::Text { &T::String } else { value }, s)?
                    }
                    t.clone()
                }
                ("Writable", [t]) => {
                    self.attributes.push((n.clone(), None));
                    T::Writable(t.clone().into())
                }
                ("Available", [t]) => T::Available(t.clone().into()),
                ("InstanceRef", [t]) => T::Instance(t.clone().into()),
                ("InterfaceRow", [t]) => {
                    let mut fs = t
                        .fields()
                        .ok_or_else(|| self.bad(s, "write an interface"))?
                        .clone();
                    for f in fs.values_mut() {
                        f.ty = T::Available(f.ty.clone().into())
                    }
                    T::Record(fs.into())
                }
                ("Collection" | "Members", [t]) => {
                    self.stored(t, s, "row")?;
                    T::Array(
                        if n == "Members" {
                            T::Instance(t.clone().into())
                        } else {
                            t.clone()
                        }
                        .into(),
                        Mode::Collection,
                    )
                }
                ("Verb", [t]) => {
                    self.stored(t, s, "event")?;
                    T::Verb(t.clone().into())
                }
                ("PatternRef" | "Pattern" | "PerRowRef", [i, o]) => {
                    self.stored(i, s, "input")?;
                    self.stored(o, s, "output")?;
                    T::Pattern(i.clone().into(), o.clone().into())
                }
                ("PatternState", [t]) => self.state(t, s)?,
                ("Vector", [t]) => {
                    self.require(t, &T::String, s)?;
                    T::Vector(t.clone().into())
                }
                ("EmbeddingRequest", [t]) => T::record([("sink", t.clone()), ("text", T::String)]),
                ("EmbeddingResult", [t]) => T::record([
                    ("pending", T::Bool),
                    ("result", T::Vector(t.clone().into()).optional()),
                    ("error", T::String.optional()),
                ]),
                ("Mail", []) => {
                    let mut named = |name: &str| self.named(Origin::Author(name.into()), &[], s);
                    let addresses = named("MailAddress")?.array();
                    let attachments = named("MailAttachment")?.array();
                    let header = T::record([("name", T::String), ("value", T::String)]);
                    T::record([
                        ("headers", header.array()),
                        ("from", addresses.clone()),
                        ("replyTo", addresses.clone()),
                        ("to", addresses.clone()),
                        ("cc", addresses.clone()),
                        ("bcc", addresses),
                        ("subject", T::String.optional()),
                        ("date", T::String.optional()),
                        ("messageId", T::String.optional()),
                        ("inReplyTo", T::String.array()),
                        ("references", T::String.array()),
                        ("text", T::String.optional()),
                        ("html", T::String.optional()),
                        ("attachments", attachments),
                        ("problems", T::String.array()),
                    ])
                }
                ("MailAddress", []) => {
                    T::record([("name", T::String.optional()), ("address", T::String)])
                }
                ("MailAttachment", []) => T::record([
                    ("filename", T::String.optional()),
                    ("mimeType", T::String),
                    ("contentId", T::String.optional()),
                    ("content", T::Bytes),
                ]),
                ("SearchSpan", []) => T::record([
                    ("field", T::Number),
                    ("start", T::Number),
                    ("end", T::Number),
                ]),
                ("TextSearchResult", [row]) => T::record([
                    ("row", row.clone()),
                    ("score", T::Number),
                    (
                        "spans",
                        self.named(Origin::Author("SearchSpan".into()), &[], s)?
                            .array(),
                    ),
                ]),
                ("NearestResult", [row]) => {
                    T::record([("row", row.clone()), ("distance", T::Number)])
                }
                ("NearestOptions", []) => T::record([(
                    "metric",
                    T::Union(
                        vec![T::Literal("cosine".into()), T::Literal("euclidean".into())].into(),
                    )
                    .optional(),
                )]),
                ("TextSearchOptions", [row]) => T::record([
                    (
                        "fields",
                        T::Function(
                            vec![row.clone()].into(),
                            T::Array(T::String.into(), Mode::Readonly).into(),
                            Effect::PURE,
                        ),
                    ),
                    ("prefix", T::Bool.optional()),
                    (
                        "weights",
                        T::Array(T::Number.into(), Mode::Readonly).optional(),
                    ),
                    (
                        "match",
                        T::Union(vec![T::Literal("all".into()), T::Literal("any".into())].into())
                            .optional(),
                    ),
                ]),
                ("UnavailableReason" | "Unavailable", []) => Self::reasons(),
                ("Unavailable", [t]) => self.reason(t, s)?,

                _ => {
                    return Err(
                        self.bad(s, &format!("write a supported {n} type with its arguments"))
                    );
                }
            }),
            _ => Err(self.bad(s, "expected a type declaration")),
        }
    }
    pub(super) fn reasons() -> Ty {
        let mut reasons = vec![];
        for name in ["pending", "syncing", "refused", "error", "obsolete"] {
            let reason = T::Literal(name.into());
            reasons.push(match name {
                "error" => T::record([
                    ("reason", reason),
                    ("kind", T::String),
                    ("message", T::String),
                ]),
                "obsolete" => T::record([("reason", reason), ("message", T::String.optional())]),
                _ => T::record([("reason", reason)]),
            })
        }
        T::Union(reasons.into())
    }
    pub(super) fn reason(&self, t: &Ty, s: Span) -> Result<Ty> {
        if let T::Union(reasons) = Self::reasons() {
            for reason in reasons.iter() {
                if reason
                    .fields()
                    .and_then(|f| f.get("reason"))
                    .is_some_and(|f| &f.ty == t)
                {
                    return Ok(reason.clone());
                }
            }
        }
        Err(self.error(s, "unknown unavailable reason"))
    }
    pub(super) fn state(&mut self, t: &Ty, s: Span) -> Result<Ty> {
        self.stored_at(t, s, "state", true)?;
        let mut fs = t
            .fields()
            .ok_or_else(|| self.error(s, "expected a state record"))?
            .clone();
        for f in fs.values_mut() {
            if let T::Array(x, m) = &mut f.ty
                && matches!(
                    &**x,
                    T::Row(..) | T::Record(_) | T::Instance(_) | T::Union(_)
                )
            {
                if let T::Row(key, _) = &**x {
                    self.state_rows.insert(key.clone());
                }
                *m = Mode::Collection
            }
        }
        Ok(T::Record(fs.into()))
    }
    pub(super) fn stored(&mut self, t: &Ty, s: Span, name: &str) -> Result<()> {
        self.stored_at(t, s, name, false)
    }
    fn stored_at(&mut self, t: &Ty, s: Span, name: &str, input: bool) -> Result<()> {
        self.step(|c| {
            match t {
                T::Opaque => {
                    return Err(c.error(
                        s,
                        &format!(
                            "`unknown` in {name} cannot be stored, sent or shown. {UNKNOWN} \
                             Declare the type of a parsed text with `type`, because an \
                             `interface` declares a stored row."
                        ),
                    ));
                }
                T::Array(x, _) => {
                    if matches!(&**x, T::Undefined | T::Optional(_)) {
                        return Err(c.error(
                            s,
                            &format!("stored array {name} requires a value for each element"),
                        ));
                    }
                    c.stored(x, s, name)?
                }
                T::Writable(x)
                | T::Available(x)
                | T::Optional(x)
                | T::Nullable(x)
                | T::Instance(x)
                | T::Verb(x) => c.stored(x, s, name)?,
                T::Function(ps, ret, _) => {
                    for p in ps.iter() {
                        c.stored(p, s, "query parameter")?
                    }
                    c.stored(ret, s, "query result")?
                }
                T::Tuple(xs) | T::Union(xs) => {
                    for x in xs.iter() {
                        c.stored(x, s, name)?
                    }
                }
                T::Map(..) | T::Set(_) => {
                    return Err(c.error(s, "Map and Set are local to a function"));
                }
                T::Headers(_) => {
                    return Err(c.error(
                        s,
                        "response headers are not data to store or pass on. Read each one with `headers.get(name)`",
                    ));
                }
                T::Match(_) => {
                    return Err(c.error(
                        s,
                        "a match is not data to store or pass on. Read its texts, such as `match[1]`",
                    ));
                }
                T::Row(_, fs) | T::Record(fs) => {
                    for (k, f) in fs.iter() {
                        if !input && f.attributes.iter().any(|(n, _)| n == "Wish") {
                            return Err(c.error(s, "Wish belongs on an input field"));
                        }
                        c.stored(&f.ty, s, k)?
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }
    pub(super) fn open_parameters(
        &self,
        params: Option<&TSTypeParameterDeclaration>,
    ) -> Result<Vec<Ty>> {
        params
            .into_iter()
            .flat_map(|ps| &ps.params)
            .map(|p| self.key(&p.name).map(|key| T::Parameter(key, None)))
            .collect()
    }

    pub(super) fn substitute(
        &mut self,
        params: Option<&'a TSTypeParameterDeclaration<'a>>,
        args: &[Ty],
        s: Span,
    ) -> Result<()> {
        let ps = params.map_or(&[][..], |p| p.params.as_slice());
        if ps.len() != args.len() {
            return Err(self.bad(s, "write the type arguments"));
        }
        let mut saw_default = false;
        for (p, t) in ps.iter().zip(args) {
            let key = self.key(&p.name)?;
            // Neither the constraint nor the default decorates the use.
            let start = self.attributes.len();
            let default = p.default.as_ref().map(|d| self.annotation(d)).transpose()?;
            self.attributes.truncate(start);
            if default.is_none() && saw_default {
                return Err(self.error(p.span, "a required type parameter follows a default"));
            }
            saw_default = default.is_some();
            let mut value = t.clone();
            if let Some(a) = &p.constraint {
                let constraint = self.annotation(a)?;
                self.attributes.truncate(start);
                if let Some(d) = &default {
                    self.require(d, &constraint, p.span)?;
                }
                if matches!(t, T::Parameter(k, None) if *k == key) {
                    value = T::Parameter(key.clone(), Some(constraint.into()));
                } else {
                    self.require(t, &constraint, s)?
                }
            }
            self.params.insert(key, value);
        }
        Ok(())
    }
    pub(super) fn expand(&mut self, id: SymbolId, args: &[Ty], s: Span) -> Result<Ty> {
        let k = (self.file.clone(), id);
        if args.is_empty()
            && let Some(t) = self.params.get(&k).or_else(|| self.aliases.get(&k))
        {
            if let Some(attrs) = self.alias_attributes.get(&k) {
                self.budget.charge(&self.file, attrs.len())?;
                self.attributes.extend_from_slice(attrs);
            }
            return Ok(t.clone());
        }
        let start = self.attributes.len();
        let d = self
            .source()
            .decls
            .get(&id)
            .copied()
            .ok_or_else(|| self.bad(s, "unresolved declaration"))?;
        if !self.active.insert(k.clone()) {
            return if matches!(d, AstKind::TSInterfaceDeclaration(_)) {
                Ok(T::Ref(k))
            } else {
                Err(self.bad(s, "recursive type requires a row interface"))
            };
        }
        let saved = self.params.clone();
        let t = match d {
            AstKind::TSTypeAliasDeclaration(a) => {
                self.substitute(a.type_parameters.as_deref(), args, s)?;
                self.outer_annotation(&a.type_annotation)?
            }
            AstKind::TSInterfaceDeclaration(i) => {
                self.substitute(i.type_parameters.as_deref(), args, s)?;
                let mut fs = Fields::new();
                for base in &i.extends {
                    let Expression::Identifier(n) = &base.expression else {
                        return Err(self.bad(base.span, "write an interface name"));
                    };
                    let args = self.arguments(base.type_arguments.as_deref())?;
                    let parent = self.named(
                        self.origin(n)
                            .ok_or_else(|| self.bad(base.span, "unresolved interface"))?,
                        &args,
                        base.span,
                    )?;
                    let parent = self.data_type(parent, base.span)?;
                    self.save(base.span, &parent)?;
                    for (name, field) in parent
                        .fields()
                        .ok_or_else(|| self.error(base.span, "expected record"))?
                    {
                        if !merge_field(&mut fs, name.clone(), field.clone()) {
                            return Err(self.error(base.span, "incompatible inherited field"));
                        }
                    }
                }
                let fs = self.properties(&i.body.body, fs, false)?;
                for (name, f) in &fs {
                    self.stored(&f.ty, i.span, name)?
                }
                T::Row(k.clone(), fs.into())
            }
            _ => return Err(self.bad(s, "expected a type declaration")),
        };
        self.active.remove(&k);
        self.params = saved;
        if !args.is_empty() {
            self.charge_type(&t)?;
            return Ok(t);
        }
        self.alias_attributes
            .insert(k.clone(), self.attributes[start..].to_vec());
        self.aliases.insert(k, t.clone());
        self.save(
            match d {
                AstKind::TSTypeAliasDeclaration(a) => a.id.span,
                AstKind::TSInterfaceDeclaration(i) => i.id.span,
                _ => d.span(),
            },
            &t,
        )?;
        Ok(t)
    }
}
