//! A query returns one projected row for a scalar output or a JSX frame.
//! The template and event bindings refer only to fields of that projection.
use super::*;

struct Projection {
    view: ViewId,
    values: Vec<(FieldId, Value)>,
    holes: Map<HoleId, Hole>,
    nodes: u32,
}

impl Projection {
    fn new(view: ViewId) -> Self {
        Self {
            view,
            values: vec![],
            holes: Map::new(),
            nodes: 0,
        }
    }

    fn column(&mut self, v: Value) -> FieldId {
        let field = FieldId(self.values.len() as u32);
        self.values.push((field, v));
        field
    }

    fn hole(&mut self, v: Value, sink: SinkClass) -> HoleId {
        let id = HoleId(self.holes.len() as u32);
        let ty = v.ty;
        let field = self.column(v);
        self.holes.insert(id, Hole { field, ty, sink });
        id
    }
}

impl<'a> Lower<'a, '_> {
    pub(super) fn verb(&self, f: &Frame, e: &Expression) -> Result<Option<HandlerId>> {
        if let Some(Binding::Verb(id)) = self.binding(f, e) {
            return Ok(Some(id));
        }
        let Expression::CallExpression(c) = e.get_inner_expression() else {
            return Ok(None);
        };
        if !matches!(self.graph.operation(&f.file, c)?, Ty::Handler(..)) {
            return Ok(None);
        }
        if let Expression::Identifier(id) = c.callee.get_inner_expression()
            && let Some(key) = self.graph.target(&f.file, id)
            && let Some(Expression::CallExpression(init)) = self.graph.initializer(&key)
            && let Some(handler) = self.handlers.get(&(key.0, init.span.start))
            && let [arg] = c.arguments.as_slice()
            && let Some(Binding::State) = arg.as_expression().and_then(|x| self.binding(f, x))
        {
            return Ok(Some(*handler));
        }
        Err(self.graph.error(
            &f.file,
            c.span,
            "PLAN-18",
            "bind the declared handler to the pattern state",
        ))
    }

    fn event(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
    ) -> Result<EventBinding> {
        let (handler, invocation) =
            if let Expression::ArrowFunctionExpression(a) = e.get_inner_expression() {
                let Some(Expression::CallExpression(c)) = Body::arrow(a)
                    .returned()
                    .map(Expression::get_inner_expression)
                else {
                    return Err(f.fail("call a bound handler in the event"));
                };
                if !a.expression || !a.params.items.is_empty() {
                    return Err(f.fail("use a parameterless event arrow"));
                }
                (self.verb(f, &c.callee)?, Some(c))
            } else {
                (self.verb(f, e)?, None)
            };
        let handler = handler.ok_or_else(|| {
            self.graph
                .error(&f.file, e.span(), "PLAN-18", "unresolved event handler")
        })?;
        let h = &self.plan.handlers[&handler];
        let argument_row_type = h.argument_row_type;
        let mut session_reads = Set::new();
        for (param, fields) in &h.effects.reads.through_parameters {
            for slot in self.state.values() {
                if slot.writable.as_ref() == h.state.get(param)
                    && self.plan.relations[&slot.relation].scope == Scope::PerSession
                {
                    for &field in fields {
                        session_reads.insert(FieldUse {
                            relation: slot.relation,
                            field,
                        });
                    }
                }
            }
        }
        let event_fields = self.events[&handler].clone();
        let mut arguments = Map::new();
        if let Some(c) = invocation {
            if let [arg] = c.arguments.as_slice()
                && let Some(Expression::ObjectExpression(o)) = arg.as_expression()
            {
                for prop in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                        return Err(f.fail("name each event field"));
                    };
                    let key = prop
                        .key
                        .static_name()
                        .filter(|_| !prop.computed)
                        .ok_or_else(|| f.fail("name each event field"))?;
                    let id = *event_fields
                        .get(key.as_ref())
                        .ok_or_else(|| f.fail("unknown event field"))?;
                    let value = self.expr(f, &prop.value)?;
                    let field = p.column(value);
                    if arguments
                        .insert(id, EventArgument::Column { field })
                        .is_some()
                    {
                        return Err(f.fail("duplicate event field"));
                    }
                }
            } else if !c.arguments.is_empty() {
                return Err(f.fail("use a record literal for the event"));
            }
        } else {
            for (name, id) in event_fields {
                arguments.insert(
                    id,
                    EventArgument::Payload {
                        name: name.as_str().into(),
                    },
                );
            }
        }
        self.notice(
            &f.file,
            e.span(),
            "CLIENT-50",
            "The server confirms this event before the view updates.",
        );
        Ok(EventBinding {
            target: EventBindingTarget::Handler { handler },
            argument_row_type,
            arguments,
            lookups: vec![],
            session_reads,
            prediction: Prediction::ConfirmedOnly,
        })
    }

    fn install_template(&mut self, id: TemplateId, root: TemplateNode, p: &mut Projection) {
        self.plan.templates.insert(
            id,
            TemplateDef {
                view: p.view,
                root,
                holes: std::mem::take(&mut p.holes),
            },
        );
        for node in 0..p.nodes {
            self.plan.labels.insert(
                LabelTarget::TemplateExistence { template: id, node },
                LabelExpr::Dynamic,
            );
        }
    }

    fn template_root(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: Option<&'a Expression<'a>>,
    ) -> Result<TemplateNode> {
        match e.map(Expression::get_inner_expression) {
            Some(Expression::JSXElement(x)) => self.element(f, p, x),
            Some(Expression::JSXFragment(x)) => {
                p.nodes += 1;
                Ok(TemplateNode::Fragment {
                    children: self.children(f, p, &x.children)?,
                })
            }
            None => {
                p.nodes += 1;
                Ok(TemplateNode::Fragment { children: vec![] })
            }
            Some(other) => {
                Err(self
                    .graph
                    .error(&f.file, other.span(), "PLAN-61", "return JSX for UI"))
            }
        }
    }

    fn region(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
        ids: [TemplateId; 2],
    ) -> Result<TemplateNode> {
        let (test, branches) = match e {
            Expression::ConditionalExpression(c) => {
                (&c.test, [Some(&c.alternate), Some(&c.consequent)])
            }
            Expression::LogicalExpression(l) if l.operator.as_str() == "&&" => {
                (&l.left, [None, Some(&l.right)])
            }
            _ => return Err(f.fail("expected a conditional JSX child")),
        };
        let condition = self.expr(f, test)?;
        if self.plan.types[condition.ty.0 as usize] != TypeDef::Bool {
            return Err(self.graph.error(
                &f.file,
                test.span(),
                "PLAN-61",
                "use a boolean template selector",
            ));
        }
        p.nodes += 1;
        let selector = p.hole(condition, SinkClass::Text);
        let start = f.block.instructions.len();
        for (id, branch) in ids.into_iter().zip(branches) {
            // The renderer selects a template on the same projection row.
            // Field indices span the row but hole indices belong to one arm.
            let mut arm = Projection::new(p.view);
            arm.values = std::mem::take(&mut p.values);
            let root = self.template_root(f, &mut arm, branch)?;
            self.install_template(id, root, &mut arm);
            p.values = arm.values;
        }
        // Computing an inactive branch eagerly could introduce an error.
        if f.block.instructions[start..]
            .iter()
            .any(|i| !matches!(i.operation, Operation::Constant { .. }))
        {
            return Err(self.graph.error(
                &f.file,
                e.span(),
                "PLAN-61",
                "use projected fields or literals in conditional templates",
            ));
        }
        Ok(TemplateNode::Region {
            selector,
            arms: [(0, ids[0]), (1, ids[1])].into(),
            default: None,
        })
    }

    fn children(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        children: &'a [JSXChild<'a>],
    ) -> Result<Vec<TemplateNode>> {
        let mut nodes = vec![];
        for child in children {
            match child {
                JSXChild::Element(x) => nodes.push(self.element(f, p, x)?),
                JSXChild::Fragment(x) => nodes.extend(self.children(f, p, &x.children)?),
                JSXChild::Text(t) => {
                    let text = t.value.to_string();
                    let lines = text.lines().collect::<Vec<_>>();
                    let value = lines
                        .iter()
                        .enumerate()
                        .map(|(i, line)| {
                            let line = if i > 0 { line.trim_start() } else { line };
                            if i + 1 < lines.len() {
                                line.trim_end()
                            } else {
                                line
                            }
                        })
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !value.is_empty() {
                        p.nodes += 1;
                        nodes.push(TemplateNode::Text {
                            value: value.as_str().into(),
                        });
                    }
                }
                JSXChild::ExpressionContainer(c) => {
                    if let Some(e) = c.expression.as_expression() {
                        let inner = e.get_inner_expression();
                        if let Some(paths) = self.regions.get(&(f.file.clone(), inner.span().start))
                        {
                            let ids = paths
                                .each_ref()
                                .map(|path| TemplateId(self.lock.templates.active[path]));
                            nodes.push(self.region(f, p, inner, ids)?);
                            continue;
                        }
                        let v = self.expr(f, e)?;
                        p.nodes += 1;
                        nodes.push(TemplateNode::Hole {
                            hole: p.hole(v, SinkClass::Text),
                        });
                    }
                }
                _ => return Err(f.fail("unsupported JSX child")),
            }
        }
        Ok(nodes)
    }

    fn element(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        x: &'a JSXElement<'a>,
    ) -> Result<TemplateNode> {
        let open = &x.opening_element;
        let JSXElementName::Identifier(id) = &open.name else {
            return Err(f.fail("use a registered element"));
        };
        let tag = id.name.as_str();
        let component = tag.starts_with("cf-");
        let mut attributes = Map::new();
        let mut events = Map::new();
        p.nodes += 1;
        for attr in &open.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                return Err(f.fail("name each JSX attribute"));
            };
            let JSXAttributeName::Identifier(id) = &a.name else {
                return Err(f.fail("use a named attribute"));
            };
            let key = id.name.as_str();
            let key = if key == "className" { "class" } else { key };
            let value = match &a.value {
                Some(JSXAttributeValue::ExpressionContainer(c)) => {
                    let e = c
                        .expression
                        .as_expression()
                        .ok_or_else(|| f.fail("empty JSX expression"))?;
                    if let Some(event) = key.strip_prefix("on") {
                        let binding = self.event(f, p, e)?;
                        if events
                            .insert(event.to_ascii_lowercase().as_str().into(), binding)
                            .is_some()
                        {
                            return Err(f.fail("duplicate event"));
                        }
                        continue;
                    }
                    let sink = if component || matches!(key, "disabled" | "value" | "checked") {
                        SinkClass::ComponentProperty {
                            property: key.into(),
                        }
                    } else if matches!(key, "href" | "src") {
                        SinkClass::Url
                    } else {
                        SinkClass::Attribute
                    };
                    Attribute::Hole {
                        hole: p.hole(self.expr(f, e)?, sink),
                    }
                }
                Some(JSXAttributeValue::StringLiteral(l)) => {
                    let ty = self.ty(TypeDef::String);
                    Attribute::Constant {
                        value: self.constant(
                            ty,
                            Literal::String {
                                value: crate::frontend::literal(l).as_str().into(),
                            },
                        ),
                    }
                }
                None => {
                    let ty = self.ty(TypeDef::Bool);
                    Attribute::Constant {
                        value: self.constant(ty, Literal::Bool { value: true }),
                    }
                }
                _ => return Err(f.fail("unsupported attribute value")),
            };
            if attributes.insert(key.into(), value).is_some() {
                return Err(f.fail("duplicate attribute"));
            }
        }
        let children = self.children(f, p, &x.children)?;
        Ok(if component {
            TemplateNode::Component {
                component: tag.into(),
                properties: attributes,
                events,
                children,
            }
        } else {
            TemplateNode::Element {
                tag: tag.into(),
                attributes,
                events,
                children,
            }
        })
    }

    pub(super) fn outputs(
        &mut self,
        file: &str,
        body: Body<'a>,
        root: &str,
        outputs: Map<String, &'a Expression<'a>>,
        declared: &Fields,
    ) -> Result<()> {
        let mut f = self.frame(file, true);
        let mut parameters = vec![];
        let mut inputs = Set::new();
        let mut collections = Map::new();
        // Apply receives source arrays before scalar query arguments.
        for (name, input, relation) in self
            .state
            .iter()
            .filter(|(_, s)| s.field.is_none())
            .map(|(n, s)| (n.clone(), s.input, s.relation))
            .collect::<Vec<_>>()
        {
            let row_type = self.plan.relations[&relation].row_type;
            let ty = self.ty(TypeDef::Array { element: row_type });
            let v = f.param(ty);
            parameters.push(Parameter {
                id: ParameterId(v.id.0),
                source: ParameterSource::Input { input },
                ty,
            });
            collections.insert(input, relation);
            f.slots.insert(name, v);
        }
        for (name, slot) in &self.state {
            if slot.field.is_none() {
                continue;
            }
            let input = slot.input;
            let ty = self.plan.inputs[&input].ty;
            let v = f.param(ty);
            parameters.push(Parameter {
                id: ParameterId(v.id.0),
                source: ParameterSource::Input { input },
                ty,
            });
            inputs.insert(ViewInput::Binding { input });
            f.slots.insert(name.clone(), v);
        }
        if let Some(param) = body.params.items.first() {
            if param.initializer.is_some() {
                return Err(f.fail("use declared defaults"));
            }
            f.bind(&param.pattern, Binding::State)?;
        }
        if let Some(param) = body.params.items.get(1) {
            if param.initializer.is_some() {
                return Err(f.fail("use the supplied pattern context"));
            }
            f.bind(&param.pattern, Binding::Context)?;
            for (name, definition, source, input) in [
                (
                    "viewer",
                    TypeDef::Principal,
                    ParameterSource::Viewer,
                    ViewInput::Viewer,
                ),
                (
                    "utcDay",
                    TypeDef::Date,
                    ParameterSource::CurrentDate,
                    ViewInput::CurrentDate,
                ),
            ] {
                let ty = self.ty(definition);
                let v = f.param(ty);
                parameters.push(Parameter {
                    id: ParameterId(v.id.0),
                    source,
                    ty,
                });
                inputs.insert(input);
                f.context.insert(name.into(), v);
            }
        }
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            self.statement(&mut f, st)?
        }
        let base = f;
        let mut first = true;
        for (name, e) in outputs {
            let path = format!("{root}.{name}");
            let verb = self.verb(&base, e)?;
            let key = export_path(Some(&self.lock), &path, verb.is_some());
            let id = *self.lock.exports.active.get(&key).ok_or_else(|| {
                self.graph.error(
                    file,
                    e.span(),
                    "PLAN-18",
                    "expected a declared verb binding",
                )
            })?;
            if let Some(handler) = verb {
                let h = self.plan.handlers.get_mut(&handler).unwrap();
                if h.exported_verb.replace(VerbId(id)).is_some() {
                    return Err(base.fail("export each handler once"));
                }
                self.plan.interface.verbs.insert(
                    VerbId(id),
                    ExportVerb {
                        name: export(&name),
                        handler,
                        argument_row_type: h.argument_row_type,
                        result: h.result,
                        effects: h.effects.clone(),
                        caller_requirements: None,
                        work: work(h.effects.reads.relations.clone()),
                    },
                );
                continue;
            }
            self.graph.budget.charge(
                file,
                64 * (1 + base.block.instructions.len() + base.env.len() + base.slots.len()),
            )?;
            let mut f = base.clone();
            if !first {
                f.id = self.frame(file, true).id
            }
            first = false;
            let mut inputs = inputs.clone();
            let mut parameters = parameters.clone();
            let view = ViewId(self.lock.views.active[&path]);
            let mut projection = Projection::new(view);
            let collection_output = match e.get_inner_expression() {
                Expression::CallExpression(c) => {
                    matches!(self.graph.operation(file,c)?,Ty::Method(_,method) if matches!(method.as_str(),"map"|"some"|"every"))
                }
                Expression::StaticMemberExpression(m) if m.property.name == "length" => {
                    matches!(m.object.get_inner_expression(),Expression::CallExpression(c) if matches!(self.graph.operation(file,c)?,Ty::Method(t,method) if matches!(&**t, Ty::Array(..)) && matches!(method.as_str(),"filter"|"toSorted"|"slice")))
                }
                _ => false,
            };
            if collection_output {
                if declared
                    .get(&name)
                    .is_some_and(|d| !d.attributes.is_empty())
                {
                    return Err(self.graph.error(
                        file,
                        e.span(),
                        "PLAN-50",
                        "unsupported collection output policy",
                    ));
                }
                self.collection_output(f, e, &name, view, id)?;
                continue;
            }
            let mut fields = Map::new();
            let mut template = None;
            let (value, dynamic) = if name == "[UI]" {
                let root = self.template_root(&mut f, &mut projection, Some(e))?;
                let tid = TemplateId(self.lock.templates.active[&path]);
                template = Some(tid);
                self.install_template(tid, root, &mut projection);
                (
                    projection
                        .values
                        .iter()
                        .flat_map(|(_, v)| v.trace.iter().cloned())
                        .collect(),
                    true,
                )
            } else {
                let value = self.expr(&mut f, e)?;
                let field = FieldId(id);
                fields.insert(
                    ExportFieldId(id),
                    ExportField {
                        name: export(&name),
                        field,
                        ty: field_type(value.ty),
                    },
                );
                let trace = value.trace.clone();
                projection.values.push((field, value));
                (trace, false)
            };
            let mut ceiling = vec![];
            if let Some(field) = declared.get(&name) {
                for role in ["Confidential", "MaxConfidentiality"] {
                    ceiling.extend(self.policy(&path, field, role)?)
                }
                if field
                    .attributes
                    .iter()
                    .any(|(role, _)| role != "Confidential")
                {
                    return Err(self.graph.error(
                        file,
                        e.span(),
                        "PLAN-50",
                        "use Confidential for an output label",
                    ));
                }
            }
            let label = ceiling
                .first()
                .map(|&policy| LabelExpr::Declared { policy })
                .unwrap_or(LabelExpr::Dynamic);
            if !ceiling.is_empty() {
                inputs.insert(ViewInput::PolicyPosition);
            }
            let exports = fields;
            let mut fields = Map::new();
            let mut entries = vec![];
            for (id, v) in projection.values {
                if fields.insert(id, field_type(v.ty)).is_some() {
                    return Err(f.fail("duplicate projection field"));
                }
                entries.push(RecordEntry {
                    field: id.0,
                    value: v.id,
                });
            }
            let row_type = self.ty(TypeDef::Row {
                fields: fields.clone(),
            });
            let row = f.push(
                row_type,
                Operation::RecordNew { fields: entries },
                Trace::new(),
            );
            let result = self.ty(TypeDef::Array { element: row_type });
            let array = f.push(
                result,
                Operation::ArrayNew {
                    elements: vec![row.id],
                },
                Trace::new(),
            );
            f.block.exit = Exit::Return {
                value: Some(array.id),
            };
            compact(&mut f.block, &mut inputs, &mut parameters)?;
            // The projection record immediately precedes the result array.
            let mut site = f.site();
            site.instruction -= 2;
            self.sinks.push(Sink {
                site,
                at: self.graph.error(file, e.span(), "D18", "output"),
                name: format!("output {name}"),
                value,
                branch: f.branch.clone(),
                ceiling,
                dynamic,
            });
            let function = self.finish(f, result, false)?;
            let query = QueryId(id);
            let mut nodes = vec![];
            let mut sources = vec![];
            let mut scans = Set::new();
            parameters.retain(|p| {
                if let ParameterSource::Input { input } = p.source
                    && let Some(&relation) = collections.get(&input)
                {
                    let node = NodeId(nodes.len() as u32);
                    let rel = &self.plan.relations[&relation];
                    let row_type = rel.row_type;
                    nodes.push(QueryNode {
                        row_type,
                        operator: Operator::Scan { relation },
                    });
                    sources.push(QueryEdge { node, row_type });
                    scans.insert(relation);
                    for &field in rel.fields.keys() {
                        self.plan.labels.insert(
                            LabelTarget::OperatorColumn { query, node, field },
                            LabelExpr::Field {
                                field: FieldUse { relation, field },
                            },
                        );
                    }
                    self.plan.labels.insert(
                        LabelTarget::ElementExistence { query, node },
                        LabelExpr::Existence { relation },
                    );
                    self.plan.labels.insert(
                        LabelTarget::ElementOrder { query, node },
                        LabelExpr::Existence { relation },
                    );
                    return false;
                }
                true
            });
            for &relation in &scans {
                inputs.insert(ViewInput::Relation { relation });
                self.plan
                    .interface
                    .relation_work
                    .insert(relation, work(scans.clone()));
                self.notice(
                    file,
                    body.body.span,
                    "VIEW-11",
                    "Recomputing this projection scans an unbounded collection.",
                );
            }

            let site = self
                .lock
                .site_id(&format!("{path}/apply"))
                .map_err(|_| Error::error(file, "PLAN-12", "missing projection site"))?;
            let arguments = parameters
                .iter()
                .map(|p| QueryArgument::Parameter { id: p.id })
                .collect();
            let operator = Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                site,
            };
            let node = NodeId(nodes.len() as u32);
            nodes.push(QueryNode { row_type, operator });
            let derived = if scans.is_empty() {
                self.plan.functions[function.0 as usize]
                    .result_label
                    .clone()
            } else {
                LabelExpr::Dynamic
            };
            for &field in fields.keys() {
                self.plan.labels.insert(
                    LabelTarget::OperatorColumn { query, node, field },
                    derived.clone(),
                );
            }
            self.plan.labels.insert(
                LabelTarget::ElementOrder { query, node },
                LabelExpr::Dynamic,
            );
            self.plan.labels.insert(
                LabelTarget::ElementExistence { query, node },
                LabelExpr::Dynamic,
            );
            self.plan.queries.insert(
                query,
                QueryDef {
                    parameters: parameters.clone(),
                    nodes,
                    output: QueryEdge { node, row_type },
                    viewer_dependent: inputs.contains(&ViewInput::Viewer),
                    inputs: inputs.clone(),
                    identity: ElementIdentity::Untraced,
                    row_set_mode: RowSetMode::Strict,
                    evaluation: Evaluation::Recompute,
                    guards: vec![],
                },
            );
            self.plan.views.insert(
                view,
                ViewDef {
                    query,
                    row_type,
                    demand: Demand::Maintained,
                    inputs: inputs.clone(),
                    kept: None,
                    template,
                    label: label.clone(),
                },
            );
            if template.is_none() {
                self.plan.interface.outputs.insert(
                    view,
                    ExportOutput {
                        name: export(&name),
                        row_type,
                        fields: exports,
                        label,
                    },
                );
            }
        }
        if first {
            if !base.block.instructions.is_empty() {
                return Err(base.fail("return the derived value in the pattern output"));
            }
            self.plan.functions.pop();
        }
        Ok(())
    }
}

