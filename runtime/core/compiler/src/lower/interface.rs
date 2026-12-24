//! Lowers open contracts to portable references and typed member sends.
use super::*;

// Contract IDs are shared across plans. Include policy literals and event
// shapes, but keep lexical symbols and the provider's state out of the key.
fn contract_shape(t: &Ty) -> String {
    match t {
        Ty::Record(fields) | Ty::Row(_, fields) => {
            let parts = fields
                .iter()
                .filter(|(name, _)| UiTarget::from_export(name).is_none())
                .map(|(n, f)| {
                    let mut wrappers = f
                        .attributes
                        .iter()
                        .map(|(name, arg)| {
                            format!(
                                "{name}({})",
                                arg.as_ref().map(contract_shape).unwrap_or_default()
                            )
                        })
                        .collect::<Vec<_>>();
                    wrappers.sort();
                    format!("{}:{}{}", quoted(n), list(&wrappers), contract_shape(&f.ty))
                })
                .collect::<Vec<_>>();
            format!("{{{}}}", parts.join(","))
        }
        Ty::AnyOf(items) => format!(
            "any{}",
            list(&items.iter().map(contract_shape).collect::<Vec<_>>())
        ),
        Ty::Tuple(items) => format!(
            "tuple{}",
            list(&items.iter().map(contract_shape).collect::<Vec<_>>())
        ),
        Ty::Literal(s) => format!("literal{:?}", s.index_key()),
        Ty::Numeric(n) => format!("number{n}"),
        Ty::Boolean(b) => b.to_string(),
        Ty::Function(args, result, effect) => format!(
            "function({},{})->{}",
            list(&args.iter().map(contract_shape).collect::<Vec<_>>()),
            *effect != crate::types::Effect::PURE,
            contract_shape(result)
        ),
        Ty::Verb(t) => format!("verb({})", contract_shape(t)),
        Ty::Instance(t) => format!("instance({})", contract_shape(t)),
        Ty::Pattern(i, o) => contract_path(Some(i), o),
        Ty::Optional(t) => format!("optional({})", contract_shape(t)),
        Ty::Nullable(t) => format!("nullable({})", contract_shape(t)),
        Ty::Array(t, _) => format!("array({})", contract_shape(t)),
        _ => t.shape(),
    }
}

/// An input keeps its identity when earlier inputs are bound.
pub(super) fn contract_input(name: &str) -> ExportFieldId {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(name.as_bytes());
    ExportFieldId(u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]))
}

/// Quotes as JSON, whose escapes, unlike `Debug`'s, do not depend on the
/// toolchain's Unicode tables. The two agree for text without control or
/// unassigned characters.
fn quoted(text: &str) -> String {
    serde_json::Value::String(text.into()).to_string()
}

/// Lists quoted items in the layout of `Debug` for a list of strings.
fn list(items: &[String]) -> String {
    let items: Vec<_> = items.iter().map(|item| quoted(item)).collect();
    format!("[{}]", items.join(", "))
}

fn contract_path(input: Option<&Ty>, output: &Ty) -> String {
    use sha2::{Digest, Sha256};
    let shape = format!(
        "({})->{}",
        input.map(contract_shape).unwrap_or_default(),
        contract_shape(output)
    );
    format!("interface:{:x}", Sha256::digest(shape))
}

/// Only data outputs can carry a read floor and an integrity requirement.
/// Open contracts have no column on which to enforce a write declaration.
fn check_contract_field(field: &Field, data_output: bool) -> Result<()> {
    for (name, _) in &field.attributes {
        match name.as_str() {
            "Default" | "PerSpace" | "PerUser" | "PerSession" | "Presence" => {}
            "Confidential" | "RequiresIntegrity" if data_output => {}
            _ => {
                return Err(Error::error(
                    "",
                    "PLAN-50",
                    format!("cannot enforce {name} on this open interface field"),
                ));
            }
        }
    }
    Ok(())
}

