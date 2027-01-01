//! Guest bindings use the view's ordinary columns and event table. A public
//! property sink checks the entire projected value before it reaches the port.
//! A guest binding and a component property both carry a [`ValueShape`], from
//! which the client restores the names that the plan replaces with numbers.

use super::*;
use crate::types::jsx::verb_attribute;

impl<'a> Lower<'a, '_> {
    /// Returns the names in the type of `component`'s `property`, or `None` if
    /// it has none.
    pub(super) fn property_shape(
        &self,
        f: &Frame,
        component: &str,
        property: &str,
        ty: TypeId,
    ) -> Result<Option<ValueShape>> {
        fn named(shape: &ValueShape) -> bool {
            matches!(shape.kind.index_key(), b"record" | b"literal" | b"union")
                || shape.fields.iter().any(named)
        }
        // This property receives the author's name, even for a record binding.
        if (component, property) == ("cf-author", "value") {
            return Ok(None);
        }
        let shape = self.value_shape(f, ty, "".into(), false)?;
        // The engine's release check reads the text of Markdown, so the engine
        // itself delivers an enum there as the name of its case.
        let mut value = &shape;
        while value.kind.index_key() == b"optional" {
            value = &value.fields[0];
        }
        let text = (component, property) == ("cf-markdown", "content")
            && value.kind.index_key() == b"literal";
        Ok((!text && named(&shape)).then_some(shape))
    }

    // A guest accepts a closed set of types. A component property may hold any
    // type, and `value` marks the parts that its component receives unchanged.
    fn value_shape(&self, f: &Frame, ty: TypeId, name: Text, guest: bool) -> Result<ValueShape> {
        let mut children = vec![];
        let kind = match &self.plan.types[ty.0 as usize] {
            TypeDef::String => "string",
            TypeDef::Number => "number",
            TypeDef::Int => "bigint",
            TypeDef::Bool => "boolean",
            TypeDef::Unit => "undefined",
            TypeDef::Principal => "principal",
            TypeDef::Bytes => "bytes",
            TypeDef::Blob => "blob",
            TypeDef::Array { element } | TypeDef::Optional { value: element } => {
                children.push(self.value_shape(f, *element, "".into(), guest)?);
                if matches!(self.plan.types[ty.0 as usize], TypeDef::Array { .. }) {
                    "array"
                } else {
                    "optional"
                }
            }
            // A tuple's columns have no names.
            TypeDef::Record { .. } if !guest && !self.names.contains_key(&ty) => "value",
            TypeDef::Record { fields } => {
                let names = self
                    .names
                    .get(&ty)
                    .ok_or_else(|| f.fail("guest records require named fields"))?;
                for (key, field) in names.iter().zip(fields.values()) {
                    let name = key.as_str().into();
                    children.push(if field.optional {
                        ValueShape {
                            name,
                            kind: "optional".into(),
                            fields: vec![self.value_shape(f, field.ty, "".into(), guest)?],
                        }
                    } else {
                        self.value_shape(f, field.ty, name, guest)?
                    });
                }
                "record"
            }
            TypeDef::Enum { cases } => {
                for key in cases.values() {
                    children.push(ValueShape {
                        name: key.clone(),
                        kind: "string".into(),
                        fields: vec![],
                    });
                }
                "literal"
            }
            // A principal can hold the text of another case. Its component
            // needs the tag to tell them apart.
            TypeDef::Union { cases }
                if !guest
                    && (!cases
                        .values()
                        .any(|ty| self.plan.types[ty.0 as usize] == TypeDef::Principal)
                        // The absence of a subject is a boolean, never a name.
                        || (cases.len() == 2 && cases.values().any(|ty| self.plan.types[ty.0 as usize] == TypeDef::Bool))) =>
            {
                for ty in cases.values() {
                    children.push(self.value_shape(f, *ty, "".into(), guest)?);
                }
                "union"
            }
            _ if !guest => "value",
            _ => return Err(f.fail("unsupported guest binding type")),
        };
        Ok(ValueShape {
            name,
            kind: kind.into(),
            fields: children,
        })
    }

    fn guest_value(
        &self,
        f: &Frame,
        p: &mut Projection,
        frame: &mut GuestFrame,
        kind: &str,
        name: &str,
        v: Value,
    ) -> Result<()> {
        let ty = v.ty;
        let shape = if kind == "collection"
            && let TypeDef::Array { element } = self.plan.types[ty.0 as usize]
            && let TypeDef::Record { fields } = &self.plan.types[element.0 as usize]
        {
            self.value_shape(f, fields[&1].ty, "".into(), true)?
        } else {
            self.value_shape(f, ty, "".into(), true)?
        };
        p.public_only.insert(p.values.len() as u32);
        let hole = Some(p.hole(
            v,
            SinkClass::ComponentProperty {
                property: "guest".into(),
            },
        ));
        frame.bindings.push(GuestBinding {
            kind: kind.into(),
            name: name.into(),
            hole,
            ty,
            shape,
        });
        Ok(())
    }

    // Project just the requested columns from a profile or input record.
    fn guest_record(
        &mut self,
        f: &mut Frame,
        v: Value,
        contract: &Ty,
        profile: bool,
        span: Span,
    ) -> Result<Value> {
        let mut fields = contract
            .fields()
            .ok_or_else(|| f.fail("expected a guest record"))?
            .clone();
        if profile {
            fields.insert("principal".into(), Field::new(Ty::Principal));
            fields.insert("displayName".into(), Field::new(Ty::String));
        }
        let names = fields.keys().cloned().collect::<Vec<_>>();
        let ty = self.scalar(&Ty::Record(fields.into()))?;
        let collection = match self.plan.types[v.ty.0 as usize] {
            TypeDef::Array { element } if !profile && element == ty => return Ok(v),
            TypeDef::Array { element }
                if !profile
                    && matches!(
                        self.plan.types[element.0 as usize],
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. }
                        }
                    ) =>
            {
                Some(self.record_type(
                    vec!["id".into(), "fields".into()],
                    [(0, field_type(element)), (1, field_type(ty))].into(),
                ))
            }
            _ => None,
        };
        let project = |this: &mut Self, inner: &mut Frame, item: Value| {
            let values = names
                .iter()
                .map(|name| this.member(inner, item.clone(), name, span))
                .collect::<Result<Vec<_>>>()?;
            let fields = this.value_record(inner, ty, &values);
            Ok::<_, Error>(if let Some(wrapper) = collection {
                this.value_record(inner, wrapper, &[item, fields])
            } else {
                fields
            })
        };
        if matches!(self.plan.types[v.ty.0 as usize], TypeDef::Array { .. }) {
            return self.map_values(f, v, collection.unwrap_or(ty), project);
        }
        project(self, f, v)
    }

    fn guest_event(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
        name: &str,
    ) -> Result<EventBinding> {
        if let Some(Binding::Field(key)) = self.binding(f, e)
            && let Some(slot) = self.state.get(&key)
            && let (Some(input), Some(field)) = (slot.writable, slot.field)
        {
            let column = &self.plan.relations[&slot.relation].fields[&field];
            if column.storage == StorageClass::Presence {
                return Err(f.fail("bind a presence field to a guest presence member"));
            }
            let argument_row_type = self.ty(TypeDef::Row {
                fields: [(FieldId(0), column.ty.clone())].into(),
            });
            self.unpredicted(f, e.span());
            return Ok(EventBinding {
                target: EventBindingTarget::FieldRef {
                    reference: commonfabric_core_ir::plan::Binding::Input { input },
                },
                argument_row_type,
                arguments: [(
                    FieldId(0),
                    EventArgument::Payload {
                        name: "value".into(),
                    },
                )]
                .into(),
                lookups: vec![],
                session_reads: Set::new(),
                prediction: Prediction::ConfirmedOnly,
            });
        }
        let event = self.event(f, p, e, &name.into())?;
        if let EventBindingTarget::Handler { handler } = event.target
            && (self.reviewable(handler)
                || self.plan.interface.trusted_actions.contains_key(&handler))
        {
            return Err(f.fail("a guest cannot perform a trusted action"));
        }
        Ok(event)
    }

    pub(super) fn guest(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        x: &'a JSXElement<'a>,
        mut frame: GuestFrame,
        contract: &Ty,
    ) -> Result<TemplateNode> {
        let sections = contract.fields().unwrap();
        let members = |section: &str| sections.get(section).and_then(|v| v.ty.fields());
        let mut events = Map::new();
        p.nodes += 1;
        let name = x.opening_element.name.span();
        self.record_place(&f.file, "a guest", name)?;
        for item in &x.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = item else {
                return Err(f.fail("name each guest attribute"));
            };
            let JSXAttributeName::Identifier(id) = &a.name else {
                return Err(f.fail("invalid guest attribute"));
            };
            let key = id.name.as_str();
            let expr = |f: &Frame| match &a.value {
                Some(JSXAttributeValue::ExpressionContainer(e)) => e
                    .expression
                    .as_expression()
                    .ok_or_else(|| f.fail("expected a guest expression")),
                _ => Err(f.fail("expected a guest expression")),
            };
            if let Some((name, field)) = members("verbs")
                .and_then(|verbs| verbs.iter().find(|(n, _)| verb_attribute(n) == key))
            {
                let binding = self.guest_event(f, p, expr(f)?, name)?;
                if matches!(field.ty, Ty::Void | Ty::Undefined) {
                    let ty = self.ty(TypeDef::Unit);
                    frame.bindings.push(GuestBinding {
                        kind: "empty".into(),
                        name: name.as_str().into(),
                        ty,
                        shape: self.value_shape(f, ty, "".into(), true)?,
                        hole: None,
                    });
                    events.insert(name.as_str().into(), binding);
                    continue;
                }
                let ty = binding.argument_row_type;
                let TypeDef::Row { fields } = &self.plan.types[ty.0 as usize] else {
                    return Err(f.fail("invalid guest event row"));
                };
                let mut shape = ValueShape {
                    kind: "record".into(),
                    name: "".into(),
                    fields: vec![],
                };
                for (id, def) in fields {
                    let Some(EventArgument::Payload { name }) = binding.arguments.get(id) else {
                        return Err(f.fail("bind the guest event payload directly"));
                    };
                    let shape_field = if matches!(
                        self.plan.types[def.ty.0 as usize],
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. }
                        }
                    ) {
                        if def.optional {
                            return Err(f.fail("a guest row argument must be a required field"));
                        }
                        ValueShape {
                            name: name.clone(),
                            kind: "ref".into(),
                            fields: vec![],
                        }
                    } else {
                        self.value_shape(f, def.ty, name.clone(), true)?
                    };
                    shape.fields.push(shape_field);
                }
                let kind = if field.ty.fields().is_none()
                    || matches!(binding.target, EventBindingTarget::FieldRef { .. })
                {
                    "scalar"
                } else {
                    "verb"
                };
                frame.bindings.push(GuestBinding {
                    kind: kind.into(),
                    name: name.as_str().into(),
                    ty,
                    shape,
                    hole: None,
                });
                events.insert(name.as_str().into(), binding);
            } else if members("presence").is_some_and(|m| m.contains_key(key)) {
                let e = expr(f)?;
                let (field, _, trace) = self.presence_field(f, e)?;
                let Some(Binding::Field(name)) = self.binding(f, e) else {
                    return Err(f.fail("expected a presence field"));
                };
                // The read slot's query serves present(). Keep the numbered
                // projection separate when the same view uses both forms.
                let writable = self.state[&name]
                    .writable
                    .ok_or_else(|| f.fail("expected writable presence"))?;
                let query = QueryId(writable.0);
                let element = self.room_entry_type(&field, true);
                self.presence_query(query, field, element);
                let ty = self.ty(TypeDef::Array { element });
                let v = f.push(
                    ty,
                    Operation::Query {
                        query,
                        arguments: vec![],
                        cardinality: Cardinality::Many,
                    },
                    trace,
                );
                self.guest_value(f, p, &mut frame, "presence", key, v)?;
                events.insert(key.into(), self.presence_event(f, &name, e.span(), false)?);
                events.insert(
                    format!("clear:{key}").as_str().into(),
                    self.presence_event(f, &name, e.span(), true)?,
                );
            } else if matches!(key, "self" | "participants") {
                if key == "participants" {
                    let element = self.space_member_type();
                    let ty = self.ty(TypeDef::Array { element });
                    let viewer = f
                        .context
                        .get("viewer")
                        .ok_or_else(|| f.fail("missing guest viewer"))?
                        .id;
                    let v = f.push(
                        ty,
                        Operation::Library {
                            op: LibraryOpId::VIEWER_MEMBERS,
                            arguments: vec![viewer],
                            regex: None,
                        },
                        [self.influence(f, "members", a.span, None, true)].into(),
                    );
                    self.guest_value(f, p, &mut frame, key, key, v)?;
                }
                if a.value.is_some() {
                    let value = self.expr(f, expr(f)?)?;
                    let v = self.guest_record(f, value, &sections[key].ty, true, a.span)?;
                    let kind = if key == "self" {
                        key
                    } else {
                        "participantProfiles"
                    };
                    self.guest_value(f, p, &mut frame, kind, kind, v)?;
                } else if key == "self" {
                    let ty = self.ty(TypeDef::Unit);
                    frame.bindings.push(GuestBinding {
                        kind: key.into(),
                        name: key.into(),
                        ty,
                        shape: self.value_shape(f, ty, "".into(), true)?,
                        hole: None,
                    });
                }
            } else {
                let mut v = if let Some(JSXAttributeValue::StringLiteral(s)) = &a.value {
                    self.literal(
                        f,
                        TypeDef::String,
                        Literal::String {
                            value: crate::frontend::jsx_attribute(s),
                        },
                    )
                } else {
                    self.expr(f, expr(f)?)?
                };
                let mut kind = "attribute";
                if let Some(field) = members("inputs").and_then(|inputs| inputs.get(key)) {
                    kind = "input";
                    let item = if let Ty::Array(t, _) = &field.ty {
                        t.as_ref()
                    } else {
                        &field.ty
                    };
                    if item.fields().is_some() {
                        if let TypeDef::Array { element } = self.plan.types[v.ty.0 as usize]
                            && matches!(
                                self.plan.types[element.0 as usize],
                                TypeDef::Reference {
                                    kind: RefKind::RowRef { .. }
                                }
                            )
                        {
                            kind = "collection";
                        }
                        v = self.guest_record(f, v, item, false, a.span)?;
                    }
                }
                self.guest_value(f, p, &mut frame, kind, key, v)?;
            }
        }
        // Resolve the source after all attributes, since a verb can precede its collection.
        let mut collections = Map::new();
        for b in &frame.bindings {
            if b.kind.index_key() == b"collection"
                && let Some(hole) = b.hole
                && let TypeDef::Array { element } = self.plan.types[b.ty.0 as usize]
                && let TypeDef::Record { fields } = &self.plan.types[element.0 as usize]
            {
                collections
                    .entry(fields[&0].ty)
                    .and_modify(|source| *source = None)
                    .or_insert(Some(p.holes[&hole].field));
            }
        }
        for event in events.values_mut() {
            let TypeDef::Row { fields } = &self.plan.types[event.argument_row_type.0 as usize]
            else {
                return Err(f.fail("invalid guest event row"));
            };
            for (id, arg) in &mut event.arguments {
                let EventArgument::Payload { name } = arg else {
                    continue;
                };
                let ty = fields[id].ty;
                if matches!(
                    self.plan.types[ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                ) {
                    let collection = collections.get(&ty).copied().flatten().ok_or_else(|| {
                        f.fail("bind exactly one matching collection for the guest row argument")
                    })?;
                    *arg = EventArgument::GuestRow {
                        name: name.clone(),
                        collection,
                    };
                }
            }
        }
        let trace: Trace = frame
            .bindings
            .iter()
            .filter_map(|b| b.hole)
            .flat_map(|id| p.values[p.holes[&id].field.0 as usize].1.trace.clone())
            .collect();
        for event in events.values() {
            if let EventBindingTarget::FieldRef {
                reference: commonfabric_core_ir::plan::Binding::Input { input },
            } = event.target
            {
                let (name, slot) = self
                    .state
                    .iter()
                    .find(|(_, slot)| slot.writable == Some(input))
                    .ok_or_else(|| f.fail("missing guest field"))?;
                let relation = &self.plan.relations[&slot.relation];
                let field = slot.field.ok_or_else(|| f.fail("expected a guest field"))?;
                let mut write = self.write_flow(
                    f,
                    x.span,
                    name,
                    trace.clone(),
                    &relation.policies,
                    Some(&relation.fields[&field]),
                );
                write.observes_replaced = self.plan.observes_replaced(slot.relation, field);
                self.guest_writes.push(write);
            }
            if let EventBindingTarget::Handler { handler } = event.target {
                let function = self.plan.handlers[&handler].function;
                for sink in self
                    .sinks
                    .iter()
                    .filter(|s| s.write && s.site.function == function)
                {
                    let mut guest_write = sink.clone();
                    guest_write.value.extend(trace.iter().cloned());
                    self.guest_writes.push(guest_write);
                }
            }
        }
        let list = |names: Vec<&Text>| match names.as_slice() {
            [] => "nothing".to_string(),
            names => names
                .iter()
                .map(|name| format!("`{}`", String::from_utf16_lossy(&name.to_utf16())))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let bindings = list(frame.bindings.iter().map(|b| &b.name).collect());
        let grants = list(frame.grants.iter().collect());
        self.notice(
            &f.file,
            x.span,
            "PLAN-104",
            &format!("The view gives this guest {bindings}. Its grants are {grants}."),
        );
        Ok(TemplateNode::Guest {
            frame: Box::new(frame),
            events,
        })
    }
}
