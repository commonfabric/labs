//! Local experiment. Trusted installation supplies a closed graph and two pinned plans.
//! Only the cursor crosses the request boundary. All query arguments stay in the host.
use super::compose::Program;
use super::*;
use crate::auth::hex;
use commonfabric_core_address::{Address, Entity, parse_strict};
use commonfabric_core_exec::{
    Datum, Reference, Value,
    eval::{EvalCounters, Evaluator},
};
use commonfabric_core_kernel::{Clearance, TimedLabel};
use serde_json::{Value as J, json};
use std::collections::BTreeSet;

#[derive(Clone)]
enum Slot {
    Leaf(Datum),
    List(Vec<Slot>),
    Fields(BTreeMap<String, Slot>),
}
impl Slot {
    fn at(&self, key: &J) -> Option<&Self> {
        match self {
            Self::List(a) => a.get(key.as_u64()? as usize),
            Self::Fields(m) => m.get(key.as_str()?),
            _ => None,
        }
    }
    fn pack(&self, s: &J, mark: &TimedLabel) -> Option<Datum> {
        let value = match self {
            Self::Leaf(d) => return Some(d.clone()),
            Self::List(a) => Value::Array(
                a.iter()
                    .map(|v| v.pack(&s["array"], mark))
                    .collect::<Option<_>>()?,
            ),
            Self::Fields(m) => Value::Record(
                keys(&s["fields"])?
                    .into_iter()
                    .enumerate()
                    .map(|(i, k)| Some((i as u32, m.get(k)?.pack(&s["fields"][k], mark)?)))
                    .collect::<Option<_>>()?,
            ),
        };
        Some(Datum::new(value, mark.clone()))
    }
}
fn keys(obj: &J) -> Option<Vec<&str>> {
    let mut v: Vec<_> = obj.as_object()?.keys().map(String::as_str).collect();
    v.sort_unstable();
    Some(v)
}
struct Scope<'a> {
    labels: &'a mut LabelDictionary,
    display: &'a Clearance,
    peer: &'a Peer,
    mark: TimedLabel,
}
impl Scope<'_> {
    fn see(&mut self, l: &TimedLabel) -> Option<()> {
        let shape = self.labels.resolve(l).ok()?;
        if !shape.exchange_units().is_empty()
            || !self
                .peer
                .verified
                .admits_label(&commonfabric_core_kernel::Label {
                    confidentiality: shape.confidentiality().to_vec(),
                    integrity: shape.integrity().to_vec(),
                })
            || !self.labels.can_access_id(self.display, l).ok()?
        {
            return None;
        }
        self.mark = self.labels.observe(&self.mark, l).ok()?;
        Some(())
    }
    fn unpack(&mut self, v: &Datum, s: &J) -> Option<Slot> {
        self.see(&v.label)?;
        Some(match (&*v.value, s.as_str()) {
            (_, Some("unknown")) => Slot::Leaf(Datum::new(Value::Undefined, self.mark.clone())),
            (Value::Record(m), None) => {
                let names = keys(&s["fields"])?;
                if names.len() != m.len() {
                    return None;
                }
                Slot::Fields(
                    names
                        .into_iter()
                        .enumerate()
                        .map(|(i, k)| {
                            Some((
                                k.to_owned(),
                                self.unpack(m.get(&(i as u32))?, &s["fields"][k])?,
                            ))
                        })
                        .collect::<Option<_>>()?,
                )
            }
            (Value::Array(a), None) => Slot::List(
                a.iter()
                    .map(|x| self.unpack(x, &s["array"]))
                    .collect::<Option<_>>()?,
            ),
            (Value::Number(_), Some("number"))
            | (Value::Text(_), Some("string"))
            | (Value::Reference(Reference::Row(_)), Some("RowRef"))
            | (Value::Bool(_), Some("boolean")) => Slot::Leaf(v.clone()),
            _ => return None,
        })
    }
}
// Values borrowed from the provider keep their original labels. All newly
// constructed shapes also depend on earlier observations, including row order.
type Vars = BTreeMap<String, Slot>;
fn path<'a>(vars: &'a Vars, e: &J) -> Option<&'a Slot> {
    match e[0].as_str()? {
        "var" => vars.get(e[1].as_str()?),
        "get" => path(vars, &e[1])?.at(&e[2]),
        _ => None,
    }
}
fn text(d: &Datum) -> Option<String> {
    let Value::Text(t) = &*d.value else {
        return None;
    };
    String::from_utf16(&t.to_utf16()).ok()
}
fn expr(vars: &Vars, e: &J, s: &J, mark: &TimedLabel) -> Option<Datum> {
    let x = &e[1];
    let y = &e[2];
    let value = match e[0].as_str()? {
        "lit" if x.is_number() => Value::Number(Number::new(x.as_f64()?)),
        "lit" => Value::Text(Text::from(x.as_str()?)),
        "object" => Value::Record(
            keys(&s["fields"])?
                .into_iter()
                .enumerate()
                .map(|(i, k)| Some((i as u32, expr(vars, &x[k], &s["fields"][k], mark)?)))
                .collect::<Option<_>>()?,
        ),
        "add" => Value::Text(Text::from(
            (text(&expr(vars, x, s, mark)?)? + &text(&expr(vars, y, s, mark)?)?).as_str(),
        )),
        "join" => {
            let Slot::List(a) = path(vars, x)? else {
                return None;
            };
            let words = a
                .iter()
                .map(|v| if let Slot::Leaf(d) = v { text(d) } else { None })
                .collect::<Option<Vec<_>>>()?;
            Value::Text(Text::from(
                words.join(&text(&expr(vars, y, s, mark)?)?).as_str(),
            ))
        }
        _ => return path(vars, e)?.pack(s, mark),
    };
    Some(Datum::new(value, mark.clone()))
}
// Capture only a public row identity. The native transport supplies user
// input and signs a fresh ordinary provider call. Never copy read evidence.
fn event(vars: &Vars, e: &J, b: &J, base: &Address) -> Option<J> {
    let x = &e[1];
    Some(match e[0].as_str()? {
        "lit" => x.clone(),
        "var" if x == &b["arg"] => json!({"$input":b["input"]}),
        "var" if x == "viewer" => json!({"$viewer":true}),
        "object" => J::Object(
            keys(x)?
                .into_iter()
                .enumerate()
                .map(|(i, k)| Some((i.to_string(), event(vars, &x[k], b, base)?)))
                .collect::<Option<_>>()?,
        ),
        "array" => J::Array(
            x.as_array()?
                .iter()
                .map(|v| event(vars, v, b, base))
                .collect::<Option<_>>()?,
        ),
        _ => {
            let Slot::Leaf(d) = path(vars, e)? else {
                return None;
            };
            let Value::Reference(Reference::Row(row)) = &*d.value else {
                return None;
            };
            let address = Address::new(
                base.authority().clone(),
                base.space().map(str::to_owned),
                Some(Entity::Row(*row.id.as_bytes())),
                Vec::new(),
            )
            .ok()?;
            json!(address.to_string())
        }
    })
}

