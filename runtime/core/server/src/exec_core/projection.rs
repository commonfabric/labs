//! Evaluates mounted windows against the sequencer's published image.

use super::*;
use commonfabric_core_exec::{
    Datum, Refusal, cfc,
    demand::{Cached, Consumer, Key},
    eval::{
        EvalCounters, QueryOutput, indexed,
        invalidation::{Interest, Positions},
    },
};
use commonfabric_core_kernel::{Clearance, LabelDictionary};

/// Replaces refused text with an absent value or a blank required string.
/// Packing checks the original rows first. The replacement goes through the
/// same projection and release checks as every other field (CLIENT-62).
fn redact_properties(
    evaluator: &Evaluator,
    display: &Clearance,
    view: ViewId,
    properties: &BTreeMap<FieldId, SinkClass>,
    output: &QueryOutput,
    packed: &mut views::Output,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let plan = evaluator.plan();
    let TypeDef::Row { fields } = &plan.types[plan.views[&view].row_type.0 as usize] else {
        return Err(Refusal::InvalidInput);
    };
    for (source, row) in output.rows.iter().zip(&mut packed.rows) {
        for (field, sink) in properties {
            let Some(value) = source.fields()?.get(&field.0) else {
                continue;
            };
            if !cfc::sink_allowed(sink, true, value, evaluator.world, display, labels)? {
                let ty = &fields[field];
                let blank = if ty.optional
                    || matches!(plan.types[ty.ty.0 as usize], TypeDef::Optional { .. })
                {
                    Value::Undefined
                } else {
                    Value::Text("".into())
                };
                let replacement = Datum::new(blank, labels.public());
                row.fields
                    .insert(field.0, views::Field::pack(plan, ty, &replacement, labels)?);
            }
        }
    }
    Ok(())
}

pub(super) struct Read<'a> {
    pub roots: &'a roots::Roots,
    pub sites: &'a text::Sites,
    pub assets: &'a PlanAssets,
    pub members: &'a BTreeMap<u32, MemberInput>,
    pub root: &'a image::Root,
    pub actor: ActingSession,
    pub session: &'a BrowserSession,
    pub labels: &'a LabelStore,
    pub policy: &'a BrowserPolicy,
    pub identity: &'a SpaceIdentity,
    pub revisions: &'a BTreeMap<RelationKey, u64>,
    pub store: &'a Store,
}

