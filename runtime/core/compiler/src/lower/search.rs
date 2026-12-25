//! Lowers the functions of the authoring module that the operation library
//! computes. For a search it projects the keys, invokes the profile ranker and
//! joins positions to their original rows. Query operators also need the
//! position for identity.
use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;

/// Where a ranker gets its rows and their searched fields.
pub(super) enum Ranker {
    /// Both are arrays of the function that calls it. The result has no positions.
    Snapshot,
    /// The rows are those of a query's node, and the ranker computes the fields.
    Query,
    /// An index gives the fields of each row of a query's node.
    Index(Value),
}

pub(super) fn options<'a>(
    f: &Frame,
    e: &'a Expression<'a>,
) -> Result<Map<String, &'a Expression<'a>>> {
    let Expression::ObjectExpression(o) = e.get_inner_expression() else {
        return Err(f.fail("use literal search options"));
    };
    let mut options = Map::new();
    for p in &o.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            return Err(f.fail("name the search option"));
        };
        let key = p
            .key
            .static_name()
            .filter(|_| !p.computed)
            .ok_or_else(|| f.fail("expected a named option"))?;
        if options
            .insert(key.into_owned(), p.value.get_inner_expression())
            .is_some()
        {
            return Err(f.fail("duplicate search option"));
        }
    }
    Ok(options)
}