pub(super) struct Arguments {
    pub params: Vec<Datum>,
    pub widget: bool,
    descriptor: Option<String>,
    active: Option<(J, String)>,
}

impl Arguments {
    /// A native output is one data row. Preserve the provider's observation
    /// on the row and on its existence even for a constant presentation.
    pub fn image(
        &self,
        eval: &Evaluator,
        request: &client::BrowserSubscription,
        display: &Clearance,
        labels: &mut LabelDictionary,
    ) -> Option<client::views::Image> {
        let id = request.view;
        if eval.plan().views[&id].template.is_some()
            || request.window.after.is_some()
            || request.window.count == Some(0)
        {
            return None;
        }
        let [arg] = self.params.as_slice() else {
            return None;
        };
        let mut output = eval
            .read_display(
                id,
                display,
                &self.params,
                labels,
                16_777_216,
                &mut EvalCounters::default(),
            )
            .ok()?;
        let [row] = output.rows.as_mut_slice() else {
            return None;
        };
        output.existence = labels.observe(&output.existence, &arg.label).ok()?;
        row.record.label = labels.observe(&row.record.label, &arg.label).ok()?;
        let packed = client::views::pack(eval, display, id, &output, labels).ok()?;
        Some([((id, 0), packed)].into())
    }

    /// The presenter must return the exact descriptor resolved from the
    /// provider. Admission repeats resolution when the person activates it.
    pub fn check_mount(&self, image: &client::views::Image, view: ViewId) -> Option<()> {
        let Some(expected) = &self.descriptor else {
            return Some(());
        };
        let [row] = image.get(&(view, 0))?.rows.as_slice() else {
            return None;
        };
        let mut fields = row.fields.values();
        let root = fields.next()?.value.as_ref()?;
        (fields.next().is_none() && matches_mount(root, expected)).then_some(())
    }
}