/// A projection has pure expressions and value-producing arms. Trace its returned row
/// backwards so an unrelated column cannot introduce a binding or a label.
fn compact(
    block: &mut Block,
    inputs: &mut Set<ViewInput>,
    parameters: &mut Vec<Parameter>,
) -> Result<()> {
    let ids = compact_block(block)?;
    parameters.retain_mut(|p| {
        if let Some(new) = ids.get(&ValueId(p.id.0)) {
            p.id = ParameterId(new.0);
            true
        } else {
            match p.source {
                ParameterSource::Input { input } => inputs.remove(&ViewInput::Binding { input }),
                ParameterSource::Viewer => inputs.remove(&ViewInput::Viewer),
                ParameterSource::CurrentDate => inputs.remove(&ViewInput::CurrentDate),
                _ => false,
            };
            false
        }
    });
    Ok(())
}

fn compact_block(block: &mut Block) -> Result<Map<ValueId, ValueId>> {
    let (Exit::Return {
        value: Some(result),
    }
    | Exit::Yield {
        value: Some(result),
    }) = &mut block.exit
    else {
        unreachable!()
    };
    let mut live = Set::from([*result]);
    let first = block.parameters.len();
    for (i, ins) in block.instructions.iter_mut().enumerate().rev() {
        if ins.result.is_none() {
            return Err(Error::error(
                "",
                "PLAN-37",
                "a query must contain only value expressions",
            ));
        }
        if live.contains(&ValueId((first + i) as u32)) {
            if let Operation::If { yes, no, .. } = &mut ins.operation {
                for arm in [yes, no] {
                    let live = compact_block(&mut arm.body)?;
                    let mut arg = 0;
                    arm.arguments.retain(|_| {
                        arg += 1;
                        live.contains_key(&ValueId(arg - 1))
                    });
                }
            }
            operands(&mut ins.operation, |id| {
                live.insert(*id);
            })?;
        }
    }
    let ids = live
        .iter()
        .enumerate()
        .map(|(i, &v)| (v, ValueId(i as u32)))
        .collect::<Map<_, _>>();
    let mut i = 0;
    block.parameters.retain(|_| {
        i += 1;
        live.contains(&ValueId(i - 1))
    });
    block.instructions.retain(|_| {
        i += 1;
        live.contains(&ValueId(i - 1))
    });
    for ins in &mut block.instructions {
        operands(&mut ins.operation, |id| *id = ids[id])?;
    }
    *result = ids[result];
    Ok(ids)
}