impl<'a> Lower<'a, '_> {
    /// A tuple has no field names, so it does not share the type of a record
    /// that has some.
    pub(super) fn layout(&mut self, fields: &[TypeId]) -> TypeId {
        let fields = (0..).zip(fields.iter().map(|&ty| field_type(ty))).collect();
        let layout = TypeDef::Record { fields };
        let types = (0..).map(TypeId).zip(&self.plan.types);
        for (id, ty) in types {
            if *ty == layout && !self.names.contains_key(&id) {
                return id;
            }
        }
        let id = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(layout);
        id
    }

    pub(super) fn value_record(&self, f: &mut Frame, ty: TypeId, values: &[Value]) -> Value {
        let fields = values
            .iter()
            .enumerate()
            .map(|(i, v)| RecordEntry {
                field: i as u32,
                value: v.id,
            })
            .collect();
        let trace = values
            .iter()
            .flat_map(|v| v.trace.iter().cloned())
            .collect();
        let record = f.push(ty, Operation::RecordNew { fields }, trace);
        for (i, value) in values.iter().enumerate() {
            f.store(
                &record.allocations,
                function::Projection::Field(i as u32),
                &value.allocations,
            );
        }
        record
    }

    pub(super) fn map_values(
        &mut self,
        f: &mut Frame,
        source: Value,
        element: TypeId,
        mut map: impl FnMut(&mut Self, &mut Frame, Value) -> Result<Value>,
    ) -> Result<Value> {
        let array = self.ty(TypeDef::Array { element });
        let out = f.push(
            array,
            Operation::ArrayNew { elements: vec![] },
            Trace::new(),
        );
        Ok(self
            .iterate(f, source, Some(out.clone()), |this, inner, item| {
                let v = map(this, inner, item)?;
                inner.store(
                    &out.allocations,
                    function::Projection::Element,
                    &v.allocations,
                );
                inner.push(
                    this.ty(TypeDef::Int),
                    Operation::ArrayPush {
                        array: out.id,
                        value: v.id,
                    },
                    v.trace.clone(),
                );
                Ok(v.trace)
            })?
            .unwrap())
    }

    // Recognize direct projections by symbol so a captured row with the
    // same field name cannot be mistaken for the candidate.
    pub(super) fn direct_key(
        &self,
        file: &str,
        key: &'a Expression<'a>,
    ) -> Option<&'a Expression<'a>> {
        let Expression::ArrowFunctionExpression(arrow) = key.get_inner_expression() else {
            return None;
        };
        let body = Body::arrow(arrow);
        let [param] = body.params.items.as_slice() else {
            return None;
        };
        let row = param.pattern.get_binding_identifier()?.symbol_id.get()?;
        if body.body.statements.len() != 1 {
            return None;
        }
        let direct = |expr: &Expression| {
            let Expression::StaticMemberExpression(member) = expr.get_inner_expression() else {
                return false;
            };
            matches!(member.object.get_inner_expression(),Expression::Identifier(id)
                if self.graph.sources[file].refs.get(&id.span.start)==Some(&row))
        };
        let key = body.returned()?.get_inner_expression();
        match key {
            Expression::ArrayExpression(fields)
                if !fields.elements.is_empty()
                    && fields
                        .elements
                        .iter()
                        .all(|field| field.as_expression().is_some_and(direct)) =>
            {
                Some(key)
            }
            _ if direct(key) => Some(key),
            _ => None,
        }
    }

    fn set_index(&mut self, f: &mut Frame, local: LocalId, value: ValueId) -> Result<()> {
        let mut arm = self.branch_frame(f, 0)?;
        let unit = self.literal(&mut arm, TypeDef::Unit, Literal::Unit);
        arm.effect(Operation::LocalSet { local, value });
        f.push(
            unit.ty,
            Operation::Block {
                arm: Box::new(arm.arm(unit.ty, Some(unit.id))),
            },
            Trace::new(),
        );
        Ok(())
    }

    // The posting index verifies this map's control flow before substituting
    // stored keys and spans. Its VM fallback must produce the same records.
    fn rank_map(
        &mut self,
        f: &mut Frame,
        source: Value,
        element: TypeId,
        indexed: bool,
        mut map: impl FnMut(&mut Self, &mut Frame, Value) -> Result<Value>,
    ) -> Result<Value> {
        if !indexed {
            return self.map_values(f, source, element, map);
        }
        let TypeDef::Array { element: input } = self.plan.types[source.ty.0 as usize] else {
            return Err(f.fail("expected rank inputs"));
        };
        let int = self.ty(TypeDef::Int);
        let unit = self.ty(TypeDef::Unit);
        let locals = &mut self.plan.functions[f.id.0 as usize].locals;
        let local = LocalId(locals.len() as u32);
        locals.push(int);
        let array = self.ty(TypeDef::Array { element });
        let mut out = f.push(
            array,
            Operation::ArrayNew { elements: vec![] },
            source.trace.clone(),
        );
        let len = f.push(int, Operation::ArrayLen { array: source.id }, Trace::new());
        let zero = self.literal(f, TypeDef::Int, Literal::Int { value: 0 });
        self.set_index(f, local, zero.id)?;
        let mut body = self.branch_frame(f, 0)?;
        body.block.result = Some(unit);
        let index = body.push(int, Operation::LocalGet { local }, Trace::new());
        let more = body.push(
            self.ty(TypeDef::Bool),
            Operation::IntCompare {
                op: Comparison::Less,
                left: index.id,
                right: len.id,
            },
            Trace::new(),
        );
        let mut yes = self.branch_frame(&body, 0)?;
        let item = yes.push(
            input,
            Operation::ArrayGet {
                array: source.id,
                index: index.id,
                out_of_range: OutOfRange::Fault,
            },
            source.trace,
        );
        let one = self.literal(&mut yes, TypeDef::Int, Literal::Int { value: 1 });
        let next = yes.push(
            int,
            Operation::IntArithmetic {
                op: Arithmetic::Add,
                left: index.id,
                right: one.id,
            },
            Trace::new(),
        );
        self.set_index(&mut yes, local, next.id)?;
        let value = map(self, &mut yes, item)?;
        out.trace.extend(value.trace);
        yes.push(
            int,
            Operation::ArrayPush {
                array: out.id,
                value: value.id,
            },
            Trace::new(),
        );
        let done = self.literal(&mut yes, TypeDef::Unit, Literal::Unit);
        let mut no = self.branch_frame(&body, 1)?;
        let leave = self.literal(&mut no, TypeDef::Unit, Literal::Unit);
        no.block.exit = Exit::Branch {
            target: Branch {
                kind: BranchKind::Leave,
                depth: 1,
                arguments: vec![leave.id],
            },
        };
        body.push(
            unit,
            Operation::If {
                condition: more.id,
                yes: Box::new(yes.arm(unit, Some(done.id))),
                no: Box::new(no.arm(unit, None)),
            },
            Trace::new(),
        );
        let initial = (0..f.types.len() as u32).map(ValueId).collect::<Vec<_>>();
        body.block.exit = Exit::Branch {
            target: Branch {
                kind: BranchKind::Continue,
                depth: 0,
                arguments: initial.clone(),
            },
        };
        f.push(
            unit,
            Operation::Loop {
                initial,
                body: Box::new(body.block),
            },
            Trace::new(),
        );
        Ok(out)
    }

    pub(super) fn presence_field(
        &self,
        f: &Frame,
        e: &Expression,
    ) -> Result<(FieldUse, QueryId, Trace)> {
        let Some(Binding::Field(name)) = self.binding(f, e) else {
            return Err(f.fail("expected a presence field"));
        };
        let slot = self
            .state
            .get(&name)
            .ok_or_else(|| f.fail("unknown presence field"))?;
        let field = slot
            .field
            .ok_or_else(|| f.fail("expected a presence field"))?;
        let def = &self.plan.relations[&slot.relation].fields[&field];
        if def.storage != StorageClass::Presence {
            return Err(f.fail("expected a presence field"));
        }
        Ok((
            FieldUse {
                relation: slot.relation,
                field,
            },
            QueryId(slot.input.0),
            [self.influence(f, &name, e.span(), def.floor, true)].into(),
        ))
    }

    pub(super) fn presence_type(&mut self, field: &FieldUse) -> TypeId {
        self.room_entry_type(field, false)
    }

    pub(super) fn room_entry_type(&mut self, field: &FieldUse, numbered: bool) -> TypeId {
        let value = self.plan.relations[&field.relation].fields[&field.field]
            .ty
            .ty;
        let own = self.ty(TypeDef::Bool);
        let principal = self.ty(TypeDef::Principal);
        let mut names = vec!["own".into(), "principal".into(), "value".into()];
        let mut fields: Map<_, _> = [
            (0, field_type(own)),
            (1, field_type(principal)),
            (2, field_type(value)),
        ]
        .into();
        if numbered {
            names.push("number".into());
            fields.insert(3, field_type(self.ty(TypeDef::Number)));
        }
        self.record_type(names, fields)
    }

    pub(super) fn space_member_type(&mut self) -> TypeId {
        let role = self.ty(viewer_role_type());
        let subject = self.ty(TypeDef::Principal);
        self.record_type(
            vec!["role".into(), "subject".into()],
            [
                (0, field_type(role)),
                (
                    1,
                    FieldType {
                        optional: true,
                        ..field_type(subject)
                    },
                ),
            ]
            .into(),
        )
    }

    pub(super) fn search(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        args: &[&'a Expression<'a>],
        name: &str,
    ) -> Result<Value> {
        if name == "present" {
            let (field, query, trace) = self.presence_field(f, args[0])?;
            let element = self.presence_type(&field);
            self.presence_query(query, field, element);
            return Ok(f.push(
                self.ty(TypeDef::Array { element }),
                Operation::Query {
                    query,
                    arguments: vec![],
                    cardinality: Cardinality::Many,
                },
                trace,
            ));
        }
        if matches!(name, "myRole" | "members") {
            let viewer = f.context.get("viewer").filter(|_| f.pure).map(|v| v.id);
            if name == "myRole" {
                viewer.ok_or_else(|| {
                    self.graph.error(
                        &f.file,
                        c.span,
                        "LANG-125",
                        "myRole is available only in views and derived values",
                    )
                })?;
            }
            let mut trace = Trace::new();
            trace.insert(self.influence(
                f,
                if name == "myRole" {
                    "viewer"
                } else {
                    "members"
                },
                c.span,
                None,
                true,
            ));
            let reference = if let [arg] = args {
                match self.binding(f, arg) {
                    Some(Binding::Row(_, id)) => Some(id),
                    _ => {
                        let value = self.expr(f, arg)?;
                        let value = self.present(f, value)?;
                        let value = if self.is_instance(value.ty) {
                            self.instance(f, value)?.0
                        } else {
                            value
                        };
                        trace.extend(value.trace);
                        Some(value.id)
                    }
                }
            } else {
                None
            };
            if name == "members" {
                let element = self.space_member_type();
                let ty = self.ty(TypeDef::Array { element });
                return Ok(f.push(
                    ty,
                    Operation::Library {
                        op: if viewer.is_some() {
                            LibraryOpId::VIEWER_MEMBERS
                        } else {
                            LibraryOpId::SPACE_MEMBERS
                        },
                        arguments: viewer.into_iter().chain(reference).collect(),
                        regex: None,
                    },
                    trace,
                ));
            }
            let viewer = viewer.unwrap();
            let ty = self.ty(viewer_role_type());
            return Ok(f.push(ty, Operation::MyRole { viewer, reference }, trace));
        }
        if name == "principalOf" {
            let Expression::StringLiteral(literal) = args[1].get_inner_expression() else {
                return Err(f.fail("expected a literal principal kind"));
            };
            let kind = match literal.value.as_str() {
                "authored-by" => atom_kind::AUTHORED_BY,
                "authored-for" => atom_kind::AUTHORED_FOR,
                _ => atom_kind::REPRESENTS_PRINCIPAL,
            };
            let (source, names) = self.fields_of(f, args[0])?;
            let mut trace = source.trace.clone();
            let mut values = vec![];
            for name in names {
                let field = self.member(f, source.clone(), &name, args[0].span())?;
                trace.extend(field.trace);
                values.push(field.id);
            }
            if values.is_empty() {
                values.push(source.id);
            }
            let principal = self.ty(TypeDef::Principal);
            let result = self.optional(principal);
            return Ok(f.push(result, Operation::PrincipalOf { values, kind }, trace));
        }
        if matches!(
            name,
            "isReady" | "isUnavailable" | "isRefused" | "isSyncing"
        ) && let Some(member) = args[0].get_inner_expression().as_member_expression()
            && let Some((_, column)) = member.static_property_info()
            && matches!(
                self.graph.checked(&f.file, member.object().span()),
                Ok(Ty::Row(..) | Ty::Ref(_))
            )
            && !matches!(self.binding(f, member.object()), Some(Binding::Row(..)))
        {
            let link = self.expr(f, member.object())?;
            let relation = self.relation(link.ty)?;
            let field = FieldId(
                *self.lock.fields[&relation.0]
                    .active
                    .get(column)
                    .ok_or_else(|| f.fail("unknown reference field"))?,
            );
            let def = &self.plan.relations[&relation].fields[&field];
            let mut trace = link.trace;
            trace.insert(self.influence(f, column, member.span(), def.floor, true));
            let reason = match name {
                "isRefused" => Some(UnavailableReason::Refused),
                "isSyncing" => Some(UnavailableReason::Syncing),
                _ => None,
            };
            let boolean = self.ty(TypeDef::Bool);
            let probe = f.push(
                boolean,
                Operation::RowProbe {
                    relation,
                    row: link.id,
                    field,
                    reason,
                },
                trace,
            );
            return Ok(if name == "isReady" {
                f.push(boolean, Operation::Not { value: probe.id }, probe.trace)
            } else {
                probe
            });
        }
        if matches!(
            name,
            "isReady" | "isUnavailable" | "isRefused" | "isSyncing"
        ) {
            if matches!(name, "isRefused" | "isReady")
                && let Expression::CallExpression(call) = args[0].get_inner_expression()
                && matches!(self.graph.facts.calls.get(&(f.file.clone(), call.span.start, call.span.end)), Some((_,Ty::Author(name),_)) if name == "myRole" || name == "members")
            {
                let role = self.expr(f, args[0])?;

                let boolean = self.ty(TypeDef::Bool);
                let missing = f.push(
                    boolean,
                    Operation::Library {
                        op: LibraryOpId::UNAVAILABLE,
                        arguments: vec![role.id],
                        regex: None,
                    },
                    role.trace,
                );
                return Ok(if name == "isReady" {
                    f.push(boolean, Operation::Not { value: missing.id }, missing.trace)
                } else {
                    missing
                });
            }
            let syncing = name == "isSyncing";
            if (syncing || name == "isUnavailable")
                && !matches!(self.binding(f,args[0]),Some(Binding::Field(ref n)) if f.slots.contains_key(&format!("?{n}")))
            {
                let source = match args[0].get_inner_expression() {
                    Expression::Identifier(id) => self
                        .graph
                        .symbol(&f.file, id)
                        .and_then(|key| self.graph.initializer(&key))
                        .unwrap_or(args[0]),
                    e => e,
                };
                if let Some(m) = source.as_member_expression()
                    && matches!(
                        self.graph.checked(&f.file, m.object().span()),
                        Ok(Ty::Instance(_))
                    )
                {
                    if let Some((_, field)) = m.static_property_info()
                        && let Some(Binding::Field(input)) = self.binding(f, m.object())
                        && let Some(wrapper) = f.slots.get(&format!("?{input}.{field}"))
                    {
                        let wrapper = wrapper.id;
                        let mut missing = self.wish_guard(f, wrapper, name)?;
                        missing.trace.insert(self.influence(
                            f,
                            "availability",
                            source.span(),
                            None,
                            true,
                        ));
                        return Ok(missing);
                    }
                    let instance = self.expr(f, m.object())?;
                    let (member, interface) = self.instance(f, instance)?;
                    let (kind, field) = if let Some((_, name)) = m.static_property_info() {
                        let (&id, _) = self.plan.interface.requires[&interface]
                            .outputs
                            .iter()
                            .find(|(_, f)| f.name.current.index_key() == name.as_bytes())
                            .ok_or_else(|| f.fail("unknown export"))?;
                        let kind = if syncing {
                            LibraryOpId::MEMBER_SYNCING
                        } else {
                            LibraryOpId::MEMBER_UNAVAILABLE
                        };
                        (kind, id)
                    } else if !syncing
                        && matches!(source,Expression::ComputedMemberExpression(m) if matches!(&m.expression,Expression::Identifier(id) if self.graph.author(&f.file,id.span,"UI")))
                    {
                        (LibraryOpId::VIEW_UNAVAILABLE, ExportFieldId(0))
                    } else {
                        return Err(f.fail("check a named export"));
                    };
                    let op = LibraryOpId::member(kind, member.ty, field)
                        .ok_or_else(|| f.fail("member exceeds plan limits"))?;
                    let mut trace = member.trace;
                    trace.insert(self.influence(f, "availability", source.span(), None, true));
                    return Ok(f.push(
                        self.ty(TypeDef::Bool),
                        Operation::Library {
                            op,
                            arguments: vec![member.id],
                            regex: None,
                        },
                        trace,
                    ));
                }
                if syncing {
                    return Err(f.fail("check a member of a referenced instance"));
                }
                let arg = self.expr(f, args[0])?;
                return Ok(f.push(
                    self.ty(TypeDef::Bool),
                    Operation::Library {
                        op: LibraryOpId::UNAVAILABLE,
                        arguments: vec![arg.id],
                        regex: None,
                    },
                    arg.trace,
                ));
            }
            let Some(Binding::Field(field)) = self.binding(f, args[0]) else {
                return Err(f.fail("guard a wished input"));
            };
            let value = f
                .slots
                .get(&format!("?{field}"))
                .ok_or_else(|| f.fail("guard a wished input"))?
                .id;
            return self.wish_guard(f, value, name);
        }
        // RULING-PENDING(LABEL-92) Test what each value carries.
        if name == "hasIntegrity" {
            let hint = "test integrity in the body of a pattern or a handler";
            let requirement = self.required(f, c, hint)?;
            let (value, mut names) = self.fields_of(f, args[0])?;
            if names.is_empty() {
                names = self.record_fields(value.ty);
            }
            if names.is_empty() {
                return self.meets(f, &value, requirement, c.span);
            }
            let fields = names.into_iter().rev().map(|name| (value.clone(), name));
            let fields = fields.collect();
            let found = self.literal(f, TypeDef::Bool, Literal::Bool { value: false });
            return self.each_meets(f, fields, Some(found), requirement, c.span);
        }
        // RULING-PENDING(LABEL-92) Check evidence before the listing takes a value.
        if name == "requireIntegrity" {
            let value = self.expr(f, args[0])?;
            let requirement = self.required(f, c, "require integrity in a view")?;
            let meets = f.push(
                self.ty(TypeDef::Bool),
                Operation::LabelMeets {
                    value: value.id,
                    requirement,
                },
                value.trace.clone(),
            );
            return Ok(f.push(
                value.ty,
                Operation::RequireIntegrity {
                    value: value.id,
                    meets: meets.id,
                },
                value.trace,
            ));
        }
        if name == "sha256" {
            let bytes = self.method_operand(f, args[0])?;
            return Ok(self.library(f, Op::BytesSha256, TypeDef::Bytes, vec![bytes]));
        }
        if name == "htmlToMarkdown" {
            let html = self.expr(f, args[0])?;
            return Ok(self.library(f, Op::HtmlToMarkdown, TypeDef::String, vec![html]));
        }
        if name == "decode" {
            return self.decode(f, c, args[0]);
        }
        if name == "toVector" {
            let numbers = self.expr(f, args[0])?;
            let ty = self.ty(TypeDef::Vector {
                source: VectorSource::Numbers,
            });
            return Ok(f.push(
                ty,
                Operation::ToVector {
                    numbers: numbers.id,
                },
                numbers.trace,
            ));
        }
        if name == "embed" {
            let opts = options(f, args[0])?;
            let Some(Expression::StringLiteral(s)) = opts.get("sink") else {
                return Err(f.fail("use a literal embedding sink"));
            };
            let text = self.expr(f, opts.get("text").ok_or_else(|| f.fail("missing text"))?)?;
            let ty = self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?;
            let sink = std::str::from_utf8(crate::frontend::literal(s).index_key())
                .map_err(|_| f.fail("invalid embedding sink"))?
                .to_owned();
            let interval = self.freshness_interval(f, &opts)?;
            self.derived_request(
                f,
                c.span,
                &sink,
                &text,
                interval,
                effects::Response::Embedding,
            )?;
            return Ok(f.push(
                ty,
                Operation::Embedding {
                    sink,
                    text: text.id,
                },
                text.trace,
            ));
        }
        if !matches!(name, "searchText" | "nearest") {
            return Err(f.fail("unsupported authoring call"));
        }
        if name == "searchText" {
            self.snapshot_search(f, c, args[0]);
        }
        let rows = self.expr(f, args[0])?;
        let target = self.expr(f, args[if name == "searchText" { 1 } else { 2 }])?;
        self.rank(f, c, rows, target, Ranker::Snapshot)
            .map(|(v, _)| v)
    }

    /// A value, and the names of its fields if it is a row or a record.
    fn fields_of(
        &mut self,
        f: &mut Frame,
        value: &'a Expression<'a>,
    ) -> Result<(Value, Vec<String>)> {
        let source = match self.binding(f, value) {
            Some(Binding::Row(relation, id)) => Value {
                id,
                ty: self.plan.relations[&relation].row_type,
                trace: Trace::new(),
                allocations: Default::default(),
            },
            _ => self.expr(f, value)?,
        };
        let span = value.get_inner_expression().span();
        let ty = self.graph.checked(&f.file, span)?;
        let fields = match ty {
            Ty::Ref(key) => self.row_types.get(key).map(|(_, fields)| fields),
            _ => ty.fields(),
        };
        let names = fields.map(|fields| fields.keys().cloned().collect());
        Ok((source, names.unwrap_or_default()))
    }

    /// The policy with the integrity that a call names as its type argument.
    fn required(&mut self, f: &Frame, c: &'a CallExpression<'a>, hint: &str) -> Result<PolicyId> {
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .ok_or_else(|| f.fail(hint))?
            .clone();
        let (_, _, types) = &self.graph.facts.calls[&(f.file.clone(), c.span.start, c.span.end)];
        let mut claim = Field::new(Ty::Void);
        claim
            .attributes
            .push(("RequiresIntegrity".into(), types.first().cloned()));
        self.requirement(&path, &claim)?
            .ok_or_else(|| f.fail("expected an integrity policy"))
    }

    /// The names of the fields of a record type.
    fn record_fields(&self, ty: TypeId) -> Vec<String> {
        match self.plan.types[ty.0 as usize] {
            TypeDef::Record { .. } => self.names.get(&ty).cloned().unwrap_or_default(),
            _ => vec![],
        }
    }

    /// Whether the label of `value` meets the requirement.
    fn meets(
        &mut self,
        f: &mut Frame,
        value: &Value,
        requirement: PolicyId,
        span: Span,
    ) -> Result<Value> {
        if self.leads_to_a_row(value.ty) {
            // The label of a reference says who chose the row.
            return Err(self.plan_error(
                &f.file,
                span,
                "`hasIntegrity` does not support a value that holds rows yet. Test each row \
                 itself: `hasIntegrity<Claim>(row)` for a row in a field, \
                 `rows.filter((row) => hasIntegrity<Claim>(row))` for a list, and \
                 `row !== undefined && hasIntegrity<Claim>(row)` for a row that can be missing",
            ));
        }
        let meets = Operation::LabelMeets {
            value: value.id,
            requirement,
        };
        Ok(f.push(self.ty(TypeDef::Bool), meets, value.trace.clone()))
    }

    /// Whether each of the fields in `rest`, from the last to the first, meets
    /// the requirement. A record in a field meets it if each of its own fields
    /// does. No field is read after one that does not.
    ///
    /// An optional field without a value needs no evidence. If no field has a
    /// value, the answer is no, because nothing says who wrote the record.
    /// `found` tells whether an earlier field had one, and is `None` once that is
    /// certain.
    fn each_meets(
        &mut self,
        f: &mut Frame,
        mut rest: Vec<(Value, String)>,
        mut found: Option<Value>,
        requirement: PolicyId,
        span: Span,
    ) -> Result<Value> {
        let boolean = self.ty(TypeDef::Bool);
        let value = loop {
            let Some((source, name)) = rest.pop() else {
                return Ok(match found {
                    Some(found) => found,
                    None => self.literal(f, TypeDef::Bool, Literal::Bool { value: true }),
                });
            };
            let value = self.member(f, source, &name, span)?;
            let names = self.record_fields(value.ty);
            if names.is_empty() {
                break value;
            }
            rest.extend(names.into_iter().rev().map(|name| (value.clone(), name)));
        };
        let meets = if matches!(
            self.plan.types[value.ty.0 as usize],
            TypeDef::Optional { .. }
        ) {
            let some = Operation::OptionalIsSome { value: value.id };
            let some = f.push(boolean, some, value.trace.clone());
            found = match found {
                Some(found) => {
                    let mut trace = some.trace.clone();
                    trace.extend(found.trace.iter().cloned());
                    let [yes, no] = [some.id, found.id].map(|id| Exit::Yield { value: Some(id) });
                    let yes = self.forwarding_arm(f, Some(boolean), yes)?;
                    let no = self.forwarding_arm(f, Some(boolean), no)?;
                    let condition = some.id;
                    Some(f.push(boolean, Operation::If { condition, yes, no }, trace))
                }
                None => None,
            };
            let mut present = self.branch_frame(f, 0)?;
            present.branch.extend(some.trace.iter().cloned());
            let meets = self.meets(&mut present, &value, requirement, span)?;
            let mut absent = self.branch_frame(f, 1)?;
            let yes = self.literal(&mut absent, TypeDef::Bool, Literal::Bool { value: true });
            let test = Operation::If {
                condition: some.id,
                yes: Box::new(present.arm(boolean, Some(meets.id))),
                no: Box::new(absent.arm(boolean, Some(yes.id))),
            };
            f.push(boolean, test, meets.trace)
        } else {
            found = None;
            self.meets(f, &value, requirement, span)?
        };
        if rest.is_empty() && found.is_none() {
            return Ok(meets);
        }
        let mut other = self.branch_frame(f, 0)?;
        other.branch.extend(meets.trace.iter().cloned());
        let others = self.each_meets(&mut other, rest, found, requirement, span)?;
        let mut trace = meets.trace.clone();
        trace.extend(others.trace.iter().cloned());
        let exit = Exit::Yield {
            value: Some(meets.id),
        };
        let no = self.forwarding_arm(f, Some(boolean), exit)?;
        let yes = Box::new(other.arm(boolean, Some(others.id)));
        let condition = meets.id;
        Ok(f.push(boolean, Operation::If { condition, yes, no }, trace))
    }

    /// Whether a value of this type is or holds a reference to a row.
    fn leads_to_a_row(&self, ty: TypeId) -> bool {
        let mut seen = Set::new();
        let mut open = vec![ty];
        while let Some(ty) = open.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match &self.plan.types[ty.0 as usize] {
                TypeDef::Row { .. }
                | TypeDef::Reference {
                    kind:
                        RefKind::RowRef { .. }
                        | RefKind::Collection { .. }
                        | RefKind::Query { .. }
                        | RefKind::Members { .. },
                } => return true,
                TypeDef::Record { fields } => open.extend(fields.values().map(|field| field.ty)),
                TypeDef::Union { cases } => open.extend(cases.values()),
                TypeDef::Map { key, value } => open.extend([*key, *value]),
                TypeDef::Array { element: value }
                | TypeDef::Set { element: value }
                | TypeDef::Optional { value }
                | TypeDef::Available { value } => open.push(*value),
                _ => {}
            }
        }
        false
    }

    pub(super) fn vector_metric(&self, f: &Frame, c: &'a CallExpression<'a>) -> Result<Metric> {
        let opts = c
            .arguments
            .get(3)
            .and_then(Argument::as_expression)
            .map(|e| options(f, e))
            .transpose()?
            .unwrap_or_default();
        match opts.get("metric") {
            Some(Expression::StringLiteral(l)) if l.value == "euclidean" => Ok(Metric::Euclidean),
            None | Some(Expression::StringLiteral(_)) => Ok(Metric::Cosine),
            _ => Err(f.fail("use a literal metric")),
        }
    }

    /// The function that gives a row's searched fields or its vector, the type
    /// of its result, and how the call ranks the rows.
    pub(super) fn search_spec(
        &mut self,
        f: &Frame,
        c: &'a CallExpression<'a>,
    ) -> Result<(&'a Expression<'a>, TypeId, SearchSpec)> {
        let text = matches!(self.graph.operation(&f.file,c)?,Ty::Author(n) if n=="searchText");
        let arg = |i: usize| c.arguments.get(i).and_then(Argument::as_expression);
        Ok(if text {
            let opts = options(f, arg(2).ok_or_else(|| f.fail("missing search options"))?)?;
            let key = *opts.get("fields").ok_or_else(|| f.fail("missing fields"))?;
            let weights = match opts.get("weights") {
                None => None,
                Some(Expression::ArrayExpression(a)) => Some(
                    a.elements
                        .iter()
                        .map(|el| match el.as_expression() {
                            Some(Expression::NumericLiteral(n)) => Ok(Number::new(n.value)),
                            _ => Err(f.fail("use numeric search weights")),
                        })
                        .collect::<Result<Vec<_>>>()?,
                ),
                _ => return Err(f.fail("use literal weights")),
            };
            let prefix = match opts.get("prefix") {
                None => false,
                Some(Expression::BooleanLiteral(b)) => b.value,
                _ => return Err(f.fail("use a literal prefix flag")),
            };
            let any = match opts.get("match") {
                None => false,
                Some(Expression::StringLiteral(l)) => l.value == "any",
                _ => return Err(f.fail("use a literal match mode")),
            };
            let element = self.ty(TypeDef::String);
            (
                key,
                self.ty(TypeDef::Array { element }),
                SearchSpec::Text {
                    weights,
                    prefix,
                    any,
                },
            )
        } else {
            let metric = self.vector_metric(f, c)?;
            let key = arg(1).ok_or_else(|| f.fail("missing vector projection"))?;
            let Expression::ArrowFunctionExpression(a) = key else {
                return Err(f.fail("expected a vector callback"));
            };
            let span = Body::arrow(a)
                .returned()
                .ok_or_else(|| f.fail("expected vector"))?
                .span();
            (
                key,
                self.scalar(&self.graph.checked(&f.file, span)?.clone())?,
                SearchSpec::Vector { metric },
            )
        })
    }

    pub(super) fn rank(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        rows: Value,
        target: Value,
        ranker: Ranker,
    ) -> Result<(Value, TypeId)> {
        let (key, key_ty, spec) = self.search_spec(f, c)?;
        let text = matches!(spec, SearchSpec::Text { .. });
        let indexed = !matches!(ranker, Ranker::Snapshot);
        let TypeDef::Array { element: row } = self.plan.types[rows.ty.0 as usize] else {
            return Err(f.fail("invalid search source"));
        };
        // Computed keys retain the ordinary array map. The postings reader
        // accepts only direct field reads on the row being ranked.
        let direct = matches!(ranker, Ranker::Query)
            && matches!(
                self.direct_key(&f.file, key),
                Some(Expression::ArrayExpression(_))
            )
            && matches!(
                self.plan.types[row.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            );
        let given = matches!(ranker, Ranker::Index(_));
        let keys = if let Ranker::Index(keys) = ranker {
            keys
        } else if direct {
            let mut extractor = self.frame(&f.file, true);
            let param = extractor.param(row);
            let fields = self.callback_value(&mut extractor, key, param)?;
            extractor.block.exit = Exit::Return {
                value: Some(fields.id),
            };
            let function = self.finish(extractor, fields.ty, false)?;
            self.rank_map(f, rows.clone(), key_ty, true, |this, inner, v| {
                let (_, resolved) = this.resolve_row(inner, v)?;
                Ok(inner.push(
                    key_ty,
                    Operation::Call {
                        function,
                        arguments: vec![resolved.id],
                    },
                    fields.trace.clone(),
                ))
            })?
        } else {
            self.map_values(f, rows.clone(), key_ty, |this, inner, v| {
                this.callback_value(inner, key, v)
            })?
        };
        let int = self.ty(TypeDef::Int);
        let number = self.ty(TypeDef::Number);
        let span = self.layout(&[number; 3]);
        let spans = self.ty(TypeDef::Array { element: span });
        let rank = if text {
            self.layout(&[int, number, spans])
        } else {
            self.layout(&[int, number])
        };
        let mut trace = keys.trace;
        trace.extend(target.trace);
        let ranks = f.push(
            self.ty(TypeDef::Array { element: rank }),
            Operation::SearchRanks {
                keys: keys.id,
                target: target.id,
                spec,
            },
            trace,
        );
        let result = self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?;
        let TypeDef::Array { element: hit } = self.plan.types[result.0 as usize] else {
            return Err(f.fail("invalid search result"));
        };
        // A structural row type in the source can denote a stored row.
        // Keep the source's reference type in both the ranker and its result.
        let names: &[&str] = if text {
            &["row", "score", "spans"]
        } else {
            &["distance", "row"]
        };
        let at = u32::from(!text);
        let hit = if let TypeDef::Record { fields } = &self.plan.types[hit.0 as usize]
            && fields[&at].ty != row
        {
            let mut fields = fields.clone();
            fields.insert(at, field_type(row));
            self.record_type(names.iter().map(|&n| n.into()).collect(), fields)
        } else {
            hit
        };
        let entry = if indexed {
            self.layout(&[int, hit, number])
        } else {
            hit
        };
        let ranked = self.rank_map(f, ranks, entry, direct || given, |this, inner, item| {
            let pos = inner.column(&item, 0, int);
            let score = inner.column(&item, 1, number);
            let source = inner.push(
                row,
                Operation::ArrayGet {
                    array: rows.id,
                    index: pos.id,
                    out_of_range: OutOfRange::Fault,
                },
                rows.trace.clone(),
            );
            let value = if text {
                let raw = inner.column(&item, 2, spans);
                let actual = this.record_type(
                    vec!["end".into(), "field".into(), "start".into()],
                    (0..3).map(|i| (i, field_type(number))).collect(),
                );
                let coords = this.rank_map(inner, raw, actual, direct || given, |_, body, v| {
                    // The ranker emits field, start, end. Record slots are alphabetical.
                    let fields = [1, 2, 0]
                        .into_iter()
                        .enumerate()
                        .map(|(i, field)| RecordEntry {
                            field,
                            value: body.column(&v, i as u32, number).id,
                        })
                        .collect();
                    Ok(body.push(actual, Operation::RecordNew { fields }, v.trace))
                })?;
                this.value_record(inner, hit, &[source, score.clone(), coords])
            } else {
                this.value_record(inner, hit, &[score.clone(), source])
            };
            Ok(if indexed {
                this.value_record(inner, entry, &[pos, value, score])
            } else {
                value
            })
        })?;
        Ok((ranked, hit))
    }
}

impl Frame {
    pub(super) fn column(&mut self, v: &Value, field: u32, ty: TypeId) -> Value {
        self.push(
            ty,
            Operation::RecordGet {
                record: v.id,
                field,
            },
            v.trace.clone(),
        )
        .with_allocations(self.project(&v.allocations, function::Projection::Field(field)))
    }
}
