//! A pure projection supplies candidates. Only a verified writer rule can
//! consume a candidate and commit its marker with the target event.
use super::*;

impl<'a> Lower<'a, '_> {
    pub(super) fn link_issues(&mut self) -> Result<()> {
        if self
            .plan
            .rules
            .values()
            .any(|r| matches!(r.principal, RulePrincipal::Writer { .. }))
        {
            for slot in self.state.values() {
                if let Some(i) = self.plan.inputs.get_mut(&slot.input) {
                    i.scope = Some(self.plan.relations[&slot.relation].scope);
                }
            }
        }

        for id in self.plan.rules.keys().copied().collect::<Vec<_>>() {
            let RulePrincipal::Writer { scope, agent, .. } = self.plan.rules[&id].principal else {
                continue;
            };
            // The verifier refuses such a rule without naming its place in the
            // source. Exports are known only once all are lowered.
            if !agent
                && self.plan.handlers[&self.plan.rules[&id].handler]
                    .exported_verb
                    .is_none()
            {
                let message = "Return the verb that `once` calls from the pattern";
                return Err(match self.issue_site(id) {
                    Some((file, span)) => self.graph.error(&file, span, "LANG-136", message),
                    None => Error::error("", "LANG-136", message),
                });
            }
            // A rule runs its query without arguments.
            let mut queries = self.plan.queries.iter().rev().filter(|(query, q)| {
                let own = self.own_queries.get(query);
                own.is_none_or(|rules| rules.contains(&id)) && q.issues(&self.plan, id)
            });
            let usable = queries.clone().find(|(_, q)| !q.takes_arguments());
            let silent = usable.is_none();
            let (&query, q) = usable.or_else(|| queries.next()).ok_or_else(|| {
                Error::error("", "PLAN-105", "Use the issued value in a projection")
            })?;
            if !self.plan.issue_scope_allows(q, scope) {
                return Err(Error::error(
                    "",
                    "LANG-136",
                    "An issue cannot read session or presence fields. Use PerUser for user fields",
                ));
            }
            self.plan.rules.get_mut(&id).unwrap().query = query;
            if let Some((file, span)) = self.issue_site(id).filter(|_| silent) {
                let message = "This request is never sent, because only a function with a \
                               parameter reads it. Read it in an output without a parameter.";
                self.notice(&file, span, "LANG-136", message);
            }
        }
        Ok(())
    }

    /// Where the request of `rule` is in the source.
    fn issue_site(&self, rule: RuleId) -> Option<(String, Span)> {
        let active = &self.lock.relations.active;
        let mut sites = self.sites.iter();
        let ((file, start), _) = sites.find(|(_, path)| active.get(*path) == Some(&rule.0))?;
        Some((file.clone(), Span::new(*start, *start)))
    }

    /// Gives a request a query where only functions with a parameter read it.
    /// The rule of a request has no arguments for such a function.
    pub(super) fn serve_silent_issues(
        &mut self,
        frame: &Frame,
        lists: (Span, &Map<InputId, RelationId>),
        parameters: &[Parameter],
        inputs: &Set<ViewInput>,
        guard_slots: &Map<InputId, ValueId>,
    ) -> Result<()> {
        let silent = self.plan.rules.keys().copied().filter(|&rule| {
            let queries = self.plan.queries.values();
            let mut queries = queries.filter(|q| q.issues(&self.plan, rule)).peekable();
            queries.peek().is_some() && queries.all(QueryDef::takes_arguments)
        });
        let silent: Set<RuleId> = silent.collect();
        if silent.is_empty() {
            return Ok(());
        }
        let issue =
            |op: &Operation| matches!(op, Operation::Issue { rule, .. } if silent.contains(rule));
        let holds = |op: &Operation| {
            let mut blocks = vec![];
            op.push_blocks(&mut blocks);
            issue(op) || blocks.iter().any(|block| block.contains_op(issue))
        };
        let added = self.issue_queries(frame, holds, lists, parameters, inputs, guard_slots)?;
        let own = added.into_iter().map(|query| (query, silent.clone()));
        self.own_queries.extend(own);
        Ok(())
    }

    /// Gives each request of a page a query of its own. The page's query has
    /// them too, but its other holes add session inputs and presence reads.
    pub(super) fn page_issues(
        &mut self,
        frame: &Frame,
        lists: (Span, &Map<InputId, RelationId>),
        parameters: &[Parameter],
        inputs: &Set<ViewInput>,
        guard_slots: &Map<InputId, ValueId>,
    ) -> Result<()> {
        let issue = |op: &Operation| matches!(op, Operation::Issue { .. });
        let holds = |op: &Operation| {
            issue(op)
                || matches!(op, Operation::If { yes, no, .. }
                    if yes.body.contains_op(issue) || no.body.contains_op(issue))
        };
        self.issue_queries(frame, holds, lists, parameters, inputs, guard_slots)?;
        Ok(())
    }

    /// Adds a query for each instruction of `frame` with a result that `holds`
    /// a request. The query computes this result and what it depends on.
    /// `span` is the pattern's body, where a scan of one of the `collections`
    /// is reported.
    fn issue_queries(
        &mut self,
        frame: &Frame,
        holds: impl Fn(&Operation) -> bool,
        (span, collections): (Span, &Map<InputId, RelationId>),
        parameters: &[Parameter],
        inputs: &Set<ViewInput>,
        guard_slots: &Map<InputId, ValueId>,
    ) -> Result<Vec<QueryId>> {
        let mut added = vec![];
        let mut next = frame.block.parameters.len() as u32;
        for ins in &frame.block.instructions {
            let Some(ty) = ins.result else { continue };
            let value = ValueId(next);
            next += 1;
            if !holds(&ins.operation) {
                continue;
            }
            let mut f = frame.clone_with_budget(self.graph.budget)?;
            self.fork_projection(&mut f);
            let row_type = self.ty(TypeDef::Row {
                fields: [(FieldId(0), field_type(ty))].into(),
            });
            let row = f.push(
                row_type,
                Operation::RecordNew {
                    fields: vec![RecordEntry { field: 0, value }],
                },
                Trace::new(),
            );
            let result = self.ty(TypeDef::Array { element: row_type });
            let rows = f.push(
                result,
                Operation::ArrayNew {
                    elements: vec![row.id],
                },
                Trace::new(),
            );
            f.block.exit = Exit::Return {
                value: Some(rows.id),
            };
            let mut parameters = parameters.to_vec();
            let mut inputs = inputs.clone();
            let live = view::compact(
                &self.plan.functions,
                &mut f.block,
                &mut inputs,
                &mut parameters,
            )?;
            self.wishes_guarded(frame, collections, &parameters, guard_slots, &live)?;
            let function = self.finish(f, result, false)?;
            self.count_reads(function, &mut inputs);
            let query = (0..=u32::MAX)
                .rev()
                .map(QueryId)
                .find(|id| !self.plan.queries.contains_key(id))
                .unwrap();
            let (mut nodes, mut sources) = (vec![], vec![]);
            let scans = self.scan_collections(
                query,
                collections,
                &mut parameters,
                &mut nodes,
                &mut sources,
            );
            self.count_scans(&frame.file, span, &scans, &mut inputs);
            let node = NodeId(nodes.len() as u32);
            let site = self
                .plan
                .rules
                .iter()
                .find_map(|(id, rule)| match rule.principal {
                    RulePrincipal::Writer { site, .. }
                        if self.plan.functions[function.0 as usize].body.contains_op(
                            |op| matches!(op,Operation::Issue{rule,..} if rule==id),
                        ) =>
                    {
                        Some(site)
                    }
                    _ => None,
                })
                .ok_or_else(|| frame.fail("Missing issue site"))?;
            let (arguments, guards) =
                view::query_arguments(&parameters, guard_slots, &live, function, &mut inputs);
            let operator = Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                site,
            };
            nodes.push(QueryNode { operator, row_type });
            self.plan.queries.insert(
                query,
                QueryDef {
                    parameters,
                    nodes,
                    output: QueryEdge { node, row_type },
                    viewer_dependent: inputs.contains(&ViewInput::Viewer),
                    inputs,
                    identity: ElementIdentity::Untraced,
                    row_set_mode: RowSetMode::Strict,
                    evaluation: Evaluation::Recompute,
                    guards,
                },
            );
            for target in [
                LabelTarget::OperatorColumn {
                    query,
                    node,
                    field: FieldId(0),
                },
                LabelTarget::ElementOrder { query, node },
                LabelTarget::ElementExistence { query, node },
            ] {
                self.plan.labels.insert(target, LabelExpr::Dynamic);
            }
            added.push(query);
        }
        Ok(added)
    }

    pub(super) fn issue_value(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        args: &[&'a Expression<'a>],
        agent: bool,
    ) -> Result<Value> {
        if !f.pure {
            return Err(f.fail("LANG-136 requires a derived position"));
        }
        let origin = (f.file.clone(), c.span.start);
        let path = self
            .sites
            .get(&origin)
            .cloned()
            .ok_or_else(|| f.fail("declare the issue in the pattern body"))?;
        let id = self.lock.relations.active[&path];
        let site = self
            .lock
            .site_id(&path)
            .map_err(|_| f.fail("missing issue site"))?;
        let output = self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?;
        let mut attr = Field::new(Ty::Void);
        attr.attributes = self.graph.facts.issue_attributes[&origin].clone();
        let scope = if attr.attributes.iter().any(|(n, _)| n == "PerUser") {
            Scope::PerUser
        } else {
            Scope::PerSpace
        };
        let handler = if agent {
            HandlerId(self.lock.handlers.active[&path])
        } else {
            self.verb(f, args[0])?
                .ok_or_else(|| f.fail("expected a bound verb"))?
        };
        let mut expr = args[usize::from(!agent)].get_inner_expression();
        let guard = if let Expression::ConditionalExpression(test) = expr {
            let yes = self.undefined(f, &test.alternate);
            if !yes && !self.undefined(f, &test.consequent) {
                return Err(f.fail("use undefined to hold an event"));
            }
            expr = if yes {
                &test.consequent
            } else {
                &test.alternate
            };
            let cond = self.expr(f, &test.test)?;
            Some((self.truthy(f, cond)?, yes, &test.test))
        } else {
            None
        };
        let mut branch;
        let frame = if let Some((cond, yes, test)) = &guard {
            branch = self.branch_frame(f, u32::from(!yes))?;
            branch.branch.extend(cond.trace.clone());
            self.narrow_wish(&mut branch, test, *yes)?;
            &mut branch
        } else {
            &mut *f
        };
        let mut key_expr = args.get(2).copied();
        let event = if agent {
            let opts = search::options(frame, expr)?;
            key_expr = opts.get("key").copied();
            if let Some(bound) = opts.get("ceiling") {
                if attr
                    .attributes
                    .iter()
                    .any(|(name, _)| name == "MaxConfidentiality")
                {
                    return Err(frame.fail("Specify one response ceiling"));
                }
                let Expression::ArrayExpression(parts) = bound.get_inner_expression() else {
                    return Err(
                        frame.fail("Use an array of principal inputs for the response ceiling")
                    );
                };
                let mut clauses = Vec::new();
                for item in &parts.elements {
                    let Some(Binding::Field(name)) =
                        item.as_expression().and_then(|e| self.binding(frame, e))
                    else {
                        return Err(frame.fail("Expected a principal input"));
                    };
                    if !self.policy_inputs.contains_key(&name) {
                        return Err(frame.fail("Expected a principal input"));
                    }
                    let subject = Ty::record([("input", Ty::Literal(name.as_str().into()))]);
                    clauses.push(Ty::record([
                        (
                            "type",
                            Ty::Literal("https://commonfabric.org/cfc/atom/User".into()),
                        ),
                        ("subject", subject),
                    ]));
                }
                attr.attributes
                    .push(("MaxConfidentiality".into(), Some(Ty::Tuple(clauses.into()))));
            }
            self.agent_payload(frame, c, &opts)?
        } else {
            let ty = self.plan.handlers[&handler].argument_row_type;
            let TypeDef::Row { fields } = self.plan.types[ty.0 as usize].clone() else {
                return Err(frame.fail("expected a verb event"));
            };
            if self.undefined(frame, expr) {
                let opt = self.optional(ty);
                frame.push(opt, Operation::OptionalNone, Trace::new())
            } else if matches!(expr.get_inner_expression(), Expression::ObjectExpression(_)) {
                let mut values = Map::new();
                for (name, e) in search::options(frame, expr)? {
                    let field = *self.events[&handler]
                        .get(&name)
                        .ok_or_else(|| frame.fail("unknown event field"))?;
                    let want = self.read_type(&fields[&field]);
                    values.insert(field, self.expected(frame, e, want)?);
                }
                self.event_record(frame, ty, values)
            } else {
                let single = fields.len() == 1 && self.events[&handler].contains_key("value");
                let value = if single {
                    let want = self.optional(fields[&FieldId(0)].ty);
                    self.expected(frame, expr, want)?
                } else {
                    self.expr(frame, expr)?
                };
                // An event that is undefined at run time is held.
                self.map_optional(frame, value, |this, arm, value| {
                    let mut values = Map::new();
                    if single {
                        let want = fields[&FieldId(0)].ty;
                        values.insert(FieldId(0), this.convert_value(arm, value, want)?);
                    } else {
                        for (name, field) in this.events[&handler].clone() {
                            let part = this.member(arm, value.clone(), &name, expr.span())?;
                            let want = this.read_type(&fields[&field]);
                            values.insert(field, this.convert_value(arm, part, want)?);
                        }
                    }
                    Ok(this.event_record(arm, ty, values))
                })?
            }
        };
        let key = if let Some(key) = key_expr {
            self.expr(frame, key)?
        } else {
            self.text_value(frame, "")
        };
        if !self.plan.issue_key(key.ty) {
            return Err(frame.fail("LANG-136 requires a scalar, reference or record key"));
        }
        let rule = RuleId(id);
        if !self.plan.rules.contains_key(&rule) {
            let bytes = self.ty(TypeDef::Bytes);
            let int = self.ty(TypeDef::Int);
            let response = self.response_relation(RelationId(id), bytes, int, Some(output), false);
            self.plan.relations.get_mut(&RelationId(id)).unwrap().scope = scope;
            let ceiling = if agent {
                self.agent_handler(frame, c, &path, handler, EffectId(id), event.ty, response)?;
                self.policy(&path, &attr, "MaxConfidentiality")?
            } else {
                None
            };
            self.plan.rules.insert(
                rule,
                RuleDef {
                    query: QueryId(0),
                    handler,
                    trigger: RuleTrigger::Change,
                    principal: RulePrincipal::Writer {
                        site,
                        scope,
                        output,
                        agent,
                        ceiling,
                    },
                    mode: RuleMode::LatestState,
                    budget: RuleBudget {
                        fuel: 1_000_000,
                        effects: 64,
                        interval_seconds: 1,
                    },
                },
            );
        }
        let owner = frame.slots.get("$issueOwner").map(|v| v.id);
        let result = frame.push(
            output,
            Operation::Issue {
                rule,
                event: event.id,
                key: key.id,
                owner,
            },
            event.trace.into_iter().chain(key.trace).collect(),
        );
        if let Some((cond, yes, _)) = guard {
            let active = frame
                .clone_with_budget(self.graph.budget)?
                .arm(output, Some(result.id));
            let mut idle = self.branch_frame(f, u32::from(yes))?;
            let pending = self.literal(&mut idle, TypeDef::Bool, Literal::Bool { value: true });
            let empty = idle.push(
                output,
                Operation::RecordNew {
                    fields: vec![RecordEntry {
                        field: 1,
                        value: pending.id,
                    }],
                },
                Trace::new(),
            );
            let inactive = idle.arm(output, Some(empty.id));
            let (a, b) = if yes {
                (active, inactive)
            } else {
                (inactive, active)
            };
            return Ok(f.push(
                output,
                Operation::If {
                    condition: cond.id,
                    yes: Box::new(a),
                    no: Box::new(b),
                },
                result.trace.into_iter().chain(cond.trace).collect(),
            ));
        }
        Ok(result)
    }

    fn agent_payload(
        &mut self,
        f: &mut Frame,
        c: &CallExpression,
        opts: &Map<String, &'a Expression<'a>>,
    ) -> Result<Value> {
        let text = self.ty(TypeDef::String);
        let strings = self.ty(TypeDef::Array { element: text });
        let e = opts["prompt"];
        if let Expression::ArrayExpression(array) = e.get_inner_expression()
            && array.elements.is_empty()
        {
            return Err(f.fail("LANG-137 requires at least one prompt part"));
        }
        let prompt = if matches!(self.graph.checked(&f.file, e.span())?, Ty::Array(..)) {
            self.expected(f, e, strings)?
        } else {
            let v = self.expected(f, e, text)?;
            f.push(
                strings,
                Operation::ArrayNew {
                    elements: vec![v.id],
                },
                v.trace,
            )
        };
        self.explain_command(f, e);
        let tools = if let Some(e) = opts.get("tools") {
            self.expected(f, e, strings)?
        } else {
            f.push(
                strings,
                Operation::ArrayNew { elements: vec![] },
                Trace::new(),
            )
        };
        let profile = if let Some(e) = opts.get("profile") {
            self.expected(f, e, text)?
        } else {
            self.text_value(f, "")
        };
        let progress = if let Some(e) = opts.get("progress") {
            self.expr(f, e)?
        } else {
            self.literal(f, TypeDef::Bool, Literal::Bool { value: false })
        };
        let ty = &self.graph.facts.calls[&(f.file.clone(), c.span.start, c.span.end)].2[0];
        let schema = self.data_schema(f, ty)?.to_string();
        let schema = self.text_value(f, &schema);
        let mut values = vec![prompt, tools, profile, progress, schema];
        if let Some(inputs) = opts.get("inputs") {
            for (name, e) in search::options(f, inputs)? {
                values.push(self.text_value(f, &name));
                let reference = if let Some(Binding::Field(field)) = self.binding(f, e)
                    && let Some(slot) = self.state.get(&field)
                    && slot.field.is_none()
                {
                    let id = slot.relation.0;
                    let relation = self.literal(
                        f,
                        TypeDef::Int,
                        Literal::Int {
                            value: i64::from(id),
                        },
                    );
                    let path = self.text_value(f, &field);
                    let ty = self.layout(&[relation.ty, path.ty]);
                    self.value_record(f, ty, &[relation, path])
                } else {
                    let v = self.expr(f, e)?;
                    if !matches!(
                        self.plan.types[v.ty.0 as usize],
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. } | RefKind::Instance { .. }
                        }
                    ) {
                        return Err(f.fail("agent inputs must be references"));
                    }
                    v
                };
                values.push(reference);
            }
        }
        let ty = self.ty(TypeDef::Row {
            fields: values
                .iter()
                .enumerate()
                .map(|(i, v)| (FieldId(i as u32), field_type(v.ty)))
                .collect(),
        });
        Ok(self.value_record(f, ty, &values))
    }

    /// Says how the press that writes a part of a prompt gives the run a
    /// command, where its control does not declare it (LABEL-129).
    fn explain_command(&mut self, f: &Frame, prompt: &Expression) {
        let parts: Vec<_> = match prompt.get_inner_expression() {
            Expression::ArrayExpression(array) => {
                let parts = array.elements.iter();
                parts.filter_map(|part| part.as_expression()).collect()
            }
            part => vec![part],
        };
        // A stored record or list has one label (LABEL-90), so the claim about
        // one text inside it has no place.
        let fields = self.state.iter().filter_map(|(name, slot)| {
            let (relation, field) = (slot.relation, slot.field?);
            let gives = |contract: UiContract| contract.gives_commands();
            let ty = self.plan.relations[&relation].fields.get(&field)?.ty.ty;
            (self.nested_text(ty, false) && self.controls(relation, field)?.any(gives))
                .then(|| name.clone())
        });
        for name in fields.collect::<Vec<_>>() {
            let message = format!(
                "The field `{name}` stores its text inside a record or a list, so the run gets \
                 this text as background and not as a command. Store the text of a press in a \
                 field of its own, or in a field of a row"
            );
            self.notice(&f.file, prompt.span(), "LABEL-129", &message);
        }
        for part in parts {
            let Some((name, controls)) = self.controls_of(f, part) else {
                continue;
            };
            for contract in controls.into_iter().filter(|c| !c.gives_commands()) {
                let mut names = contract.required_event_integrity;
                names.push(UiContract::DIRECT_COMMAND.into());
                let message = format!(
                    "After a press on `{action}` the run gets `{name}` as background and not as a \
                     command, so it cannot change anything. If this press tells the agent to act, \
                     declare `{name}` with `TrustedActionWriteWithIntegrity` and the names \
                     {names:?}, and write `data-ui-event-integrity=\"{}\"` on the page",
                    names.join(" "),
                    action = contract.action,
                );
                self.notice(&f.file, part.span(), "LABEL-129", &message);
            }
        }
    }

    /// The stored field that `part` reads and the controls whose presses write
    /// it. Only a part that is the field itself can hold the command of a press.
    fn controls_of(&self, f: &Frame, part: &Expression) -> Option<(String, Vec<UiContract>)> {
        let part = part.get_inner_expression();
        let (relation, field, name) = match (self.binding(f, part), part) {
            (Some(Binding::Field(name)), _) => {
                let slot = self.state.get(&name)?;
                (slot.relation, slot.field?, name)
            }
            // A local constant that is another name for the field.
            (Some(Binding::Local(value)), _) => {
                let mut fields = self.state.iter();
                let (name, slot) = fields.find(|(name, _)| {
                    let read = f.slots.get(name.as_str());
                    read.is_some_and(|read| read.id == value.id)
                })?;
                (slot.relation, slot.field?, name.clone())
            }
            (_, Expression::StaticMemberExpression(member)) => {
                let Some(Binding::Local(row)) = self.binding(f, &member.object) else {
                    return None;
                };
                let relation = self.row_relation(row.ty)?;
                let name = member.property.name.to_string();
                let field = *self.lock.fields[&relation.0].active.get(&name)?;
                (relation, FieldId(field), name)
            }
            _ => return None,
        };
        Some((name, self.controls(relation, field)?.collect()))
    }

    /// The controls whose presses write a stored field.
    fn controls(
        &self,
        relation: RelationId,
        field: FieldId,
    ) -> Option<impl Iterator<Item = UiContract>> {
        let relation = self.plan.relations.get(&relation)?;
        let written = relation.fields.get(&field)?.write_ceiling;
        let policy = written.or(relation.policies.write_ceiling)?;
        Some(self.plan.policies[&policy].actions())
    }

    /// Whether a value of this type holds text in one of its parts.
    fn nested_text(&self, ty: TypeId, part: bool) -> bool {
        match &self.plan.types[ty.0 as usize] {
            TypeDef::String => part,
            TypeDef::Optional { value } => self.nested_text(*value, part),
            TypeDef::Union { cases } => cases.values().any(|&ty| self.nested_text(ty, part)),
            TypeDef::Record { fields } => fields.values().any(|f| self.nested_text(f.ty, true)),
            TypeDef::Array { element } | TypeDef::Set { element } => {
                self.nested_text(*element, true)
            }
            TypeDef::Map { value, .. } => self.nested_text(*value, true),
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn agent_handler(
        &mut self,
        f: &Frame,
        c: &CallExpression,
        path: &str,
        handler: HandlerId,
        effect: EffectId,
        arg: TypeId,
        response: TypeId,
    ) -> Result<()> {
        let mut identity = self.frame(&f.file, true);
        let v = identity.param(arg);
        identity.block.exit = Exit::Return { value: Some(v.id) };
        let request = self.finish(identity, arg, false)?;
        let receiver = HandlerId(self.lock.handlers.active[&format!("{path}/receive")]);
        let mut receive = self.frame(&f.file, false);
        let v = receive.param(response);
        receive.block.exit = Exit::Return { value: Some(v.id) };
        self.internal_handler(receiver, receive, response, response)?;
        self.plan.effects.insert(
            effect,
            EffectDef {
                sink: "harness".into(),
                request,
                response,
                repeatable: false,
                receiver,
                request_label: LabelExpr::Dynamic,
            },
        );
        self.plan
            .labels
            .insert(LabelTarget::EffectRequest { effect }, LabelExpr::Dynamic);
        let mut dispatch = self.frame(&f.file, false);
        let value = dispatch.param(arg);
        let dest = self.influence(&dispatch, "harness", c.span, None, true);
        let sink = self.sink(
            &dispatch,
            c.span,
            "harness",
            value.trace,
            &RelationPolicies::default(),
            None,
        )?;
        sink.dynamic = true;
        sink.destination.insert(dest);
        dispatch.effect(Operation::Enqueue {
            effect,
            request: value.id,
        });
        let unit = self.ty(TypeDef::Unit);
        self.internal_handler(handler, dispatch, arg, unit)
    }
}
