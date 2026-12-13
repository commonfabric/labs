//! Lowers open contracts to portable references and typed member sends.
use super::*;

// Contract IDs are shared across plans. Include policy literals and event
// shapes, but keep lexical symbols and the provider's state out of the key.
fn contract_shape(t: &Ty) -> String {
    match t {
        Ty::Record(fields) | Ty::Row(_, fields) => {
            let parts = fields
                .iter()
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
                    format!("{n:?}:{wrappers:?}{}", contract_shape(&f.ty))
                })
                .collect::<Vec<_>>();
            format!("{{{}}}", parts.join(","))
        }
        Ty::Tuple(items) => format!(
            "tuple{:?}",
            items.iter().map(contract_shape).collect::<Vec<_>>()
        ),
        Ty::Literal(s) => format!("literal{:?}", s.index_key()),
        Ty::Numeric(n) => format!("number{n}"),
        Ty::Boolean(b) => b.to_string(),
        Ty::Verb(t) => format!("verb({})", contract_shape(t)),
        Ty::Instance(t) => format!("instance({})", contract_shape(t)),
        Ty::Pattern(i, o) => contract_path(Some(i), o),
        Ty::Optional(t) => format!("optional({})", contract_shape(t)),
        Ty::Array(t, _) => format!("array({})", contract_shape(t)),
        _ => t.shape(),
    }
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

pub(super) fn declare(t: &Ty, d: &mut Declarations) -> Result<()> {
    let (input, output) = match t {
        Ty::Instance(t) => (None, &**t),
        Ty::Pattern(i, o) => (Some(&**i), &**o),
        Ty::Optional(t) | Ty::Array(t, _) | Ty::Writable(t) | Ty::Verb(t) => return declare(t, d),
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
        declare(input, d)?;
    }
    for (name, field) in output.fields().into_iter().flatten() {
        schema::declare_policies(&format!("{path}.{name}"), field, d)?;
        if matches!(field.ty, Ty::Verb(_)) {
            d.handlers.push(format!("{path}.{name}"));
            d.handlers.push(format!("provide:{path}.{name}"));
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
        for (i, (name, f)) in input.and_then(Ty::fields).into_iter().flatten().enumerate() {
            inputs.insert(
                ExportFieldId(i as u32),
                ContractField {
                    name: export(name),
                    ty: field_type(self.scalar(&f.ty)?),
                },
            );
        }
        for (i, (name, field)) in output.fields().ok_or_else(fail)?.iter().enumerate() {
            if let Ty::Verb(event) = &field.ty {
                let verb = VerbId(self.lock.handlers.active[&format!("provide:{path}.{name}")]);
                let mut fields = Map::new();
                let mut names = vec![];
                if !matches!(&**event, Ty::Void | Ty::Undefined) {
                    if let Some(fs) = event.fields() {
                        for (n, f) in fs {
                            let ty = self.scalar(&f.ty)?;
                            fields.insert(FieldId(names.len() as u32), field_type(ty));
                            names.push(n.clone());
                        }
                    } else {
                        fields.insert(FieldId(0), field_type(self.scalar(event)?));
                        names.push("value".into());
                    }
                }
                self.event_names.insert((id, verb), names);
                self.member_handlers.insert(
                    (id, verb),
                    HandlerId(self.lock.handlers.active[&format!("{path}.{name}")]),
                );
                verbs.insert(
                    verb,
                    ContractVerb {
                        name: export(name),
                        argument_row_type: self.ty(TypeDef::Row { fields }),
                        result: self.ty(TypeDef::Unit),
                        caller_requirements: None,
                    },
                );
            } else if name != "[UI]" {
                let mut ty = field_type(self.scalar(&field.ty)?);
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
        let queries = [(
            ExportQueryId(id.0),
            ContractQuery {
                name: export("[UI]"),
                parameters: vec![],
                row_type,
            },
        )]
        .into();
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

    // A MemberView names a view by contract, independent of the provider's
    // local export IDs. Publish that entry point over the same query and body.
    pub(super) fn provide(&mut self, root: &str, output: &Ty) -> Result<()> {
        let fail = || Error::error("", "PLAN-14", "missing interface implementation");
        let path = contract_path(None, output);
        let id = InterfaceId(*self.lock.exports.active.get(&path).ok_or_else(fail)?);
        if self.plan.interface.provides.contains_key(&id) {
            return Ok(());
        }
        let def = if let Some(def) = self.plan.interface.requires.get(&id) {
            def.clone()
        } else {
            self.contract(None, output)?;
            self.plan.interface.requires.remove(&id).ok_or_else(fail)?
        };
        for (&verb, contract) in &def.verbs {
            let mut export = self
                .plan
                .interface
                .verbs
                .values()
                .find(|v| v.name == contract.name)
                .ok_or_else(fail)?
                .clone();
            let mut handler = self.plan.handlers[&export.handler].clone();
            handler.exported_verb = Some(verb);
            export.handler = HandlerId(verb.0);
            self.plan.handlers.insert(export.handler, handler);
            self.plan.interface.verbs.insert(verb, export);
        }
        let local = self
            .lock
            .views
            .active
            .get(&format!("{root}.[UI]"))
            .ok_or_else(fail)?;
        let mut view = self.plan.views[&ViewId(*local)].clone();
        let alias = ViewId(id.0);
        let tid = TemplateId(id.0);
        let original = view.template.replace(tid).ok_or_else(fail)?;
        let mut template = self.plan.templates[&original].clone();
        template.view = alias;
        self.plan.templates.insert(tid, template);
        let labels = self
            .plan
            .labels
            .iter()
            .filter_map(|(target, label)| match target {
                LabelTarget::TemplateExistence { template, node } if *template == original => {
                    Some((
                        LabelTarget::TemplateExistence {
                            template: tid,
                            node: *node,
                        },
                        label.clone(),
                    ))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        self.plan.labels.extend(labels);
        self.plan.interface.outputs.insert(
            alias,
            ExportOutput {
                name: export("[UI]"),
                row_type: view.row_type,
                fields: Map::new(),
                label: view.label.clone(),
            },
        );
        self.plan.views.insert(alias, view);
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
        let names = &self.event_names[&(interface, verb)].clone();
        let TypeDef::Row { fields } = self.plan.types[ty.0 as usize].clone() else {
            return Err(f.fail("expected an event row"));
        };
        let mut args = Map::new();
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
                    let field = FieldId(
                        names
                            .iter()
                            .position(|n| n == &key)
                            .ok_or_else(|| f.fail("unknown event field"))?
                            as u32,
                    );
                    args.insert(field, self.expected(f, &p.value, fields[&field].ty)?);
                }
            }
            [arg] if names.len() == 1 => {
                let e = arg
                    .as_expression()
                    .ok_or_else(|| f.fail("expected an event argument"))?;
                args.insert(FieldId(0), self.expected(f, e, fields[&FieldId(0)].ty)?);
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
    ) {
        let sink = self.sink(
            f,
            span,
            "member verb",
            event.trace,
            &RelationPolicies::default(),
            None,
        );
        sink.dynamic = true;
        sink.destination = member.trace;
        f.effect(Operation::SendMember {
            member: member.id,
            interface,
            verb,
            event: event.id,
        });
    }
}
