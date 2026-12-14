//! Typed connector requests share the ordinary projection, handler and
//! response relation lowering. Only the host resolves the sink and its digest.

use super::*;
use serde_json::{Value as Json, json};

type Options<'a> = Map<String, &'a Expression<'a>>;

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
        Ty::Number => json!({"type":"number"}),
        Ty::Bool => json!({"type":"boolean"}),
        Ty::Record(fields) | Ty::Row(_, fields) => {
            json!({"type":"object","additionalProperties":false,
            "required":fields.iter().filter_map(|(k,f)|(!matches!(f.ty,Ty::Optional(_))).then_some(k)).collect::<Vec<_>>(),
            "properties":fields.iter().map(|(k,f)|(k,schema(&f.ty))).collect::<Map<_,_>>() })
        }
        _ => Json::Null,
    }
}

impl<'a> Lower<'a, '_> {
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
            let Some((_, (call, _, _))) = self
                .graph
                .facts
                .calls
                .range((file.clone(), start, 0)..=(file.clone(), start, u32::MAX))
                .next()
            else {
                return Err(f.fail("missing request"));
            };
            let response = self.graph.checked(&file, call.span)?.clone();
            let ty =
                if let Some(fields) = response.fields().filter(|m| m.contains_key("addMessage")) {
                    self.scalar(&Ty::record([
                        (
                            crate::table::DIALOG_FIELDS[0],
                            fields[crate::table::DIALOG_FIELDS[0]].ty.clone(),
                        ),
                        ("pending", Ty::Bool),
                    ]))?
                } else {
                    self.scalar(&response)?
                };
            let input = InputId(number);
            let dialog = response
                .fields()
                .is_some_and(|m| m.contains_key("addMessage"));
            let mut fields = vec![];
            if dialog {
                fields.push(LiteralField {
                    field: 0,
                    value: Literal::Array { elements: vec![] },
                });
            }
            fields.push(LiteralField {
                field: 1,
                value: Literal::Bool { value: !dialog },
            });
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
        Ok(())
    }

    // Retain only the actual payload dependencies. A viewer cannot supply a
    // replacement payload through the parameter list of a public query.
    pub(super) fn request_projection(
        &mut self,
        f: &Frame,
        payload: &Value,
        projection: &mut Frame,
        int: TypeId,
    ) -> Result<(Vec<ValueId>, Vec<Parameter>, Set<ViewInput>)> {
        if !f.path.is_empty() || !f.pure || !f.calls.is_empty() {
            return Err(f.fail("declare demand at the top level of the pattern"));
        }
        let mut body = f.clone();
        self.fork_projection(&mut body);
        body.block.exit = Exit::Return {
            value: Some(payload.id),
        };
        let mut parameters = self.request_parameters.clone();
        let mut inputs = Set::new();
        view::compact(&mut body.block, &mut inputs, &mut parameters)?;
        let mut args = vec![];
        for p in &parameters {
            inputs.insert(match p.source {
                ParameterSource::Input { input } if self.plan.inputs[&input].ty == p.ty => {
                    ViewInput::Binding { input }
                }
                ParameterSource::Viewer => ViewInput::Viewer,
                ParameterSource::CurrentDate => ViewInput::CurrentDate,
                _ => return Err(f.fail("use scalar pattern inputs for this request")),
            });
            args.push(projection.param(p.ty).id);
        }
        let function = self.finish(body, payload.ty, false)?;
        let interval = projection.param(int);
        let value = projection.push(
            payload.ty,
            Operation::Call {
                function,
                arguments: args,
            },
            payload.trace.clone(),
        );
        Ok((vec![value.id, interval.id], parameters, inputs))
    }

    fn option_text(&mut self, f: &mut Frame, o: &Options<'a>, key: &str) -> Result<Value> {
        if let Some(e) = o.get(key) {
            let ty = self.ty(TypeDef::String);
            self.expected(f, e, ty)
        } else {
            Ok(self.text_value(f, ""))
        }
    }
    fn text_value(&mut self, f: &mut Frame, s: &str) -> Value {
        self.literal(f, TypeDef::String, Literal::String { value: s.into() })
    }
    fn http(&mut self, f: &mut Frame, o: &Options<'a>, derived: bool) -> Result<Value> {
        let method = string(f, o, "method", "GET")?;
        if (method == "GET") != derived || (derived && o.contains_key("body")) {
            return Err(self.graph.error(
                &f.file,
                o["url"].span(),
                "EFFECT-21",
                "Use GET for demand and enqueue mutations in a handler",
            ));
        }
        let url = self.option_text(f, o, "url")?;
        let method = self.text_value(f, &method);
        let body = self.option_text(f, o, "body")?;
        let ty = self.layout(&[url.ty, method.ty, body.ty]);
        Ok(self.value_record(f, ty, &[url, method, body]))
    }

    pub(super) fn request_value(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        name: &str,
    ) -> Result<Value> {
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| f.fail("declare a demand request in the pattern body"))?;
        let mut out = f
            .slots
            .get(&path)
            .cloned()
            .ok_or_else(|| f.fail("use a derived request in the pattern body"))?;
        let opts = search::options(f, c.arguments[0].as_expression().unwrap())?;
        let http = name.starts_with("fetch");
        let sink = string(f, &opts, "sink", if http { "http" } else { "model" })?;
        for k in opts.keys() {
            if !matches!(
                k.as_str(),
                "sink" | "maxRequests" | "freshness_interval_ms" | "repeatable" | "allow_demand"
            ) && !(if http {
                matches!(k.as_str(), "url" | "method")
            } else {
                matches!(k.as_str(), "prompt" | "system" | "model" | "maxTokens")
            }) {
                return Err(f.fail(&format!("unsupported {name} option {k}")));
            }
        }
        let payload = if http {
            self.http(f, &opts, true)?
        } else {
            let prompt = self.option_text(f, &opts, "prompt")?;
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
            let descriptor = if name == "generateObject" {
                let ty = &self.graph.facts.calls[&(f.file.clone(), c.span.start, c.span.end)].2[0];
                let mut check = vec![ty];
                while let Some(data) = check.pop() {
                    match data {
                        Ty::Row(key, _) if self.row_types.contains_key(key) => {
                            return Err(f.fail(
                                "EFFECT-41 forbids stored row references in a model response",
                            ));
                        }
                        Ty::Record(fields) | Ty::Row(_, fields) => {
                            check.extend(fields.values().map(|f| &f.ty))
                        }
                        Ty::Array(t, _) | Ty::Optional(t) => check.push(t),
                        _ => {}
                    }
                }
                schema(ty).to_string()
            } else {
                String::new()
            };
            let schema = self.text_value(f, &descriptor);
            let ty = self.layout(&[prompt.ty, system.ty, model.ty, tokens.ty, schema.ty]);
            self.value_record(f, ty, &[prompt, system, model, tokens, schema])
        };
        let interval = limit(f, &opts, "freshness_interval_ms", 0)?;
        if interval == 0 && opts.contains_key("freshness_interval_ms") {
            return Err(f.fail("use a positive freshness interval"));
        }
        let max = limit(f, &opts, "maxRequests", 64)?;
        let input = InputId(self.lock.exports.active[&format!("response:{path}")]);
        self.derived_request(
            f,
            c.span,
            &sink,
            &payload,
            interval.into(),
            Some((input, max)),
        )?;
        out.trace = payload.trace;
        out.trace
            .insert(self.influence(f, &sink, c.span, None, true));
        Ok(out)
    }

    pub(super) fn enqueue_fetch(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<()> {
        if f.pure {
            return Err(f.fail("EFFECT-21 requires a handler"));
        }
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| f.fail("enqueue fetch in a handler"))?;
        let opts = search::options(f, c.arguments[0].as_expression().unwrap())?;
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
        let payload = self.http(f, &opts, false)?;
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
        let flow = self.sink(f, c.span, &sink, payload.trace, &Default::default(), None);
        flow.dynamic = true;
        flow.destination.insert(dest);
        f.effect(Operation::Enqueue {
            effect,
            request: payload.id,
        });
        Ok(())
    }
    pub(super) fn dialog(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<Binding> {
        let opts = search::options(f, c.arguments[0].as_expression().unwrap())?;
        let path = self
            .sites
            .get(&(f.file.clone(), c.span.start))
            .cloned()
            .ok_or_else(|| f.fail("declare a dialog in the pattern body"))?;
        let sink = string(f, &opts, "sink", "model")?;
        if opts
            .keys()
            .any(|k| !matches!(k.as_str(), "sink" | "system" | "budget" | "tools"))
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
        for (name, suffix, target) in [("addMessage", "add", "append"), ("stop", "stop", "cancel")]
        {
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
                let id = self
                    .verb(f, expr)?
                    .ok_or_else(|| f.fail("bind an exported verb for each tool"))?;
                let handler = &self.plan.handlers[&id];
                let TypeDef::Row { fields } =
                    &self.plan.types[handler.argument_row_type.0 as usize]
                else {
                    return Err(f.fail("expected a tool event"));
                };
                if fields.len() != 1
                    || self.events[&id].get("input") != Some(&FieldId(0))
                    || fields[&FieldId(0)].optional
                    || self.plan.types[fields[&FieldId(0)].ty.0 as usize] != TypeDef::String
                    || self.plan.types[handler.result.0 as usize] != TypeDef::Unit
                {
                    return Err(
                        f.fail("tools require a verb with a string input and a unit result")
                    );
                }
                self.tools.insert(id);
                tools.insert(
                    name,
                    json!({"handler":id.0,"input":{"input":"string"},"result":"unit"}),
                );
            }
        }
        values.push(self.text_value(f, &json!(tools).to_string()));
        let ty = self.layout(&values.iter().map(|v| v.ty).collect::<Vec<_>>());
        let payload = self.value_record(f, ty, &values);
        let input = InputId(self.lock.exports.active[&format!("response:{path}")]);
        self.derived_request(
            f,
            c.span,
            &sink,
            &payload,
            0,
            Some((input, limit(f, &budget, "stepsPerTurn", 8)?)),
        )?;
        let mut state = f.slots[&path].clone();
        state
            .trace
            .insert(self.influence(f, &sink, c.span, None, true));
        for name in crate::table::DIALOG_FIELDS {
            bindings.insert(
                name.into(),
                Binding::Local(self.member(f, state.clone(), name, c.span)?),
            );
        }
        Ok(Binding::Dialog(bindings))
    }
}