fn operands(op: &mut Operation, mut visit: impl FnMut(&mut ValueId)) -> Result<()> {
    match op {
        Operation::Constant { .. } | Operation::RowScan { .. } => {}
        Operation::If { condition, yes, no } => {
            visit(condition);
            yes.arguments
                .iter_mut()
                .chain(&mut no.arguments)
                .for_each(visit);
        }
        Operation::NumberArithmetic { left, right, .. }
        | Operation::NumberCompare { left, right, .. }
        | Operation::EnumEq { left, right }
        | Operation::BoolEq { left, right } => {
            visit(left);
            visit(right);
        }
        Operation::ContextNumber { value }
        | Operation::OptionalIsSome { value }
        | Operation::Not { value }
        | Operation::NumberNegate { value }
        | Operation::ArrayLen { array: value }
        | Operation::Convert { value, .. } => visit(value),
        Operation::ArrayNew { elements }
        | Operation::Library {
            arguments: elements,
            ..
        }
        | Operation::Call {
            arguments: elements,
            ..
        } => elements.iter_mut().for_each(visit),
        Operation::RecordNew { fields } => fields.iter_mut().for_each(|f| visit(&mut f.value)),
        _ => {
            return Err(Error::error(
                "",
                "PLAN-61",
                "unsupported projection operation",
            ));
        }
    }
    Ok(())
}