// The native profile has one event integrity declaration per control.
// Compare the installed template with the independent protected write.
fn implements_contract(spec: &J, contract: &commonfabric_core_ir::plan::UiContract) -> bool {
    let [integrity] = contract.required_event_integrity.as_slice() else {
        return false;
    };
    spec["version"] == 2
        && [
            ("action", &contract.action),
            ("surface", &contract.trusted_pattern),
            ("integrity", integrity),
        ]
        .into_iter()
        .all(|(key, required)| {
            !required.is_empty() && required.trim() == required && spec[key] == required.as_str()
        })
}

// The positional UI record has children at 1. A single direct child
// carries the reserved kind at 3 and the opaque descriptor at 0.
fn matches_mount(root: &commonfabric_core_store::schema::Value, expected: &str) -> bool {
    use commonfabric_core_store::schema::Value::{Record, Text};
    let Record(node) = root else { return false };
    let Some(Record(slots)) = node.get(&1) else {
        return false;
    };
    let mut mounts = slots.values().filter_map(|child| {
        let Record(fields) = child else { return None };
        matches!(fields.get(&3), Some(Text(kind)) if kind == b"trusted-slot").then_some(fields)
    });
    matches!(mounts.next().and_then(|fields| fields.get(&0)), Some(Text(actual)) if actual == expected.as_bytes())
        && mounts.next().is_none()
}

pub(super) fn disclosure(
    live: &Live,
    peer: &Peer,
    review: &commonfabric_core_kernel::trusted::interaction::Review,
) -> Option<(J, String)> {
    let instance = review.instance_handle.as_slice().try_into().ok()?;
    let installed = live.instance_plan(peer, instance, None)?;
    let mut p = live.projection(peer, instance, &installed, true)?;
    let req = client::BrowserSubscription {
        id: u32::from_le_bytes(review.path.get(..4)?.try_into().ok()?),
        space: live.core.space_id().to_vec(),
        instance: review.instance_handle.clone(),
        plan: installed.hash,
        view: ViewId(u32::from_le_bytes(review.path.get(4..8)?.try_into().ok()?)),
        params: vec![],
        window: commonfabric_core_exec::subs::ViewWindow {
            after: None,
            count: Some(1),
        },
    };
    arguments(
        live,
        peer,
        &req,
        &installed,
        &mut p,
        &mut Default::default(),
    )??
    .active
}