impl Read<'_> {
    fn positions(&self, plan: &ExecutablePlan, demand: &Demand, view: ViewId) -> Positions {
        let pos = self.root.positions();
        let revision = |r| self.revisions.get(&key(plan, r)).copied().unwrap_or(0);
        let inputs = plan.views[&view]
            .inputs
            .iter()
            .map(|input| {
                let version = match input {
                    ViewInput::Relation { relation }
                    | ViewInput::BindingRelation { relation, .. } => revision(*relation),
                    ViewInput::Binding { input } => {
                        self.policy.inputs.get(input).map_or(pos.batch, |field| {
                            demand
                                .controls
                                .get(field)
                                .map_or_else(|| revision(field.relation), |v| v.0)
                        })
                    }
                    ViewInput::ThroughField { field, target } => {
                        revision(field.relation).max(revision(*target))
                    }
                    ViewInput::NextExpiry { .. } | ViewInput::Viewer => 0,
                    _ => pos.batch,
                };
                (input.clone(), version)
            })
            .collect();
        let mut result = Positions {
            generation: pos.generation,
            batch: pos.batch,
            inputs,
        };
        result.tick(self.policy.time);
        result
    }

    pub fn project(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &mut Demand,
        worlds: &mut Worlds,
    ) -> HostResult<world::Output> {
        if demand.remote.is_empty() {
            return Ok(Default::default());
        }
        let projection = worlds.project(
            verified,
            self.actor.principal,
            self.policy,
            self.labels,
            self.root,
            None,
        )?;
        self.evaluate(verified, demand, projection)
    }

    pub(super) fn evaluate(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &mut Demand,
        projection: &mut world::Projection,
    ) -> HostResult<world::Output> {
        if demand.position != self.policy.position {
            demand.cache.park();
            demand.position = self.policy.position;
        }
        let plan = verified.executable();
        projection.classes.insert(0, projection.dictionary.public());
        let mut saved = BTreeMap::new();
        let dictionary = &mut projection.dictionary;
        let world = &mut projection.world;
        self.roots.attach(self.actor, world);
        if plan.inputs.values().any(|input| input.wish.is_some()) {
            demand.cache.park();
        }
        let result = (|| {
            for (field, (_, packed)) in &demand.controls {
                let key = client::session_key(
                    self.policy.instance,
                    field.relation,
                    self.policy.partition,
                );
                let ty = &plan.relations[&field.relation].fields[&field.field].ty;
                let value = packed.restore(plan, ty, dictionary).map_err(|e| {
                    Failure::new("restore_control", e).at("editor", demand.subscription.view)
                })?;
                let row = world
                    .rows
                    .get_mut(&key)
                    .ok_or("Missing session singleton")?;
                saved.entry(key).or_insert_with(|| row.clone());
                row.fields.insert(field.field, value);
            }
            let (session, display) = checked(self.policy.session(self.session, 0, dictionary))?;
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let request = &demand.subscription.clone();
            let params = request
                .params
                .iter()
                .map(|p| commonfabric_core_exec::eval::constant_datum(p, &dictionary.public()))
                .collect::<Vec<_>>();
            let mut result = demand
                .slots
                .iter()
                .map(|id| (*id, views::Output::default()))
                .collect::<views::Image>();
            let mut reader = self.store.reader()?;
            let mut applied = BTreeMap::new();
            let mut view_id = request.view;
            let mut step = "provider";
            let walk = reader.read(|snapshot| {
                let postings = self.sites.get(&plan.header.lineage).map(|sites| {
                    commonfabric_core_exec::eval::postings::Postings {
                        expired: &projection.expired,
                        snapshot,
                        sites,
                        classes: &projection.classes,
                    }
                });
                let mut evaluator = Evaluator::new(
                    verified,
                    world,
                    &session,
                    self.identity,
                    &bindings,
                    &authority,
                );
                let provider = match provider::Provider::load(
                    self, &evaluator, demand, snapshot, dictionary,
                ) {
                    Ok(provider) => provider,
                    Err(_) => return Ok(Err(Refusal::Refused)),
                };
                evaluator.query_bindings = Some(&provider);
                evaluator.postings = postings.as_ref();
                let mut counters = EvalCounters::default();
                let walk = views::walk(plan, request, |id, window| {
                    view_id = id;
                    step = "window";
                    let slot = window
                        .map(|w| views::window_id(plan, w))
                        .transpose()?
                        .unwrap_or_default();
                    let view = &plan.views[&id];
                    let q = &plan.queries[&view.query];
                    let args = if window.is_none()
                        || q.parameters
                            .iter()
                            .any(|p| p.source == ParameterSource::Caller)
                    {
                        params.as_slice()
                    } else {
                        &[]
                    };
                    let mut evaluate = || {
                        let source = q.nodes.first().and_then(|n| match n.operator {
                            Operator::Scan { relation } => {
                                Some(indexed::Source::Sqlite(snapshot, key(plan, relation)))
                            }
                            _ => None,
                        });
                        let access = source.map(|s| indexed::Access {
                            source: s,
                            classes: &projection.classes,
                        });
                        step = "read_view";
                        let mut output = evaluator.read_view(
                            id,
                            args,
                            access,
                            dictionary,
                            16_777_216,
                            &mut counters,
                        )?;
                        step = "window";
                        if let Some(w) = window {
                            output = evaluator.template_window(
                                view.query,
                                w,
                                args,
                                &output,
                                dictionary,
                                16_777_216,
                                &mut counters,
                            )?;
                        } else {
                            if let Some(after) = request.window.after {
                                let at = output
                                    .rows
                                    .iter()
                                    .position(|r| r.id == after)
                                    .ok_or(Refusal::Refused)?;
                                output.rows.drain(..=at);
                            }
                            if let Some(count) = request.window.count {
                                output.rows.truncate(count as usize);
                            }
                        }
                        step = "pack";
                        let mut packed =
                            views::pack(&evaluator, &display, id, &output, dictionary)?;
                        if let Some(properties) = demand.text_properties.get(&id) {
                            step = "component_property";
                            redact_properties(
                                &evaluator,
                                &display,
                                id,
                                properties,
                                &output,
                                &mut packed,
                                dictionary,
                            )?;
                        }
                        Ok(packed)
                    };
                    let rows = if demand.remote.contains(&id) {
                        let mut current = self.positions(plan, demand, id);
                        for input in &view.inputs {
                            if let ViewInput::NextExpiry { relation } = input {
                                current
                                    .schedule_expiry(
                                        snapshot,
                                        key(plan, *relation),
                                        self.policy.time as i64,
                                    )
                                    .map_err(|_| Refusal::Missing)?;
                            }
                        }
                        // Parameters are fixed for this subscription. A root
                        // window change explicitly parks its private cache.
                        let key = Key {
                            plan: request.plan,
                            view: id,
                            parameters: vec![],
                            class: self.actor.principal.0.to_vec(),
                            window: slot.to_le_bytes().to_vec(),
                        };
                        let consumer = Consumer::Subscription {
                            session: self.actor.id.0,
                            id: u64::from(request.id),
                        };
                        let value = demand
                            .cache
                            .acquire(key, consumer, self.policy.time, 0, &current, |_| Cached {
                                value: evaluate(),
                                positions: current.clone(),
                                interests: view
                                    .inputs
                                    .iter()
                                    .cloned()
                                    .map(Interest::Input)
                                    .collect(),
                                ranges: vec![],
                                bytes: 0,
                            })
                            .clone()?;
                        result.insert((id, slot), value.clone());
                        value
                    } else {
                        evaluate()?
                    };
                    step = "restore";
                    let mut restored =
                        views::restore(plan, &BTreeMap::from([((id, slot), rows)]), dictionary)?;
                    Ok(restored
                        .remove(&(view.query, slot))
                        .ok_or(Refusal::Missing)?
                        .rows)
                });
                if walk.is_ok() {
                    let Ok(bindings) = provider.dependencies(&result) else {
                        return Ok(Err(Refusal::Refused));
                    };
                    applied = bindings;
                }
                Ok(walk)
            })?;
            walk.map_err(|e| Failure::new(step, e).at("projection", view_id))?;
            let evaluator = Evaluator::new(
                verified,
                world,
                &session,
                self.identity,
                &bindings,
                &authority,
            );
            views::check(evaluator, request, display, &result, dictionary)
                .map_err(|e| Failure::new("check_sinks", e).at("projection", request.view))?;
            // The browser overlays its local drafts on direct editor copies.
            // Release reconstructs session singletons at their declared defaults.
            // After checking the live sinks, send that baseline for private
            // copies only. Keep presence, labels and computed fields intact.
            for ((id, _), output) in &mut result {
                let Some(editors) = demand.session_editors.get(id) else {
                    continue;
                };
                for (column, field) in editors {
                    let Some((_, control)) = demand.controls.get(field) else {
                        continue;
                    };
                    let key = client::session_key(
                        self.policy.instance,
                        field.relation,
                        self.policy.partition,
                    );
                    let Some(default) = saved[&key].fields.get(&field.field) else {
                        continue;
                    };
                    let Value::Text(text) = &*default.value else {
                        continue;
                    };
                    for row in &mut output.rows {
                        if let Some(copy) = row.fields.get_mut(&column.0)
                            && copy.value.is_some()
                            && copy.value == control.value
                            && copy
                                .labels
                                .iter()
                                .any(|label| !label.confidentiality.is_empty())
                        {
                            copy.value = Some(Stored::text(text));
                        }
                    }
                }
            }
            Ok((result, applied))
        })();
        world.rows.extend(saved);
        result
    }
}

