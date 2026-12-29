//! Typed connector requests share the ordinary projection, handler and
//! response relation lowering. Only the host resolves the sink and its digest.

use super::*;
use serde_json::{Value as Json, json};

type Options<'a> = Map<String, &'a Expression<'a>>;

fn request_options<'a>(f: &Frame, c: &'a CallExpression<'a>) -> Result<Options<'a>> {
    let [arg] = c.arguments.as_slice() else {
        return Err(f.fail("expected one request options object"));
    };
    search::options(
        f,
        arg.as_expression()
            .ok_or_else(|| f.fail("expected explicit request options"))?,
    )
}

fn string(f: &Frame, opts: &Options<'_>, name: &str, default: &str) -> Result<String> {
    match opts.get(name) {
        None => Ok(default.into()),
        Some(Expression::StringLiteral(s)) if !s.value.is_empty() => Ok(s.value.to_string()),
        _ => Err(f.fail(&format!("use a nonempty literal {name}"))),
    }
}

fn limit(f: &Frame, opts: &Options<'_>, name: &str, default: u32) -> Result<u32> {
    match opts.get(name) {
        None => Ok(default),
        Some(Expression::NumericLiteral(n))
            if n.value.fract() == 0. && (0.0..=u32::MAX as f64).contains(&n.value) =>
        {
            Ok(n.value as u32)
        }
        _ => Err(f.fail(&format!("use a nonnegative integer {name}"))),
    }
}

fn schema(t: &Ty) -> Json {
    match t {
        Ty::Optional(t) => schema(t),
        Ty::Array(t, _) => json!({"type":"array","items":schema(t)}),
        Ty::String => json!({"type":"string"}),
        Ty::Literal(value) => {
            json!({"type":"string","const":String::from_utf16_lossy(&value.to_utf16())})
        }
        Ty::Numeric(n) => json!({"type":"number","const":n.parse::<f64>().ok()}),
        Ty::Boolean(b) => json!({"type":"boolean","const":b}),
        Ty::Union(items) if items.iter().all(|item| matches!(item, Ty::Literal(_))) => {
            let names = items
                .iter()
                .filter_map(|item| match item {
                    Ty::Literal(name) => Some(name),
                    _ => None,
                })
                .collect::<Set<_>>();
            json!({"type":"string","enum":names.iter().map(|n| String::from_utf16_lossy(&n.to_utf16())).collect::<Vec<_>>()})
        }
        Ty::Union(items) if t.printable() => {
            // The scalar layout shares one tag across literals of each primitive.
            let mut cases: Vec<Json> = vec![];
            for item in items.iter() {
                let member = schema(item);
                if let Some(case) = cases.iter_mut().find(|c| c["type"] == member["type"]) {
                    if let Some(value) = member.get("const") {
                        if let Some(values) = case["enum"].as_array_mut() {
                            values.push(value.clone());
                        }
                    } else {
                        *case = member;
                    }
                } else if let Some(value) = member.get("const") {
                    cases.push(json!({"type":member["type"],"enum":[value]}));
                } else {
                    cases.push(member);
                }
            }
            json!({"anyOf":cases})
        }
        // The cases have the order of the plan's union.
        Ty::Nullable(t) => json!({"anyOf":[{"type":"null"},schema(t)]}),
        Ty::Number => json!({"type":"number"}),
        Ty::Bool => json!({"type":"boolean"}),
        Ty::Record(fields) | Ty::Headers(fields) | Ty::Row(_, fields) => {
            json!({"type":"object","additionalProperties":false,
            "required":fields.iter().filter_map(|(k,f)|(!matches!(f.ty,Ty::Optional(_))).then_some(k)).collect::<Vec<_>>(),
            "properties":fields.iter().map(|(k,f)|(k,schema(&f.ty))).collect::<Map<_,_>>() })
        }
        _ => Json::Null,
    }
}

/// The function that computes a request, and what the demand rule's query
/// passes to it.
pub(super) struct RequestProjection {
    pub values: Vec<ValueId>,
    pub nodes: Vec<QueryNode>,
    pub sources: Vec<QueryEdge>,
    pub parameters: Vec<Parameter>,
    pub inputs: Set<ViewInput>,
}