pub(super) fn arguments(
    live: &Live,
    peer: &Peer,
    req: &client::BrowserSubscription,
    installed: &InstancePlan,
    p: &mut Projection,
    deps: &mut BTreeSet<[u8; 32]>,
) -> Option<Option<Arguments>> {
    let Some(output) = installed.plan.interface.outputs.get(&req.view) else {
        return Some(None);
    };
    let query = String::from_utf16(&output.name.current.to_utf16()).ok()?;
    if query != "webPanel" && !query.starts_with("native_") {
        return Some(None);
    }
    // Only the installer can add a presentation to this space. A client
    // cannot choose another provider, plan or template in the request.
    let file = live
        .core
        .store()
        .path()
        .with_file_name("presentations")
        .join(hex(&p.policy.instance));
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        // These are ordinary query names outside an installed presentation.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
    };
    let cfg: J = serde_json::from_slice(&bytes).ok()?;
    let g = &cfg["graph"];
    // A named JSX view and its native data query have distinct wire types.
    // Only the installed graph can bind the query to a native slot.
    let name = match query.strip_prefix("native_") {
        Some(target) => format!("[UI.{target}]"),
        None => query.clone(),
    };
    if g["presentations"][&name] != query {
        return None;
    }
    let source = cfg["source"].as_str()?;
    let base = parse_strict(source).ok()?;
    let Some(Entity::Row(addr)) = base.entity().cloned() else {
        return None;
    };
    if !base.tokens().is_empty() {
        return None;
    }
    let id = Id::from_bytes(addr);
    let target = live.instance_plan(peer, addr, None)?;
    if cfg["plan"] != hex(&installed.hash.0)
        || cfg["providerPlan"] != hex(&target.hash.0)
        || !peer.access(live)?.can_read()
        || target.existence != Default::default()
        || !target.plan.interface.requires.is_empty()
    {
        return None;
    }
    let mut edge = p.labels.public();
    let mut found = false;
    for ((handle, _, _), d) in &p.world.member_values {
        if *handle != id {
            return None;
        }
        found = true;
        edge = p.labels.observe(&edge, &d.label).ok()?;
    }
    if !found || !p.labels.resolve(&edge).ok()?.exchange_units().is_empty() {
        return None;
    }
    deps.insert(addr);
    let cursor = match req.params.as_slice() {
        [] => None,
        [Literal::Number { value: n }] if f64::from_bits(n.bits()) == 0.0 => None,
        [Literal::Number { value: n }] if f64::from_bits(n.bits()).is_finite() => Some(*n),
        _ => return None,
    };
    let program = Program::load(live, &target)?;
    let pd = program.declaration();
    let mut nested = live.projection(peer, addr, &target, true)?;
    deps.extend(nested.dependencies.iter().copied());
    // Test fixture only. Tighten the transient provider snapshot before
    // query evaluation. No durable label or policy is replaced.
    if let Some(reader) = cfg["test_reader"].as_str() {
        use commonfabric_core_kernel::{Atom, Label};
        let restriction = nested
            .labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(reader.into())]],
                integrity: vec![],
            })
            .ok()?;
        let keys = nested.world.rows.keys().cloned().collect::<Vec<_>>();
        if keys.is_empty() {
            return None;
        }
        for key in keys {
            let row = nested.world.rows.get_mut(&key)?;
            restrict_fixture_row(
                &mut nested.labels,
                &mut row.existence,
                row.fields.values_mut(),
                &restriction,
                cfg["test_shape"] == true,
            )?;
        }
    }
    let (caller, display) = nested
        .policy
        .session(&nested.session, 0, &nested.labels)
        .ok()?;
    let empty = Default::default();
    let auth = Default::default();
    let eval = Evaluator::new(
        &pd.plan,
        &nested.world,
        &caller,
        &live.application.identity,
        &empty,
        &auth,
    );
    let mark = nested.labels.public();
    let mut scope = Scope {
        labels: &mut nested.labels,
        mark,
        peer,
        display: &display,
    };
    let mut vars = Vars::new();
    let mut view = BTreeMap::new();
    let mut counts = EvalCounters::default();
    for pair in g["lets"].as_array()? {
        let key = pair[0].as_str()?;
        let e = &pair[1];
        let x = &e[1];
        let slot = match e[0].as_str()? {
            "rows" | "query" | "scalar" => {
                let v = pd.output(x.as_str()?).ok()?;
                let columns = &pd.plan.interface.outputs[&v].fields;
                let args = if e[0] == "query" {
                    vec![expr(&vars, &e[3], &e[4], &scope.mark)?]
                } else {
                    vec![]
                };
                let result = eval
                    .read_display(v, &display, &args, scope.labels, 16_777_216, &mut counts)
                    .ok()?;
                scope.see(&result.existence)?;
                if e[0] == "rows" {
                    let mut rows = vec![];
                    let limit = usize::try_from(e[3].as_u64()?).ok()?;
                    if !(1..=512).contains(&limit) {
                        return None;
                    }
                    let mut window = Vec::new();
                    // An imported fixture keeps its public navigation order even
                    // when replay gives its rows new activity timestamps.
                    let page = &cfg["windows"][&name];
                    if page["view"] == *x {
                        let order = page["order"].as_array()?;
                        let size = (page["size"].as_u64()? as usize).min(limit);
                        let field = Text::from(page["field"].as_str()?);
                        let column = columns.values().find(|f| f.name.current == field)?;
                        let pos = if let Some(n) = cursor {
                            order
                                .iter()
                                .position(|v| v.as_f64().map(f64::to_bits) == Some(n.bits()))?
                        } else {
                            0
                        };
                        let start = pos.checked_div(size)? * size;
                        let mut index = BTreeMap::new();
                        for row in result.rows.iter() {
                            scope.see(&row.record.label)?;
                            let cell = row.field(column.field).ok()?;
                            scope.see(&cell.label)?;
                            let Value::Number(n) = &*cell.value else {
                                return None;
                            };
                            if index.insert(n.bits(), row).is_some() {
                                return None;
                            }
                        }
                        for id in order.iter().skip(start).take(size) {
                            window.push(*index.get(&id.as_f64()?.to_bits())?);
                        }
                    } else {
                        window.extend(result.rows.iter().take(limit));
                    }
                    for row in window {
                        scope.see(&row.record.label)?;
                        let mut fields = BTreeMap::new();
                        for k in keys(&e[2]["fields"])? {
                            let f = columns.values().find(|f| f.name.current == Text::from(k))?;
                            fields.insert(
                                k.to_owned(),
                                scope.unpack(row.field(f.field).ok()?, &e[2]["fields"][k])?,
                            );
                        }
                        rows.push(Slot::Fields(fields));
                    }
                    Slot::List(rows)
                } else {
                    let [row] = result.rows.as_slice() else {
                        return None;
                    };
                    scope.see(&row.record.label)?;
                    if columns.len() != 1 {
                        return None;
                    }
                    scope.unpack(row.field(columns.values().next()?.field).ok()?, &e[2])?
                }
            }
            // Page an already disclosed collection. Unpacking the list observed
            // membership, order and field labels before we inspect any keys.
            "window" => {
                let Slot::List(items) = path(&vars, x)? else {
                    return None;
                };
                let size = usize::try_from(e[4].as_u64()?).ok()?;
                if !(1..=512).contains(&size) {
                    return None;
                }
                let number = |slot: &Slot| {
                    let Slot::Leaf(datum) = slot else { return None };
                    let Value::Number(n) = &*datum.value else {
                        return None;
                    };
                    Some(n.bits())
                };
                let selected = number(path(&vars, &e[3])?)?;
                let page = items.chunks(size).find(|group| {
                    group
                        .iter()
                        .any(|item| item.at(&e[2]).and_then(number) == Some(selected))
                })?;
                Slot::List(page.to_vec())
            }
            "cursor" => Slot::Leaf(if let Some(n) = cursor {
                Datum::new(Value::Number(n), scope.mark.clone())
            } else {
                expr(&vars, x, &J::Null, &scope.mark)?
            }),
            "get" => {
                let Slot::Fields(m) = path(&vars, e)? else {
                    return None;
                };
                Slot::Fields(m.clone())
            }
            "object" if key == "view" => {
                for k in keys(&g["view"]["fields"])? {
                    view.insert(
                        k.to_owned(),
                        expr(&vars, &x[k], &g["view"]["fields"][k], &scope.mark)?,
                    );
                }
                continue;
            }
            _ => return None,
        };
        vars.insert(key.to_owned(), slot);
    }
    let public = scope
        .labels
        .resolve(&scope.mark)
        .ok()?
        .confidentiality()
        .is_empty()
        && p.labels.resolve(&edge).ok()?.confidentiality().is_empty();
    // A launcher can retain a widget after the caller loses access. Only
    // public projections from a read-only installation may cross this boundary.
    let widget = name == "[UI.widget]";
    if widget
        && (!public
            || !super::super::views::members_label(live)
                .confidentiality
                .is_empty()
            || !cfg["verbs"].as_array()?.is_empty()
            || !g["mounts"][&name].is_null())
    {
        return None;
    }
    let mut adjustable = true;
    let mut active = None;
    let mut binding = None;
    if let Some(raw) = g["mounts"][&name].as_str() {
        use commonfabric_core_exec::cfc::ReviewTarget;
        use commonfabric_core_identity::sha256;
        // Both reads belong to the provider. Never take the displayed level or
        // the identity of the write from presenter text or event arguments.
        let digest = hex(&sha256(raw.as_bytes()));
        if cursor.is_some()
            || !cfg["verbs"].as_array()?.contains(&g["reviewVerb"])
            || !g["lets"].as_array()?.is_empty()
        {
            return None;
        }
        let spec: J = serde_json::from_str(raw).ok()?;
        let verb_name = Text::from(spec["verb"].as_str()?);
        let (verb, export) = pd
            .plan
            .interface
            .verbs
            .iter()
            .find(|(_, v)| v.name.current == verb_name)?;
        let (relation, contract) = ReviewTarget::resolve(&pd.plan, export.handler, |id| {
            nested.policy.inputs.get(&id).cloned()
        })
        .ok()??;
        if pd.plan.relations[&relation].scope != commonfabric_core_ir::plan::Scope::PerSpace
            || spec["verb"] != g["reviewVerb"]
            || spec["slot"] != name
            || !implements_contract(&spec, &contract)
        {
            return None;
        }
        let mut scalar = |key: &str| -> Option<Datum> {
            let v = pd.output(key).ok()?;
            let result = eval
                .read_display(v, &display, &[], scope.labels, 16_777_216, &mut counts)
                .ok()?;
            let [row] = result.rows.as_slice() else {
                return None;
            };
            scope.see(&result.existence)?;
            scope.see(&row.record.label)?;
            if pd.plan.interface.outputs[&v].fields.len() != 1 {
                return None;
            }
            let d = row
                .field(pd.plan.interface.outputs[&v].fields.values().next()?.field)
                .ok()?;
            scope.see(&d.label)?;
            Some(d.clone())
        };
        let Value::Number(level) = *scalar(spec["field"].as_str()?)?.value else {
            return None;
        };
        let Value::Bool(locked) = *scalar(spec["disabledBy"].as_str()?)?.value else {
            return None;
        };
        let level = f64::from_bits(level.bits());
        if !public
            || !scope
                .labels
                .resolve(&scope.mark)
                .ok()?
                .confidentiality()
                .is_empty()
            || !(spec["minimum"].as_f64()?..=spec["maximum"].as_f64()?).contains(&level)
        {
            return None;
        }
        adjustable = !locked;
        let shown = json!({"template":digest,"slot":name,"level":level.to_string(),
          "presenter":hex(&p.policy.instance),"wrapper":cfg["plan"],"view":req.view.0.to_string(),
          "provider":hex(&addr),"plan":cfg["providerPlan"],"verb":verb.0.to_string(),
          "owner":hex(client::session_key(addr,relation,0).id.as_bytes()),
          "contract":ReviewTarget::template_hash(export.handler,&contract),"action":spec["action"],"surface":spec["surface"],"integrity":spec["integrity"]});
        if adjustable {
            active = Some((shown.clone(), cfg["providerPlan"].as_str()?.to_owned()));
        }
        let descriptor = json!({"manifest":raw,"shown":shown,"locked":locked}).to_string();
        view.insert(
            "bind_review".into(),
            Datum::new(
                Value::Text(Text::from(descriptor.as_str())),
                scope.mark.clone(),
            ),
        );
        binding = Some(descriptor);
    }
    if !g["view"].is_null() {
        view.insert(
            "bind_select".into(),
            Datum::new(
                Value::Text(Text::from(if public && !widget { "select" } else { "" })),
                scope.mark.clone(),
            ),
        );
    }
    for (key, b) in g["actions"].as_object()? {
        let descriptor = if public && adjustable && !widget {
            json!({"action":key,"verb":b["verb"],"args":event(&vars,&b["payload"],b,&base)?})
                .to_string()
        } else {
            String::new()
        };
        view.insert(
            format!("bind_{key}"),
            Datum::new(
                Value::Text(Text::from(descriptor.as_str())),
                scope.mark.clone(),
            ),
        );
    }
    let arg = Datum::new(
        Value::Record(
            view.into_values()
                .enumerate()
                .map(|(i, d)| (i as u32, d))
                .collect(),
        ),
        scope.mark,
    );
    let data = commonfabric_core_exec::across::transfer_observing(
        &arg,
        &nested.labels,
        &mut p.labels,
        &edge,
    )
    .ok()?;
    if cfg.get("test_reader").is_some()
        && p.labels
            .resolve(&data.label)
            .ok()?
            .confidentiality()
            .is_empty()
    {
        return None;
    }
    Some(Some(Arguments {
        params: vec![data],
        widget,
        descriptor: binding,
        active,
    }))
}