/// Asks the evaluator whether this query can run directly on the snapshot.
/// Unsupported queries require their verified source relations in memory.
#[allow(clippy::too_many_arguments)]
pub(super) fn indexed(
    verified: &commonfabric_core_exec::VerifiedPlan,
    query: QueryId,
    relation: RelationId,
    store: &Store,
    labels: &LabelStore,
    policy: &BrowserPolicy,
    session: &BrowserSession,
    identity: &SpaceIdentity,
    root: &image::Root,
    actor: ActingSession,
) -> HostResult<bool> {
    let plan = verified.executable();
    let mut worlds = Worlds::default();
    let projection = worlds.project(verified, actor.principal, policy, labels, root, None)?;
    projection.classes.insert(0, projection.dictionary.public());
    let (reader, _) = checked(policy.session(session, 0, &projection.dictionary))?;
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let evaluator = Evaluator::new(
        verified,
        &projection.world,
        &reader,
        identity,
        &bindings,
        &authority,
    );
    Ok(store.reader()?.read(|snapshot| {
        Ok(matches!(
            evaluator.indexed_query(
                query,
                indexed::Access {
                    source: indexed::Source::Sqlite(snapshot, key(plan, relation)),
                    classes: &projection.classes
                },
                &mut projection.dictionary,
                16_777_216,
                &mut EvalCounters::default()
            ),
            Ok(Some(_))
        ))
    })?)
}