/// How a pattern reads the response to a request.
#[derive(Clone, Copy)]
pub(super) enum Response {
    /// The host stores the vector and answers from its own index.
    Embedding,
    Dialog {
        input: InputId,
        max: u32,
    },
    Typed {
        output: TypeId,
        max: u32,
    },
}

impl<'a> Lower<'a, '_> {
    /// Binds the transcript of each dialog, and records the parameters and
    /// inputs that a request in the pattern body can read.
    pub(super) fn response_inputs(
        &mut self,
        f: &mut Frame,
        parameters: &mut Vec<Parameter>,
        inputs: &mut Set<ViewInput>,
    ) -> Result<()> {
        for ((file, start), path) in self.sites.clone() {
            let Some(&number) = self.lock.exports.active.get(&format!("response:{path}")) else {
                continue;
            };
            let Some((_, (call, op, _))) = self
                .graph
                .facts
                .calls
                .range((file.clone(), start, 0)..=(file.clone(), start, u32::MAX))
                .next()
            else {
                return Err(f.fail("missing request"));
            };
            if !matches!(op, Ty::Author(name) if name == "llmDialog") {
                continue;
            }
            let messages = crate::table::DIALOG_FIELDS[0];
            let list = self
                .graph
                .checked(&file, call.span)?
                .fields()
                .and_then(|fields| fields.get(messages))
                .ok_or_else(|| f.fail("missing dialog messages"))?
                .ty
                .clone();
            let ty = self.scalar(&Ty::record([(messages, list), ("pending", Ty::Bool)]))?;
            let input = InputId(number);
            let fields = vec![
                LiteralField {
                    field: 0,
                    value: Literal::Array { elements: vec![] },
                },
                LiteralField {
                    field: 1,
                    value: Literal::Bool { value: false },
                },
            ];
            let default = Some(self.constant(ty, Literal::Record { fields }));
            self.plan.inputs.insert(
                input,
                InputDef {
                    ty,
                    kind: InputKind::Value,
                    scope: None,
                    wish: None,
                    default,
                    requires_integrity: None,
                },
            );
            let v = f.param(ty);
            parameters.push(Parameter {
                id: ParameterId(v.id.0),
                ty,
                source: ParameterSource::Input { input },
            });
            inputs.insert(ViewInput::Binding { input });
            f.slots.insert(path, v);
        }
        self.request_parameters = parameters.clone();
        self.request_inputs = inputs.clone();
        Ok(())
    }

    /// The stored row that a list callback at the top level of the pattern
    /// receives. It follows the parameters of the pattern body.
    fn request_row(&self, f: &Frame) -> Option<(ValueId, TypeId)> {
        let at = self.request_parameters.len();
        let base = f.slots.get("$issueOwner")?;
        (base.id.0 as usize == at).then_some((base.id, base.ty))
    }

    // Retain only the actual payload dependencies. A viewer cannot supply a
    // replacement payload through the parameter list of a public query.
    pub(super) fn request_projection(
        &mut self,
        f: &Frame,
        payload: &Value,
        projection: &mut Frame,
        int: TypeId,
    ) -> Result<RequestProjection> {
        if !f.path.is_empty() || !f.pure || !f.calls.is_empty() {
            return Err(f.fail(
                "declare a request in the pattern body or in a map over stored rows, outside a helper, an inner loop or an if statement. The callback of the map does not use the index. In a returned list it does not use a value computed before the map either. Write that expression in the request",
            ));
        }
        let mut parameters = self.request_parameters.clone();
        let row = self.request_row(f);
        if let Some((id, ty)) = row {
            parameters.push(Parameter {
                id: ParameterId(id.0),
                ty,
                source: ParameterSource::Caller,
            });
        } else if f.block.parameters.len() > parameters.len() {
            return Err(f.fail(
                "a request in a list needs the stored row. Put it in a map directly over the stored list, or over its filter, toSorted or slice",
            ));
        }
        let mut body = f.clone_with_budget(self.graph.budget)?;
        self.fork_projection(&mut body);
        body.block.exit = Exit::Return {
            value: Some(payload.id),
        };
        let mut inputs = self.request_inputs.clone();
        let slots = view::compact(
            &self.plan.functions,
            &mut body.block,
            &mut inputs,
            &mut parameters,
        )?;
        if body.block.reads_viewer_role() {
            return Err(Error::error(
                &f.file,
                "LANG-125",
                "A rule cannot read the viewer's role",
            ));
        }
        let row = row.and_then(|(id, _)| slots.get(&id));
        let mut nodes = vec![];
        let mut sources = vec![];
        let mut retained = vec![];
        // Sources precede the scalar arguments of the applied function.
        let (lists, scalars): (Vec<_>, Vec<_>) = parameters.into_iter().partition(|p| {
            matches!(p.source, ParameterSource::Input { input }
                if self.state.values().any(|s| s.input == input && s.field.is_none()))
        });
        let mut args = Map::new();
        for p in lists {
            let ParameterSource::Input { input } = p.source else {
                unreachable!()
            };
            let relation = self
                .state
                .values()
                .find(|slot| slot.input == input)
                .unwrap()
                .relation;
            let TypeDef::Array { element } = self.plan.types[p.ty.0 as usize] else {
                return Err(f.fail("expected a stored list"));
            };
            let node = NodeId(nodes.len() as u32);
            nodes.push(QueryNode {
                row_type: element,
                operator: Operator::Scan { relation },
            });
            sources.push(QueryEdge {
                node,
                row_type: element,
            });
            inputs.insert(ViewInput::Relation { relation });
            args.insert(p.id, projection.param(p.ty).id);
        }
        for p in scalars {
            inputs.insert(match p.source {
                ParameterSource::Input { input } if self.plan.inputs[&input].ty == p.ty => {
                    ViewInput::Binding { input }
                }
                ParameterSource::Viewer => ViewInput::Viewer,
                ParameterSource::CurrentDate => ViewInput::CurrentDate,
                ParameterSource::TimeBucket { seconds } => ViewInput::TimeBucket { seconds },
                ParameterSource::Caller if row.is_some_and(|id| id.0 == p.id.0) => {
                    args.insert(p.id, projection.param(p.ty).id);
                    retained.push(p);
                    continue;
                }
                ParameterSource::Caller => {
                    return Err(f.fail(
                        "a request cannot use the argument of an exported query. Store the value in a field first",
                    ));
                }
                _ => return Err(f.fail("use stored fields for this request")),
            });
            args.insert(p.id, projection.param(p.ty).id);
            retained.push(p);
        }
        let function = self.finish(body, payload.ty, false)?;
        let reads = &self.plan.functions[function.0 as usize].effects.reads;
        inputs.extend(
            reads
                .relations
                .iter()
                .map(|&relation| ViewInput::Relation { relation }),
        );
        let interval = projection.param(int);
        let value = projection.push(
            payload.ty,
            Operation::Call {
                function,
                arguments: args.into_values().collect(),
            },
            payload.trace.clone(),
        );
        Ok(RequestProjection {
            values: vec![value.id, interval.id],
            nodes,
            sources,
            parameters: retained,
            inputs,
        })
    }

    /// Returns the freshness interval of a request in milliseconds, or 0 for a
    /// request without one.
    pub(super) fn freshness_interval(&self, f: &Frame, opts: &Options<'_>) -> Result<i64> {
        let least = MIN_PERIOD_SECONDS * 1000;
        match opts.get("freshness_interval_ms") {
            None => Ok(0),
            Some(Expression::NumericLiteral(n))
                if n.value.fract() == 0.0
                    && (least as f64..=9_007_199_254_740_991.0).contains(&n.value) =>
            {
                Ok(n.value as i64)
            }
            Some(value) => Err(self.graph.error(
                &f.file,
                value.span(),
                "EFFECT-27",
                format!(
                    "Use a whole number of milliseconds as the freshness interval, at least {least} (one minute)"
                ),
            )),
        }
    }

    fn option_text(&mut self, f: &mut Frame, o: &Options<'a>, key: &str) -> Result<Value> {
        if let Some(e) = o.get(key) {
            let ty = self.ty(TypeDef::String);
            self.expected(f, e, ty)
        } else {
            Ok(self.text_value(f, ""))
        }
    }
    pub(super) fn text_value(&mut self, f: &mut Frame, s: &str) -> Value {
        self.literal(f, TypeDef::String, Literal::String { value: s.into() })
    }
    pub(super) fn data_schema(&self, f: &Frame, ty: &Ty) -> Result<Json> {
        let mut check = vec![ty];
        while let Some(data) = check.pop() {
            match data {
                Ty::Row(key, _) if self.row_types.contains_key(key) => {
                    return Err(f.fail("EFFECT-41 forbids stored row references in connector data"));
                }
                Ty::Record(fields) | Ty::Row(_, fields) => {
                    check.extend(fields.values().map(|f| &f.ty))
                }
                Ty::Array(t, _) | Ty::Optional(t) | Ty::Nullable(t) => check.push(t),
                Ty::Union(items) if data.printable() => check.extend(items.iter()),
                Ty::Number
                | Ty::Bool
                | Ty::String
                | Ty::Boolean(_)
                | Ty::Numeric(_)
                | Ty::Literal(_) => {}
                _ => return Err(f.fail("EFFECT-41 requires plain JSON data without references")),
            }
        }
        Ok(schema(ty))
    }

    fn demand_text(&mut self, f: &mut Frame, o: &Options<'a>, key: &str) -> Result<Value> {
        let expr = o.get(key).ok_or_else(|| f.fail("missing request input"))?;
        let ty = self.ty(TypeDef::String);
        let ty = if self.undefined(f, expr)
            || matches!(self.graph.checked(&f.file, expr.span())?, Ty::Optional(_))
        {
            self.optional(ty)
        } else {
            ty
        };
        self.expected(f, expr, ty)
    }

    fn http(
        &mut self,
        f: &mut Frame,
        o: &Options<'a>,
        derived: bool,
        expects: Option<&str>,
    ) -> Result<Value> {
        let url = o.get("url").ok_or_else(|| f.fail("fetch requires a url"))?;
        let method = string(f, o, "method", "GET")?;
        if (method == "GET") != derived || (derived && o.contains_key("body")) {
            return Err(self.graph.error(
                &f.file,
                url.span(),
                "EFFECT-21",
                "Use GET for demand and enqueue mutations in a handler",
            ));
        }
        let url = if derived {
            self.demand_text(f, o, "url")?
        } else {
            self.option_text(f, o, "url")?
        };
        let method = self.text_value(f, &method);
        let body = self.option_text(f, o, "body")?;
        let mut values = vec![url, method, body];
        if let Some(expects) = expects {
            values.push(self.text_value(f, expects));
        }
        let ty = self.layout(&values.iter().map(|v| v.ty).collect::<Vec<_>>());
        Ok(self.value_record(f, ty, &values))
    }

    pub(super) fn request_value(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        name: &str,
        guard: Option<(&Frame, &Value, u32)>,
    ) -> Result<Value> {
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| f.fail("declare a demand request in the pattern body"))?;
        let opts = request_options(f, c)?;
        let http = name.starts_with("fetch");
        let sink = string(f, &opts, "sink", if http { "http" } else { "model" })?;
        for k in opts.keys() {
            if !matches!(
                k.as_str(),
                "sink" | "maxRequests" | "freshness_interval_ms" | "repeatable" | "allow_demand"
            ) && !(if http {
                matches!(k.as_str(), "url" | "method") || k == "responseHeaders" && name == "fetch"
            } else {
                matches!(
                    k.as_str(),
                    "prompt" | "system" | "model" | "maxTokens" | "context" | "key"
                )
            }) {
                return Err(f.fail(&format!("unsupported {name} option {k}")));
            }
        }
        let descriptor = match self.graph.facts.calls[&(f.file.clone(), c.span.start, c.span.end)]
            .2
            .first()
        {
            Some(ty) => self.data_schema(f, ty)?.to_string(),
            None => String::new(),
        };
        let payload = if http {
            let expects = match name {
                "fetchJson" => Some(descriptor),
                "fetch" => {
                    let checked = self.graph.checked(&f.file, c.span)?;
                    let response = checked
                        .fields()
                        .map(|fields| schema(&fields["result"].ty))
                        .ok_or_else(|| f.fail("missing response"))?;
                    Some(json!({ "response": response }).to_string())
                }
                _ => None,
            };
            self.http(f, &opts, true, expects.as_deref())?
        } else {
            let descriptor = self.text_value(f, &descriptor);
            let prompt = self.demand_text(f, &opts, "prompt")?;
            let system = self.option_text(f, &opts, "system")?;
            let model = self.option_text(f, &opts, "model")?;
            let tokens = limit(f, &opts, "maxTokens", 0)?;
            let tokens = self.literal(
                f,
                TypeDef::Int,
                Literal::Int {
                    value: tokens.into(),
                },
            );
            let mut values = vec![prompt, system, model, tokens, descriptor];
            if let Some(context) = opts.get("context") {
                let checked = self.graph.checked(&f.file, context.span())?.clone();
                let shape = self.data_schema(f, &checked)?;
                let ty = self.scalar(&checked)?;
                values.push(self.expected(f, context, ty)?);
                values.push(self.text_value(f, &shape.to_string()));
            }
            // The key comes last. The runtime takes it out of what it sends.
            if let Some(key) = opts.get("key") {
                let value = self.expr(f, key)?;
                if !self.plan.issue_key(value.ty) {
                    let optional = |ty: TypeId| {
                        matches!(self.plan.types[ty.0 as usize], TypeDef::Optional { .. })
                    };
                    let missing = match &self.plan.types[value.ty.0 as usize] {
                        TypeDef::Optional { .. } => true,
                        TypeDef::Record { fields } => {
                            fields.values().any(|f| f.optional || optional(f.ty))
                        }
                        _ => false,
                    };
                    let message = if missing {
                        "A part of the key can be missing. Say what to use then, as in `review.attempt ?? 0`"
                    } else {
                        "Use a scalar, a reference or a record of these as the key"
                    };
                    return Err(self.graph.error(&f.file, key.span(), "EFFECT-86", message));
                }
                values.push(value);
            }
            let ty = self.layout(&values.iter().map(|v| v.ty).collect::<Vec<_>>());
            self.value_record(f, ty, &values)
        };
        let interval = self.freshness_interval(f, &opts)?;
        let max = limit(f, &opts, "maxRequests", 64)?;
        let output = self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?;
        // Keep the condition in the independent request projection. An
        // inactive arm has no payload and evaluates none of its options.
        let guarded;
        let (frame, payload) = if let Some((parent, condition, index)) = guard {
            let mut outer = parent.clone_with_budget(self.graph.budget)?;
            let mut active = f.clone_with_budget(self.graph.budget)?;
            let mut inactive = self.branch_frame(parent, 1 - index)?;
            let ty = self.optional(payload.ty);
            let some = self.cast_value(&mut active, payload, ty, c.span)?;
            let none = inactive.push(ty, Operation::OptionalNone, Trace::new());
            let mut yes = Box::new(active.arm(ty, Some(some.id)));
            let mut no = Box::new(inactive.arm(ty, Some(none.id)));
            if index == 1 {
                std::mem::swap(&mut yes, &mut no);
            }
            let mut trace = some.trace;
            trace.extend(condition.trace.iter().cloned());
            let value = outer.push(
                ty,
                Operation::If {
                    condition: condition.id,
                    yes,
                    no,
                },
                trace,
            );
            guarded = outer;
            (&guarded, value)
        } else {
            (&*f, payload)
        };
        self.derived_request(
            frame,
            c.span,
            &sink,
            &payload,
            interval,
            Response::Typed { output, max },
        )?;
        let rule = RuleId(self.lock.relations.active[&path]);
        let query = self.plan.rules[&rule].query;
        let arguments = if self.plan.queries[&query]
            .parameters
            .iter()
            .any(|p| p.source == ParameterSource::Caller)
        {
            vec![f.slots["$issueOwner"].id]
        } else {
            vec![]
        };
        let mut trace = payload.trace;
        trace.insert(self.influence(f, &sink, c.span, None, true));
        let owner = f.slots.get("$issueOwner").map(|row| row.id);
        Ok(f.push(
            output,
            Operation::Request {
                rule,
                arguments,
                owner,
            },
            trace,
        ))
    }

    pub(super) fn enqueue_fetch(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<()> {
        if f.pure {
            return Err(f.fail("EFFECT-21 requires a handler"));
        }
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| {
                self.graph.error(
                    &f.file,
                    c.span,
                    "PLAN-61",
                    "A function outside a handler cannot call `fetch`. Declare the function in \
                     the handler.",
                )
            })?;
        let opts = request_options(f, c)?;
        if opts.contains_key("responseHeaders") {
            return Err(f.fail(
                "a handler does not wait for the response of `fetch`, so it cannot read \
                 `responseHeaders`",
            ));
        }
        if opts.keys().any(|k| {
            !matches!(
                k.as_str(),
                "sink" | "url" | "method" | "body" | "repeatable"
            )
        }) || opts
            .get("repeatable")
            .is_some_and(|e| !matches!(e,Expression::BooleanLiteral(b) if !b.value))
        {
            return Err(f.fail("invalid mutation options"));
        }
        let sink = string(f, &opts, "sink", "http")?;
        let payload = self.http(f, &opts, false, None)?;
        let effect = EffectId(self.lock.relations.active[&path]);
        let receiver = HandlerId(self.lock.handlers.active[&format!("{path}/receive")]);
        let mut body = self.frame(&f.file, true);
        let arg = body.param(payload.ty);
        body.block.exit = Exit::Return {
            value: Some(arg.id),
        };
        let request = self.finish(body, payload.ty, false)?;
        let int = self.ty(TypeDef::Int);
        let bytes = self.ty(TypeDef::Bytes);
        let response = self.ty(TypeDef::Row {
            fields: [
                (FieldId(0), field_type(int)),
                (FieldId(1), field_type(bytes)),
            ]
            .into(),
        });
        let mut receive = self.frame(&f.file, false);
        receive.param(response);
        let unit = self.ty(TypeDef::Unit);
        self.internal_handler(receiver, receive, response, unit)?;
        self.plan.effects.insert(
            effect,
            EffectDef {
                sink: sink.as_str().into(),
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
        let dest = self.influence(f, &sink, c.span, None, true);
        let flow = self.sink(f, c.span, &sink, payload.trace, &Default::default(), None)?;
        flow.dynamic = true;
        flow.destination.insert(dest);
        f.effect(Operation::Enqueue {
            effect,
            request: payload.id,
        });
        Ok(())
    }
    pub(super) fn dialog(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<Binding> {
        let opts = request_options(f, c)?;
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| f.fail("declare a dialog in the pattern body"))?;
        let sink = string(f, &opts, "sink", "model")?;
        if opts
            .keys()
            .any(|k| !matches!(k.as_str(), "sink" | "system" | "model" | "budget" | "tools"))
        {
            return Err(f.fail("unknown dialog option"));
        }
        let budget = opts
            .get("budget")
            .map(|v| search::options(f, v))
            .transpose()?
            .unwrap_or_default();
        let mut values = vec![self.option_text(f, &opts, "system")?];
        let limits = [
            ("turns", 32),
            ("stepsPerTurn", 8),
            ("hops", 16),
            ("chargePerRequest", 1),
            ("chargeLimit", 256),
        ];
        if budget
            .keys()
            .any(|k| !limits.iter().any(|(name, _)| name == k))
        {
            return Err(f.fail("unknown dialog budget"));
        }
        for (k, d) in limits {
            let n = limit(f, &budget, k, d)?;
            values.push(self.literal(f, TypeDef::Int, Literal::Int { value: n.into() }));
        }
        let mut bindings = Map::new();
        for (name, suffix, target) in [
            ("addMessage", "add", "append"),
            ("stop", "stop", "cancel"),
            ("clear", "clear", "reset"),
        ] {
            let id = HandlerId(self.lock.handlers.active[&format!("{path}/{suffix}")]);
            let mut fields = Map::new();
            let mut events = Map::new();
            if suffix == "add" {
                fields.insert(FieldId(0), field_type(self.ty(TypeDef::String)));
                events.insert("text".into(), FieldId(0));
            }
            self.events.insert(id, events);
            let arg = self.ty(TypeDef::Row { fields });
            let mut command = self.frame(&f.file, false);
            let event = command.param(arg);
            let destination = HandlerId(self.lock.handlers.active[&format!("{path}/{target}")]);
            let mut receiver = self.frame(&f.file, false);
            let data = receiver.param(arg);
            receiver.block.exit = Exit::Return {
                value: Some(data.id),
            };
            self.internal_handler(destination, receiver, arg, arg)?;
            let unit = self.ty(TypeDef::Unit);
            command.effect(Operation::Send {
                handler: destination,
                event: event.id,
            });
            self.internal_handler(id, command, arg, unit)?;
            bindings.insert(name.into(), Binding::Verb(id));
            values.push(self.literal(f, TypeDef::Int, Literal::Int { value: id.0.into() }));
        }
        let mut tools = Map::new();
        if let Some(e) = opts.get("tools") {
            for (name, expr) in search::options(f, e)? {
                let descriptor = if let Some(id) = self.verb(f, expr)? {
                    let (event, result) = self
                        .tool_signatures
                        .get(&id)
                        .ok_or_else(|| f.fail("expected a declared tool handler"))?;
                    if !matches!(event, Ty::Record(_) | Ty::Row(..)) {
                        return Err(f.fail("use a record event for a dialog tool"));
                    }
                    let input = self.data_schema(f, event)?;
                    let result = if matches!(result, Ty::Void) {
                        json!("unit")
                    } else {
                        self.data_schema(f, result)?
                    };
                    self.tools.insert(id);
                    json!({"kind":"verb","handler":id.0,"input":input,"result":result})
                } else {
                    let target =
                        if matches!(expr.get_inner_expression(), Expression::ObjectExpression(_)) {
                            let options = search::options(f, expr)?;
                            if options.len() != 2 || string(f, &options, "kind", "")? != "view" {
                                return Err(f.fail("expected a view tool"));
                            }
                            *options
                                .get("view")
                                .ok_or_else(|| f.fail("missing tool view"))?
                        } else {
                            expr
                        };
                    let (id, signature, _) = match target.get_inner_expression() {
                        Expression::StringLiteral(name) => self.tool_views.get(name.value.as_str()),
                        Expression::Identifier(ident) => {
                            self.graph.symbol(&f.file, ident).and_then(|key| {
                                self.tool_views
                                    .values()
                                    .find(|(_, _, symbol)| symbol.as_ref() == Some(&key))
                            })
                        }
                        _ => None,
                    }
                    .ok_or_else(|| f.fail("bind an exported view or verb for each tool"))?;
                    let (arg, ret) = match signature {
                        Ty::Function(args, ret, crate::types::Effect::PURE) if args.len() == 1 => {
                            (&args[0], ret.as_ref())
                        }
                        other => (&Ty::record([]), other),
                    };
                    if !matches!(arg, Ty::Record(_) | Ty::Row(..)) {
                        return Err(f.fail("use record parameters for a view tool"));
                    }
                    json!({"kind":"view","view":id.0,"input":self.data_schema(f,arg)?,"result":self.data_schema(f,ret)?})
                };
                tools.insert(name, descriptor);
            }
        }
        values.push(self.text_value(f, &json!(tools).to_string()));
        values.push(self.option_text(f, &opts, "model")?);
        let ty = self.layout(&values.iter().map(|v| v.ty).collect::<Vec<_>>());
        let payload = self.value_record(f, ty, &values);
        let input = InputId(self.lock.exports.active[&format!("response:{path}")]);
        self.derived_request(
            f,
            c.span,
            &sink,
            &payload,
            0,
            Response::Dialog {
                input,
                max: limit(f, &budget, "stepsPerTurn", 8)?,
            },
        )?;
        let mut state = f.slots[&path].clone();
        state
            .trace
            .insert(self.influence(f, &sink, c.span, None, true));
        for name in crate::table::DIALOG_FIELDS {
            bindings.insert(
                name.into(),
                Binding::Local(self.member(f, state.clone(), name, c.span)?.into()),
            );
        }
        Ok(Binding::Dialog(bindings))
    }
}