// Applying a restriction to row membership and applying one to all its
// values must be distinguishable here even when both deliveries are refused.
fn restrict_fixture_row<'a>(
    labels: &mut LabelDictionary,
    existence: &mut TimedLabel,
    fields: impl Iterator<Item = &'a mut Datum>,
    restriction: &TimedLabel,
    shape: bool,
) -> Option<()> {
    if shape {
        *existence = labels.observe(existence, restriction).ok()?;
    } else {
        for field in fields {
            field.label = labels.observe(&field.label, restriction).ok()?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{Atom, Label};

    #[test]
    fn each_control_must_implement_the_protected_write() {
        let mut policy = commonfabric_core_ir::plan::UiContract {
            action: "Confirm".into(),
            trusted_pattern: "Checkout".into(),
            required_event_integrity: vec!["Order".into()],
        };
        let control = json!({"version":2, "action":"Confirm", "surface":"Checkout",
                             "integrity":"Order", "verb":"submit"});
        assert!(implements_contract(&control, &policy));
        for key in ["action", "surface", "integrity", "version"] {
            let mut shortcut = control.clone();
            shortcut[key] = json!("Other");
            assert!(!implements_contract(&shortcut, &policy));
            shortcut.as_object_mut().unwrap().remove(key);
            assert!(!implements_contract(&shortcut, &policy));
        }
        policy.required_event_integrity.push("Address".into());
        assert!(!implements_contract(&control, &policy));
    }

    #[test]
    fn review_slot_preserves_the_resolved_descriptor() {
        use commonfabric_core_store::schema::Value::{Record, Text};
        let slot = Record(BTreeMap::from([
            (0, Text(b"provider disclosure".to_vec())),
            (3, Text(b"trusted-slot".to_vec())),
        ]));
        let root = |children| Record(BTreeMap::from([(1, Record(children))]));
        let one = root(BTreeMap::from([(2, slot.clone())]));
        assert!(matches_mount(&one, "provider disclosure"));
        assert!(!matches_mount(&one, "changed disclosure"));
        assert!(!matches_mount(
            &root(BTreeMap::new()),
            "provider disclosure"
        ));
        let duplicate = root(BTreeMap::from([(2, slot.clone()), (3, slot)]));
        assert!(!matches_mount(&duplicate, "provider disclosure"));
    }

    #[test]
    fn fixture_restricts_only_the_selected_dimension() {
        let mut labels = LabelDictionary::new();
        let restriction = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                integrity: vec![],
            })
            .unwrap();
        for shape in [true, false] {
            let mut existence = labels.public();
            let mut field = Datum::new(Value::Bool(false), labels.public());
            restrict_fixture_row(
                &mut labels,
                &mut existence,
                std::iter::once(&mut field),
                &restriction,
                shape,
            )
            .unwrap();
            assert_eq!(
                labels
                    .resolve(&existence)
                    .unwrap()
                    .confidentiality()
                    .is_empty(),
                !shape
            );
            assert_eq!(
                labels
                    .resolve(&field.label)
                    .unwrap()
                    .confidentiality()
                    .is_empty(),
                shape
            );
        }
    }
}