/// Returns the path of a list or query that no instance can supply, in the
/// interfaces that the type `t` refers to. The value of that type stands at
/// `path`, which is empty for a state or an event. The plan names the fields of
/// a record and not the cases of a union, so the runtime cannot match two
/// record types of a reader with those of a provider.
pub(super) fn unmatched(path: &str, t: &Ty) -> Option<String> {
    let member = |name: &str| match path {
        "" => name.to_string(),
        path => format!("{path}.{name}"),
    };
    let within = |fields: &Fields| {
        fields
            .iter()
            .find_map(|(name, field)| unmatched(&member(name), &field.ty))
    };
    match t {
        Ty::Instance(output) => output.fields()?.iter().find_map(|(name, field)| {
            let path = member(name);
            let mut ty = &field.ty;
            while let Ty::Optional(value)
            | Ty::Nullable(value)
            | Ty::Available(value)
            | Ty::Writable(value) = ty
            {
                ty = value;
            }
            match ty {
                Ty::Array(item, _) if mixes_records(item) => Some(path),
                Ty::Function(parameters, result, crate::types::Effect::PURE)
                    if parameters.iter().any(mixes_records) || mixes_records(result) =>
                {
                    Some(path + "()")
                }
                _ => unmatched(&path, ty),
            }
        }),
        Ty::Record(fields) | Ty::Row(_, fields) => within(fields),
        Ty::Union(cases) => cases.iter().find_map(|case| unmatched(path, case)),
        Ty::Optional(t)
        | Ty::Nullable(t)
        | Ty::Array(t, _)
        | Ty::Available(t)
        | Ty::Writable(t) => unmatched(path, t),
        _ => None,
    }
}

/// Whether a value of the type can be one of several record types.
fn mixes_records(t: &Ty) -> bool {
    match t {
        Ty::Union(cases) => {
            let records = cases
                .iter()
                .filter(|case| matches!(case, Ty::Record(_) | Ty::Row(..)));
            records.count() > 1 || cases.iter().any(mixes_records)
        }
        Ty::Record(fields) | Ty::Row(_, fields) => {
            fields.values().any(|field| mixes_records(&field.ty))
        }
        Ty::Optional(t)
        | Ty::Nullable(t)
        | Ty::Array(t, _)
        | Ty::Available(t)
        | Ty::Writable(t) => mixes_records(t),
        _ => false,
    }
}

