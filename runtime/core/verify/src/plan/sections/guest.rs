//! PLAN-104 verifies the bridge's projection and its callable event surface.

use super::*;

fn path(name: &Text) -> bool {
    let bytes = name.index_key();
    bytes.len() <= 1024
        && str::from_utf8(bytes).is_ok()
        && !bytes
            .iter()
            .any(|b| matches!(b, 0 | b'\\' | b':' | b'?' | b'#'))
        && bytes
            .split(|b| *b == b'/')
            .all(|s| !matches!(s, b"" | b"." | b".."))
}

impl Schema<'_> {
    pub(super) fn guest(
        &self,
        scene: &Scene<'_>,
        row: TypeId,
        frame: &GuestFrame,
        events: &PlanTable<Text, EventBinding>,
        bound: &mut PlanKeys<HandlerId>,
    ) -> Check {
        let template = scene.template;
        require(
            frame.version == 1 && frame.grants.len() <= 3 && frame.assets.len() <= 4094,
            InvalidTemplate,
        )?;
        for (i, grant) in frame.grants.iter().enumerate() {
            require(
                matches!(
                    grant.index_key(),
                    b"gamepad" | b"pointer-lock" | b"autoplay"
                ) && !frame.grants[..i].contains(grant),
                InvalidTemplate,
            )?;
        }
        let mut files = PlanKeys::new();
        let mut paths = PlanKeys::new();
        let mut size = 0u64;
        for (i, file) in [&frame.document, &frame.script]
            .into_iter()
            .chain(&frame.assets)
            .enumerate()
        {
            let spec = file.specifier.index_key();
            size += u64::from(file.size);
            require(
                path(&file.specifier)
                    && files.insert(file.specifier.clone())
                    && file.hash != [0; 32]
                    && size <= 4 << 20
                    && file.media_type.index_key() == guest_media_type(spec).as_bytes()
                    && if i < 2 {
                        file.path.index_key().is_empty()
                    } else {
                        path(&file.path)
                            && paths.insert(file.path.clone())
                            && spec
                                .strip_suffix(file.path.index_key())
                                .is_some_and(|s| s.ends_with(b"/"))
                    },
                InvalidTemplate,
            )?;
        }
        let mut collections = PlanTable::new();
        let mut row_arguments = Vec::new();
        let mut keys = PlanKeys::new();
        let mut count = 0;
        for b in &frame.bindings {
            require(
                !b.name.index_key().is_empty() && keys.insert(b.name.clone()),
                InvalidTemplate,
            )?;
            let kind = b.kind.index_key();
            if let Some(id) = b.hole {
                let hole = template.holes.get(&id).ok_or(UnknownHole(id))?;
                require(
                    hole.ty == b.ty
                        && matches!(&hole.sink,SinkClass::ComponentProperty{property} if property.index_key()==b"guest"),
                    InvalidTemplate,
                )?;
            }
            let ty = self.ty(b.ty)?;
            if kind == b"collection" {
                let TypeDef::Array { element } = ty else {
                    return Err(InvalidTemplate);
                };
                let TypeDef::Record { fields } = self.ty(*element)? else {
                    return Err(InvalidTemplate);
                };
                let id = fields.get(&0).ok_or(InvalidTemplate)?;
                let data = fields.get(&1).ok_or(InvalidTemplate)?;
                require(
                    fields.len() == 2
                        && !id.optional
                        && !data.optional
                        && matches!(
                            self.ty(id.ty)?,
                            TypeDef::Reference {
                                kind: RefKind::RowRef { .. }
                            }
                        )
                        && matches!(self.ty(data.ty)?, TypeDef::Record { .. }),
                    InvalidTemplate,
                )?;
                let hole = b.hole.ok_or(InvalidTemplate)?;
                if let Some(source) = collections.get_mut(&id.ty) {
                    *source = None;
                } else {
                    collections.insert(id.ty, Some(template.holes[&hole].field));
                }
                self.value_shape(&b.shape, self.ty(data.ty)?, 0, true)?;
                continue;
            }
            require(
                !matches!(ty, TypeDef::Row { .. })
                    || matches!(kind, b"verb" | b"scalar" | b"empty"),
                InvalidTemplate,
            )?;
            self.value_shape(&b.shape, ty, 0, true)?;
            match kind {
                b"input" if b.hole.is_some() => {}
                b"attribute"
                    if b.hole.is_some()
                        && matches!(
                            b.name.index_key(),
                            b"title" | b"aria-label" | b"aria-describedby"
                        )
                        && matches!(ty, TypeDef::String) => {}
                b"self" if b.name.index_key() == b"self" => {
                    require(
                        if b.hole.is_some() {
                            profile(&b.shape)
                        } else {
                            matches!(ty, TypeDef::Unit)
                        },
                        InvalidTemplate,
                    )?;
                }
                b"participants" if b.name.index_key() == b"participants" && b.hole.is_some() => {
                    require(
                        matches!(b.shape.fields.as_slice(),[s] if b.shape.kind.index_key()==b"array" && s.fields.iter().any(|f|f.name.index_key()==b"subject" && f.kind.index_key()==b"optional" && f.fields.first().is_some_and(|v|v.kind.index_key()==b"principal")) && field(s,b"role",b"literal")),
                        InvalidTemplate,
                    )?;
                }
                b"participantProfiles"
                    if b.name.index_key() == b"participantProfiles" && b.hole.is_some() =>
                {
                    require(
                        matches!(b.shape.fields.as_slice(),[s] if b.shape.kind.index_key()==b"array" && profile(s)),
                        InvalidTemplate,
                    )?;
                }
                b"verb" | b"empty" | b"scalar" | b"presence" => {
                    count += 1;
                    let event = events.get(&b.name).ok_or(InvalidEventBinding)?;
                    require(
                        matches!(
                            event.target,
                            EventBindingTarget::Handler { .. }
                                | EventBindingTarget::FieldRef { .. }
                        ) && event.arguments.values().all(|v| {
                            if kind == b"empty" {
                                matches!(
                                    v,
                                    EventArgument::Column { .. } | EventArgument::Constant { .. }
                                )
                            } else {
                                matches!(
                                    v,
                                    EventArgument::Payload { .. } | EventArgument::GuestRow { .. }
                                )
                            }
                        }),
                        InvalidEventBinding,
                    )?;
                    self.event_binding(scene, event, row, bound, EventSource::Guest)?;
                    if kind == b"empty" {
                        require(
                            b.hole.is_none()
                                && matches!(ty, TypeDef::Unit)
                                && matches!(event.target, EventBindingTarget::Handler { .. }),
                            InvalidEventBinding,
                        )?;
                        continue;
                    }
                    let fields = self.row(event.argument_row_type)?;
                    let shape = if kind == b"presence" {
                        count += 1;
                        let name =
                            str::from_utf8(b.name.index_key()).map_err(|_| InvalidTemplate)?;
                        let clear = events
                            .get(&Text::from(format!("clear:{name}").as_str()))
                            .ok_or(InvalidEventBinding)?;
                        self.event_binding(scene, clear, row, bound, EventSource::Guest)?;
                        require(
                            clear.prediction == Prediction::SessionLocal
                                && clear.arguments.is_empty()
                                && self.row(clear.argument_row_type)?.is_empty()
                                && self.guest_room(template, event)?
                                    == self.guest_room(template, clear)?,
                            InvalidEventBinding,
                        )?;
                        let [entry] = b.shape.fields.as_slice() else {
                            return Err(InvalidTemplate);
                        };
                        require(
                            b.hole.is_some()
                                && b.shape.kind.index_key() == b"array"
                                && entry.fields.len() == 4
                                && field(entry, b"number", b"number")
                                && field(entry, b"own", b"boolean")
                                && field(entry, b"principal", b"principal")
                                && event.prediction == Prediction::SessionLocal,
                            InvalidTemplate,
                        )?;
                        entry
                            .fields
                            .iter()
                            .find(|f| f.name.index_key() == b"value")
                            .ok_or(InvalidTemplate)?
                    } else {
                        require(
                            b.hole.is_none()
                                && b.ty == event.argument_row_type
                                && (kind != b"scalar" || fields.len() == 1),
                            InvalidEventBinding,
                        )?;
                        &b.shape
                    };
                    let record = shape.kind.index_key() == b"record";
                    require(
                        event.arguments.len() == fields.len()
                            && fields.len() == if record { shape.fields.len() } else { 1 },
                        InvalidEventBinding,
                    )?;
                    for (i, (&id, def)) in fields.iter().enumerate() {
                        let arg = if record { &shape.fields[i] } else { shape };
                        let name = if record {
                            arg.name.index_key()
                        } else {
                            b"value"
                        };
                        match event.arguments.get(&id) {
                            Some(EventArgument::GuestRow {
                                name: key,
                                collection,
                            }) => {
                                require(
                                    kind == b"verb"
                                        && key.index_key() == name
                                        && arg.kind.index_key() == b"ref",
                                    InvalidEventBinding,
                                )?;
                                row_arguments.push((*collection, def.ty));
                            }
                            Some(EventArgument::Payload { name: key })
                                if key.index_key() == name =>
                            {
                                self.value_shape(arg, self.ty(def.ty)?, 0, true)?;
                            }
                            _ => return Err(InvalidEventBinding),
                        }
                    }
                }
                _ => return Err(InvalidTemplate),
            }
        }
        for (column, ty) in row_arguments {
            require(
                collections.get(&ty) == Some(&Some(column)),
                InvalidEventBinding,
            )?;
        }
        require(count == events.len(), InvalidEventBinding)
    }

    fn guest_room(&self, template: &TemplateDef, event: &EventBinding) -> Check<InputId> {
        let EventBindingTarget::Handler { handler } = event.target else {
            return Err(InvalidEventBinding);
        };
        let def = self.handler(handler)?;
        let effects = &def.effects;
        require(
            effects.writes_through_parameters.len() == 1
                && effects.writes.is_empty()
                && effects.creates.is_empty()
                && effects.removes.is_empty(),
            InvalidEventBinding,
        )?;
        let parameter = effects
            .writes_through_parameters
            .keys()
            .next()
            .ok_or(InvalidEventBinding)?;
        let input = *def.state.get(parameter).ok_or(InvalidEventBinding)?;
        let reference = self.plan.inputs.get(&input).ok_or(InvalidEventBinding)?;
        let RefKind::Writable { row_type, field } = self.reference(reference.ty)? else {
            return Err(InvalidEventBinding);
        };
        let rooms = self.presence(self.view(template.view)?.query)?;
        self.charge(rooms.len())?;
        require(
            rooms.iter().any(|room| {
                room.field == *field
                    && self
                        .relation(room.relation)
                        .is_ok_and(|relation| relation.row_type == *row_type)
            }),
            InvalidEventBinding,
        )?;
        Ok(input)
    }

    /// Matches a shape to its plan type. A guest accepts a closed set of types.
    /// A component property may hold any type, and `value` leaves a part as it is.
    pub(super) fn value_shape(
        &self,
        s: &ValueShape,
        ty: &TypeDef,
        depth: u32,
        guest: bool,
    ) -> Check {
        self.charge(1)?;
        let children = &s.fields;
        // The browser decoder reads 32 levels of shapes. Children add a level.
        require(
            depth + u32::from(!children.is_empty()) < 32,
            InvalidTemplate,
        )?;
        if !guest && s.kind.index_key() == b"value" {
            return require(children.is_empty(), InvalidTemplate);
        }
        let kind = match ty {
            TypeDef::String => "string",
            TypeDef::Number => "number",
            TypeDef::Int => "bigint",
            TypeDef::Bool => "boolean",
            TypeDef::Bytes => "bytes",
            TypeDef::Blob => "blob",
            TypeDef::Principal => "principal",
            TypeDef::Unit => "undefined",
            TypeDef::Record { fields } => {
                require(fields.len() == children.len(), InvalidTemplate)?;
                for (&id, field) in fields {
                    let child = children.get(id as usize).ok_or(InvalidTemplate)?;
                    let (item, depth) = if field.optional {
                        require(
                            child.kind.index_key() == b"optional" && child.fields.len() == 1,
                            InvalidTemplate,
                        )?;
                        (&child.fields[0], depth + 2)
                    } else {
                        (child, depth + 1)
                    };
                    self.value_shape(item, self.ty(field.ty)?, depth, guest)?;
                }
                "record"
            }
            TypeDef::Row { fields } if guest => {
                require(fields.len() == children.len(), InvalidTemplate)?;
                for (child, field) in children.iter().zip(fields.values()) {
                    if matches!(
                        self.ty(field.ty)?,
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. }
                        }
                    ) {
                        require(
                            child.kind.index_key() == b"ref" && child.fields.is_empty(),
                            InvalidTemplate,
                        )?;
                    } else {
                        self.value_shape(child, self.ty(field.ty)?, depth + 1, guest)?;
                    }
                }
                "record"
            }
            TypeDef::Array { element } | TypeDef::Optional { value: element } => {
                let [child] = children.as_slice() else {
                    return Err(InvalidTemplate);
                };
                self.value_shape(child, self.ty(*element)?, depth + 1, guest)?;
                if matches!(ty, TypeDef::Array { .. }) {
                    "array"
                } else {
                    "optional"
                }
            }
            TypeDef::Enum { cases } => {
                require(
                    cases.len() == children.len()
                        && cases
                            .values()
                            .zip(children)
                            .all(|(name, c)| *name == c.name && c.fields.is_empty()),
                    InvalidTemplate,
                )?;
                "literal"
            }
            // A component tells a principal from the text of another case by
            // the tag, so the shape must leave that union as it is.
            TypeDef::Union { cases }
                if !guest
                    && (!cases
                        .values()
                        .any(|ty| self.ty(*ty).is_ok_and(|ty| *ty == TypeDef::Principal))
                        || (cases.len() == 2
                            && cases
                                .values()
                                .any(|ty| self.ty(*ty).is_ok_and(|ty| *ty == TypeDef::Bool)))) =>
            {
                require(cases.len() == children.len(), InvalidTemplate)?;
                for (&tag, ty) in cases {
                    let child = children.get(tag as usize).ok_or(InvalidTemplate)?;
                    self.value_shape(child, self.ty(*ty)?, depth + 1, guest)?;
                }
                "union"
            }
            _ => return Err(InvalidTemplate),
        };
        if kind == "record" {
            let mut names = PlanKeys::new();
            for child in children {
                require(
                    !child.name.index_key().is_empty() && names.insert(child.name.clone()),
                    InvalidTemplate,
                )?;
            }
        }
        require(
            s.kind.index_key() == kind.as_bytes()
                && (matches!(kind, "array" | "optional" | "record" | "literal" | "union")
                    || children.is_empty()),
            InvalidTemplate,
        )
    }
}
fn field(s: &ValueShape, name: &[u8], kind: &[u8]) -> bool {
    s.fields
        .iter()
        .any(|f| f.name.index_key() == name && f.kind.index_key() == kind)
}
fn profile(s: &ValueShape) -> bool {
    s.kind.index_key() == b"record"
        && field(s, b"principal", b"principal")
        && field(s, b"displayName", b"string")
}