pub(super) fn declare(t: &Ty, d: &mut Declarations) -> Result<()> {
    let (input, output) = match t {
        Ty::Instance(t) => (None, &**t),
        Ty::Pattern(i, o) => (Some(&**i), &**o),
        Ty::Optional(t)
        | Ty::Nullable(t)
        | Ty::Array(t, _)
        | Ty::Set(t)
        | Ty::Available(t)
        | Ty::AdmitsSender(t)
        | Ty::RequiresOwner(t)
        | Ty::Writable(t)
        | Ty::Verb(t) => return declare(t, d),
        Ty::Function(parameters, result, _) => {
            for parameter in parameters.iter() {
                declare(parameter, d)?;
            }
            return declare(result, d);
        }
        Ty::Map(key, value) => {
            declare(key, d)?;
            return declare(value, d);
        }
        Ty::Union(cases) => {
            for case in cases.iter() {
                declare(case, d)?;
            }
            return Ok(());
        }
        Ty::Record(fs) | Ty::Row(_, fs) => {
            for f in fs.values() {
                declare(&f.ty, d)?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    let path = contract_path(input, output);
    if d.exports.contains(&path) {
        return Ok(());
    }
    d.exports.push(path.clone());
    if let Some(input) = input {
        for (_, field) in input.fields().into_iter().flatten() {
            check_contract_field(field, false)?;
        }
        declare(input, d)?;
    }
    for (name, field) in output.fields().into_iter().flatten() {
        if UiTarget::from_export(name).is_some() {
            if input.is_some() && matches!(field.ty, Ty::View) {
                continue;
            }
            return Err(Error::error(
                "",
                "PLAN-50",
                "declare named presentations on a pattern result, outside the instance contract",
            ));
        }
        schema::declare_policies(&format!("{path}.{name}"), field, d)?;
        if let Ty::Verb(event) = &field.ty {
            check_contract_field(field, false)?;
            for (_, argument) in event.fields().into_iter().flatten() {
                check_contract_field(argument, false)?;
            }
            d.handlers.push(format!("{path}.{name}"));
            d.handlers.push(format!("provide:{path}.{name}"));
        } else {
            check_contract_field(field, name != "[UI]")?;
        }
        declare(&field.ty, d)?;
    }
    Ok(())
}

impl<'a> Lower<'a, '_> {
    pub(super) fn contract(&mut self, input: Option<&Ty>, output: &Ty) -> Result<InterfaceId> {
        let path = contract_path(input, output);
        let fail = || Error::error("", "PLAN-14", "expected a declared record interface");
        let id = InterfaceId(*self.lock.exports.active.get(&path).ok_or_else(fail)?);
        if self.plan.interface.requires.contains_key(&id) {
            return Ok(id);
        }
        let mut inputs = Map::new();
        let mut outputs = Map::new();
        let mut verbs = Map::new();
        let mut queries = Map::new();
        for (name, f) in input.and_then(Ty::fields).into_iter().flatten() {
            let id = contract_input(name);
            if inputs.contains_key(&id) {
                return Err(fail());
            }
            inputs.insert(
                id,
                ContractField {
                    name: export(name),
                    ty: field_type(self.scalar(&f.ty)?),
                },
            );
        }
        let fields = output
            .fields()
            .ok_or_else(fail)?
            .iter()
            .filter(|(name, _)| UiTarget::from_export(name).is_none());
        for (i, (name, field)) in fields.enumerate() {
            if let Ty::Function(parameters, result, crate::types::Effect::PURE) = &field.ty {
                let [parameter] = parameters.as_slice() else {
                    return Err(Error::error("", "PLAN-14", "use a single query argument"));
                };
                check_contract_field(field, false)?;
                queries.insert(
                    // The presentation query owns the interface ID. Reserve its
                    // slot even if the lock assigned it a small ordinal.
                    ExportQueryId(i as u32 + u32::from(i as u32 >= id.0)),
                    ContractQuery {
                        name: export(name),
                        parameters: vec![Parameter {
                            id: ParameterId(0),
                            source: ParameterSource::Caller,
                            ty: self.scalar(parameter)?,
                        }],
                        row_type: self.scalar(result)?,
                    },
                );
            } else if let Ty::Verb(event) = &field.ty {
                let verb = VerbId(self.lock.handlers.active[&format!("provide:{path}.{name}")]);
                let (argument_row_type, names) = self.verb_row(event)?;
                self.event_names.insert((id, verb), names);
                self.member_handlers.insert(
                    (id, verb),
                    HandlerId(self.lock.handlers.active[&format!("{path}.{name}")]),
                );
                verbs.insert(
                    verb,
                    ContractVerb {
                        name: export(name),
                        argument_row_type,
                        result: self.ty(TypeDef::Unit),
                        caller_requirements: None,
                    },
                );
            } else if name != "[UI]" {
                let writable = matches!(&field.ty,Ty::Writable(t) if **t==Ty::Text);
                let optional_text = matches!(&field.ty,Ty::Optional(t) if **t==Ty::Text);
                let mut ty = if writable || field.ty == Ty::Text || optional_text {
                    self.plan
                        .interface
                        .text_contracts
                        .entry(id)
                        .or_default()
                        .insert(ExportFieldId(i as u32), writable);
                    FieldType {
                        optional: optional_text,
                        ..field_type(self.ty(TypeDef::String))
                    }
                } else {
                    field_type(self.scalar(&field.ty)?)
                };
                if let Some(id_floor) =
                    self.policy(&format!("{path}.{name}"), field, "Confidential")?
                {
                    self.member_floors.insert((id, name.clone()), id_floor);
                }
                ty.requires_integrity = self.requirement(&format!("{path}.{name}"), field)?;
                outputs.insert(
                    ExportFieldId(i as u32),
                    ContractField {
                        name: export(name),
                        ty,
                    },
                );
            }
        }
        let row_type = self.ty(TypeDef::Row { fields: Map::new() });
        if queries
            .insert(
                ExportQueryId(id.0),
                ContractQuery {
                    name: export("[UI]"),
                    parameters: vec![],
                    row_type,
                },
            )
            .is_some()
        {
            return Err(fail());
        }
        self.plan.interface.requires.insert(
            id,
            MinimumInterface {
                inputs,
                outputs,
                queries,
                verbs,
                allow_skip: false,
            },
        );
        Ok(id)
    }

    /// Publishes the common mount point and keeps verb dispatch on the
    /// provider's own exported handlers. Member lookup resolves names across
    /// plans, so each name must have exactly one implementation.
    pub(super) fn provide(&mut self, root: &str, output: &Ty) -> Result<()> {
        let fail = || Error::error("", "PLAN-14", "missing interface implementation");
        let (input, output) = match output {
            Ty::Pattern(i, o) => (Some(i.as_ref()), o.as_ref()),
            Ty::Instance(o) => (None, o.as_ref()),
            _ => return Err(fail()),
        };
        for name in input
            .and_then(Ty::fields)
            .into_iter()
            .flatten()
            .map(|(n, _)| n)
        {
            if let Some(slot) = self.state.get(name) {
                self.plan
                    .interface
                    .ref_inputs
                    .insert(contract_input(name), slot.input);
            }
        }
        let path = contract_path(input, output);
        let id = InterfaceId(*self.lock.exports.active.get(&path).ok_or_else(fail)?);
        if self.plan.interface.provides.contains_key(&id) {
            return Ok(());
        }
        let def = if let Some(def) = self.plan.interface.requires.get(&id) {
            def.clone()
        } else {
            self.contract(input, output)?;
            self.plan.interface.requires.remove(&id).ok_or_else(fail)?
        };
        for contract in def.verbs.values() {
            let implementation = self
                .plan
                .interface
                .verbs
                .values()
                .find(|v| v.name == contract.name)
                .ok_or_else(fail)?;
            if implementation.argument_row_type != contract.argument_row_type
                || implementation.result != contract.result
            {
                return Err(fail());
            }
        }
        let default = self.lock.views.active.get(&format!("{root}.[UI]")).copied();
        let web = self.plan.interface.web_presentation();
        let field = output.fields().and_then(|fs| fs.get("[UI]"));
        if default.is_none() && field.is_some_and(|f| !matches!(f.ty, Ty::Optional(_))) {
            return Err(fail());
        }
        let Some(local) = web.or(default.map(ViewId)) else {
            if field.is_none() {
                return Err(fail());
            }
            self.plan.interface.provides.insert(id, def);
            return Ok(());
        };
        let alias = ViewId(id.0);
        let row_type = def.queries[&ExportQueryId(id.0)].row_type;
        self.member_view(local, alias, row_type)?;
        // A web adapter is private to the contract. Publishing it as [UI]
        // would replace an explicit default or invent one on a web-only page.
        if web.is_none() && self.plan.interface.provides.is_empty() {
            self.plan.interface.outputs.insert(
                alias,
                ExportOutput {
                    name: export("[UI]"),
                    row_type,
                    fields: Map::new(),
                    label: self.plan.views[&alias].label.clone(),
                },
            );
        }
        self.plan.interface.provides.insert(id, def);
        Ok(())
    }

    pub(super) fn is_instance(&self, ty: TypeId) -> bool {
        matches!(
            self.plan.types[ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Instance { .. }
            }
        ) || self.member_records.contains(&ty)
    }

    pub(super) fn instance(&mut self, f: &mut Frame, v: Value) -> Result<(Value, InterfaceId)> {
        let v = self.present(f, v)?;
        let v = if let TypeDef::Record { fields } = &self.plan.types[v.ty.0 as usize]
            && self.is_instance(v.ty)
        {
            f.push(
                fields[&0].ty,
                Operation::RecordGet {
                    record: v.id,
                    field: 0,
                },
                v.trace,
            )
        } else {
            v
        };
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = self.plan.types[v.ty.0 as usize]
        else {
            return Err(f.fail("expected an instance reference"));
        };
        Ok((v, interface))
    }

    pub(super) fn member_verb(
        &mut self,
        f: &mut Frame,
        v: Value,
        name: &str,
    ) -> Result<(Value, InterfaceId, VerbId, TypeId)> {
        let (v, interface) = self.instance(f, v)?;
        let (&verb, def) = self.plan.interface.requires[&interface]
            .verbs
            .iter()
            .find(|(_, def)| def.name.current.index_key() == name.as_bytes())
            .ok_or_else(|| f.fail("unknown interface verb"))?;
        Ok((v, interface, verb, def.argument_row_type))
    }

    pub(super) fn event_values(
        &mut self,
        f: &mut Frame,
        interface: InterfaceId,
        verb: VerbId,
        ty: TypeId,
        c: &'a CallExpression<'a>,
    ) -> Result<Map<FieldId, Value>> {
        let TypeDef::Row { fields } = self.plan.types[ty.0 as usize].clone() else {
            return Err(f.fail("expected an event row"));
        };
        let mut args = Map::new();
        for (field, value) in self.event_expressions(f, interface, verb, c)? {
            let want = self.read_type(&fields[&field]);
            args.insert(field, self.expected(f, value, want)?);
        }
        Ok(args)
    }

    /// The expression that a call of an instance's verb writes for each field.
    pub(super) fn event_expressions(
        &self,
        f: &Frame,
        interface: InterfaceId,
        verb: VerbId,
        c: &'a CallExpression<'a>,
    ) -> Result<Vec<(FieldId, &'a Expression<'a>)>> {
        let names = &self.event_names[&(interface, verb)];
        let mut args = vec![];
        match c.arguments.as_slice() {
            [] if names.is_empty() => {}
            [Argument::ObjectExpression(o)] => {
                for prop in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = prop else {
                        return Err(f.fail("name each event field"));
                    };
                    let key = p
                        .key
                        .static_name()
                        .ok_or_else(|| f.fail("expected a named event argument"))?;
                    let field = names
                        .iter()
                        .position(|n| n == &key)
                        .ok_or_else(|| f.fail("unknown event field"))?;
                    args.push((FieldId(field as u32), &p.value));
                }
            }
            [arg] if names.len() == 1 => {
                let e = arg
                    .as_expression()
                    .ok_or_else(|| f.fail("expected an event argument"))?;
                args.push((FieldId(0), e));
            }
            _ => return Err(f.fail("expected a scalar, record, or void event")),
        }
        Ok(args)
    }

    pub(super) fn event_record(
        &self,
        f: &mut Frame,
        ty: TypeId,
        args: Map<FieldId, Value>,
    ) -> Value {
        let fields = args
            .iter()
            .map(|(id, v)| RecordEntry {
                field: id.0,
                value: v.id,
            })
            .collect();
        f.push(
            ty,
            Operation::RecordNew { fields },
            args.into_values().flat_map(|v| v.trace).collect(),
        )
    }

    pub(super) fn send_member(
        &mut self,
        f: &mut Frame,
        span: Span,
        member: Value,
        interface: InterfaceId,
        verb: VerbId,
        event: Value,
    ) -> Result<()> {
        let sink = self.sink(
            f,
            span,
            "member verb",
            event.trace,
            &RelationPolicies::default(),
            None,
        )?;
        sink.dynamic = true;
        sink.destination = member.trace;
        f.effect(Operation::SendMember {
            member: member.id,
            interface,
            verb,
            event: event.id,
        });
        Ok(())
    }
}

#[test]
fn a_presentation_does_not_change_the_contract_identity() {
    let mut fields = Fields::new();
    fields.insert("title".into(), Field::new(Ty::String));
    let original = Ty::Record(fields.clone().into());
    let path = contract_path(Some(&original), &original);
    fields.insert("[UI.terminal]".into(), Field::new(Ty::View));
    assert_eq!(
        contract_path(Some(&original), &Ty::Record(fields.into())),
        path
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(name: &str) -> String {
        contract_shape(&Ty::record([(name, Ty::Number)]))
    }

    #[test]
    fn contract_shapes_quote_names_whatever_the_toolchain() {
        // Ordinary names keep the shape, and so the contract ID, they had
        // when names were quoted with `Debug`.
        let number = contract_shape(&Ty::Number);
        assert_eq!(shape("count"), format!("{{{:?}:[]{number}}}", "count"));
        assert_eq!(shape("é\"\\"), format!("{{{:?}:[]{number}}}", "é\"\\"));
        // U+0558 is unassigned before Unicode 18. It stays unescaped, and a
        // control character takes JSON's escape.
        assert_eq!(shape("a\u{558}"), format!("{{\"a\u{558}\":[]{number}}}"));
        assert_eq!(shape("a\u{1}"), format!("{{\"a\\u0001\":[]{number}}}"));
    }

    #[test]
    fn function_shapes_quote_arguments_whatever_the_toolchain() {
        let function = |name| {
            let args = Rc::new(vec![Ty::record([(name, Ty::Number)])]);
            contract_shape(&Ty::Function(
                args,
                Rc::new(Ty::Number),
                crate::types::Effect::PURE,
            ))
        };
        let number = contract_shape(&Ty::Number);
        assert_eq!(
            function("count"),
            format!("function({:?},false)->{number}", [shape("count")])
        );
        // The argument's shape is quoted again. U+0378 is unassigned, and
        // stays unescaped.
        assert_eq!(
            function("a\u{378}"),
            format!("function([\"{{\\\"a\u{378}\\\":[]{number}}}\"],false)->{number}")
        );
    }
}
