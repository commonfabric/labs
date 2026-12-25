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

/// A required input is unavailable or the viewer lost clearance for the projection.
#[derive(Debug)]
pub(super) struct UnavailableProjection;
impl std::fmt::Display for UnavailableProjection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Projection unavailable")
    }
}
impl std::error::Error for UnavailableProjection {}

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectionMode {
    Live,
    // Check the full instance against the ordered prefix on the same snapshot.
    Reference,
}

pub(super) struct Read<'a> {
    pub roots: &'a roots::Roots,
    pub sites: &'a text::Sites,
    pub assets: &'a PlanAssets,
    pub host: &'a BrowserBindings,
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
    pub(super) fn release_links(
        &self,
        plan: &ExecutablePlan,
        image: &mut views::Image,
        links: &mut links::LinkWindow,
        targets: &mut BTreeSet<Target>,
    ) {
        if let Some(resolver) = self.host.directory_links.get(&self.actor.id) {
            links.release_checked(
                plan,
                self.actor,
                Some((
                    |handle| resolver.inside(self.store, handle),
                    |url: &str| resolver.outside(url),
                )),
                image,
                targets,
            );
            if resolver.busy() {
                *links = Default::default();
            }
        } else {
            links.release(plan, self.actor, self.host.links.as_deref(), image, targets);
        }
    }

    /// Only storage rows can survive the read. Rebuild the checked page
    /// each time and bound the singleton state copied with it.
    #[allow(clippy::too_many_arguments)]
    fn page(
        &self,
        reader: &Evaluator,
        view: ViewId,
        display: &Clearance,
        params: &[Datum],
        labels: &mut LabelDictionary,
        snapshot: &binding::Snapshot,
        pages: &mut world::PageRows,
        source: RelationId,
        missing: &BTreeSet<RelationId>,
        classes: &BTreeMap<u32, commonfabric_core_kernel::TimedLabel>,
        inspected: &BTreeMap<RelationId, usize>,
    ) -> binding::Result<Option<(commonfabric_core_exec::World, usize)>> {
        if reader.world.rows.len() > world::PageRows::LIMIT || !missing.contains(&source) {
            return Ok(None);
        }
        let plan = reader.plan();
        let query = plan.views[&view].query;
        let target = commonfabric_core_verify::reference_lookup(plan, query).map(|r| r.target);
        if target.is_some_and(|r| r == source || !missing.contains(&r))
            || missing.iter().any(|&r| r != source && Some(r) != target)
        {
            return Ok(None);
        }
        let Some(ids) = reader.instance_window_ids(view, display, params, labels, 16_777_216)
        else {
            return Ok(None);
        };
        let Some(bound) = missing
            .iter()
            .try_fold(reader.world.rows.len(), |bound, r| {
                bound.checked_add(*inspected.get(r)?)
            })
        else {
            return Ok(None);
        };
        let scope = self.host.reader(self.actor.principal, self.policy.instance);
        let mut rows = Vec::new();
        let mut references = BTreeMap::new();
        let mut targets = BTreeSet::new();
        for id in ids {
            let Some(row) = pages.get(snapshot, key(plan, source), id.as_bytes())? else {
                return Ok(None);
            };
            if target.is_some() {
                for field in row.fields.values() {
                    if let Stored::Ref(id) = field {
                        targets.insert(*id);
                    }
                }
            }
            if !scope.visible(plan, source, &row) || references.insert(row.id, source).is_some() {
                return Ok(None);
            }
            rows.push(confirmed_row(source, row));
        }
        if let Some(target) = target {
            for id in targets {
                let Some(row) = pages.get(snapshot, key(plan, target), &id)? else {
                    return Ok(None);
                };
                if !scope.visible(plan, target, &row)
                    || row.expiry.is_some_and(|t| t < self.policy.time as i64)
                    || references.insert(row.id, target).is_some()
                {
                    return Ok(None);
                }
                if missing.contains(&target) {
                    rows.push(confirmed_row(target, row));
                }
            }
        }
        let mut world = reader.world.clone();
        Ok(client::update_rows(
            &mut world,
            self.policy,
            plan,
            rows,
            classes,
            &labels.public(),
            &references,
        )
        .ok()
        .map(|_| (world, bound)))
    }

    fn check_existence(&self) -> HostResult<()> {
        if !crate::describe::visible(
            self.store,
            self.actor.principal,
            self.labels,
            Id::from_bytes(self.policy.instance),
        ) {
            return Err("Instance unavailable".into());
        }
        Ok(())
    }

    fn positions(&self, plan: &ExecutablePlan, demand: &Demand, view: ViewId) -> Positions {
        let pos = self.root.positions();
        let revision = |r| self.revisions.get(&key(plan, r)).copied().unwrap_or(0);
        let inputs = demand::dependencies(plan, plan.views[&view].inputs.iter().cloned())
            .iter()
            .map(|input| {
                let version = match input {
                    ViewInput::Relation { relation }
                    | ViewInput::BindingRelation { relation, .. } => revision(*relation),
                    ViewInput::Binding { input } | ViewInput::MirrorPosition { input }
                        if plan.inputs[input].wish.is_some()
                            && !self.policy.inputs.contains_key(input) =>
                    {
                        demand.bindings.position(*input)
                    }
                    ViewInput::PolicyPosition => self.policy.position.policy,
                    ViewInput::GrantPosition => self.policy.position.grants,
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
                    ViewInput::Override { field } => revision(field.relation),
                    ViewInput::NextExpiry { .. } | ViewInput::Viewer | ViewInput::View { .. } => 0,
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
        let actual = self.project_at(verified, demand, worlds, ProjectionMode::Live);
        if cursor::check_loads() {
            // Compare complete checked windows, including child mounts, with
            // a fresh dictionary and no retained rows or query indexes.
            let mut cold = Demand::new(
                self.assets,
                verified.executable(),
                demand.subscription.clone(),
                self.policy,
                self.host.installations[&self.policy.instance]
                    .selection
                    .directory
                    .is_some(),
            )?;
            cold.controls.clone_from(&demand.controls);
            cold.deferred.clone_from(&demand.deferred);
            let expected = self.project_at(
                verified,
                &mut cold,
                &mut Worlds::default(),
                ProjectionMode::Reference,
            );
            assert!(
                actual.as_ref().map_err(ToString::to_string)
                    == expected.as_ref().map_err(ToString::to_string),
                "Incremental projection disagrees with fresh hydration"
            );
        }
        actual
    }

    fn project_at(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &mut Demand,
        worlds: &mut Worlds,
        mode: ProjectionMode,
    ) -> HostResult<world::Output> {
        self.check_existence()?;
        if demand.remote.is_empty() {
            return Ok(Default::default());
        }
        let mut projection = worlds.project(
            verified,
            self.host.viewer(
                self.actor,
                self.policy.instance,
                columns::Source::Store(self.store),
            ),
            self.policy,
            self.labels,
            self.root,
            None,
        )?;
        demand.begin(self.policy.time);
        if self.host.has_instances(self.policy.instance) {
            demand.cache.park();
            self.host.compose_inputs(
                &mut projection,
                self.actor,
                self.session,
                self.policy,
                self.labels,
                columns::Source::Store(self.store),
                &|id| crate::describe::visible(self.store, self.actor.principal, self.labels, id),
                Some(demand),
                0,
            )?;
        }
        if !demand.deferred.is_empty() {
            let missing: BTreeSet<_> = demand
                .deferred
                .values()
                .flatten()
                .copied()
                .filter(|r| !projection.loaded.contains(r) && !projection.activated.contains(r))
                .collect();
            if mode == ProjectionMode::Reference {
                projection.activate(self, missing)?;
            } else {
                projection.inspect(self, missing)?;
            }
        }
        loop {
            let mut needed = BTreeSet::new();
            let (current, worlds) = projection.split();
            let output = self.evaluate_at(verified, demand, current, worlds, mode, &mut needed);
            if needed.is_empty() {
                return output;
            }
            // The short read can have put a missing-input result in this
            // subscription's cache. Retry against complete collections.
            demand.cache.park();
            projection.activate(self, needed)?;
        }
    }

    pub(super) fn evaluate(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &mut Demand,
        projection: &mut world::Projection,
        worlds: &mut Worlds,
    ) -> HostResult<world::Output> {
        self.check_existence()?;
        demand.begin(self.policy.time);
        self.evaluate_at(
            verified,
            demand,
            projection,
            worlds,
            ProjectionMode::Live,
            &mut BTreeSet::new(),
        )
    }

    fn evaluate_at(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &mut Demand,
        projection: &mut world::Projection,
        worlds: &mut Worlds,
        mode: ProjectionMode,
        needed: &mut BTreeSet<RelationId>,
    ) -> HostResult<world::Output> {
        if demand.position != self.policy.position {
            demand.cache.park();
            demand.links = Default::default();
            demand.position = self.policy.position;
        }
        let plan = verified.executable();
        let expiry = demand.period_end(plan, self.policy.time);
        demand.expiry.include(expiry);
        // The browser removes a row that expires from the views that it
        // evaluates itself.
        if !demand.remote.is_empty() {
            demand
                .expiry
                .include(projection.next_expiry(self.policy.time));
        }
        if !plan.interface.field_scopes.is_empty() {
            // Session column edits leave the durable relation revision unchanged.
            demand.cache.park();
        }
        let has_text = collaborative::enabled(plan);
        if has_text {
            // A changed position invalidates views of its holder even when
            // only the text row changed in the ordinary image.
            demand.cache.park();
            self.store
                .read_accounted(|snapshot| projection.restore_text(plan, self.labels, snapshot))?;
        }
        self.roots
            .check_local(self.actor, self.labels, projection.classes.keys().copied())?;
        self.host.bind_local_roles(
            plan,
            self.policy,
            self.session,
            projection,
            self.labels,
            columns::Source::Store(self.store),
            |id| crate::describe::visible(self.store, self.actor.principal, self.labels, id),
        )?;
        projection.classes.insert(0, projection.dictionary.public());
        let mut saved = BTreeMap::new();
        let dictionary = &mut projection.dictionary;
        let world = &mut projection.world;
        let homes = self.roots.attach(self.actor, plan, world);
        homes.track(self.roots, self.actor, plan, self.policy, demand, false);
        if !plan.interface.text_contracts.is_empty() {
            demand.cache.park();
        }
        let result = (|| -> HostResult<world::Output> {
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
            let supplied = homes.bind_selected(
                verified,
                world,
                &session,
                self.identity,
                dictionary,
                Some(&demand.wishes),
            )?;
            let requests = demand.join_responses.then(|| {
                // The request keys depend on the time, and a rate limit ends
                // with its interval, so unchanged rows can read differently.
                demand.cache.park();
                std::rc::Rc::new(crate::directory::application::Requests::new(
                    verified,
                    self.policy,
                    self.labels,
                    &session,
                    &self.host.effects,
                    &|installer| role(installer, &self.roots.roles).is_some_and(Role::can_write),
                ))
            });
            if let Some(requests) = &requests {
                demand.expiry.include(requests.expiry(world));
            }
            world.requests = requests
                .clone()
                .map(|host| host as std::rc::Rc<dyn commonfabric_core_exec::requests::Host>);
            let before_handles = demand.targets_read.len();
            // A page with a text editor stays here even if one of its parts
            // reads an instance. Any other page here needs only the instances
            // that its own views look up.
            let has_editor = !plan.interface.text_editors.is_empty();
            let externals = provider::resolve_external_handles(
                verified,
                &supplied,
                world,
                &session,
                self.identity,
                dictionary,
                &self.roots.homes,
                self.host
                    .directory_links
                    .get(&self.actor.id)
                    .map(Arc::as_ref),
                &|id| Ok(self.store.read(|s| s.external_instance(id))?),
                &|wish| has_editor || demand.wishes.contains(&wish),
                Some((&mut demand.targets_read, &mut demand.expiry)),
            )?;
            if !externals.is_empty() || demand.targets_read.len() > before_handles {
                demand.cache.park();
            }
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let request = &demand.subscription.clone();
            let params = request
                .params
                .iter()
                .map(|p| commonfabric_core_exec::eval::constant_datum(p, &dictionary.public()))
                .collect::<Vec<_>>();
            // The wire image includes empty slots for hidden lists. Only
            // the template walk knows which queries actually ran.
            let mut visited = BTreeSet::new();
            let mut result = demand.empty_views();
            let mut applied = BTreeMap::new();
            let mut view_id = request.view;
            let mut step = "provider";
            let selection = &self.host.installations[&self.policy.instance].selection;
            let restrict_index = !plan.interface.field_scopes.is_empty() || selection.scoped();
            let mut counters = EvalCounters::default();
            let walk = self.store.read_accounted(|snapshot| {
                // Input singletons can have synthetic defaults or reference
                // values that supersede the stored columns in this projection.
                let stored_collection = |relation| {
                    !projection.expired.contains(&relation)
                        && !self.policy.inputs.values().any(|f| f.relation == relation)
                };
                // An older instance can declare an index that the table lacks.
                let has_indexes = |relation| {
                    snapshot.has_indexes(key(plan, relation), &plan.relations[&relation])
                };
                let lineage = plan.header.lineage;
                let ready = if !restrict_index {
                    self.sites
                        .get(&lineage)
                        .map(|sites| text::ready_sites(snapshot, lineage, request.plan, sites))
                        .transpose()?
                } else if let Some(directory) = &selection.directory
                    && !has_text
                    && !self.host.has_instances(self.policy.instance)
                {
                    // The root index spans sibling instances. A complete local
                    // collection can use its own directory partition instead.
                    let mut sites = BTreeMap::new();
                    for view in &demand.mounted {
                        let id = plan.views[view].query;
                        let Some(site) =
                            ExecSpaceCore::directory_site(snapshot, plan, request.plan, id)?
                        else {
                            continue;
                        };
                        let relation = site.relation;
                        let source = &plan.relations[&relation];
                        if matches!(source.source, RelationSource::Stored)
                            && !source.allow_skip
                            && stored_collection(relation)
                            && cursor::local_fields(plan, relation)
                            && !directory.borrowed.contains_key(&relation)
                            && (projection.loaded.contains(&relation)
                                || projection.activated.contains(&relation))
                        {
                            sites.insert(id, site.for_owners([directory.instance].into()));
                        }
                    }
                    Some(std::borrow::Cow::Owned(sites))
                } else {
                    None
                };
                let postings = ready.as_deref().map(|sites| {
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
                // The executor invokes this only for a schema-authorized skip.
                // Keep audit counts off the reader's wire (LABEL-40).
                let skipped = std::cell::Cell::new(0usize);
                let audit = |_: &commonfabric_core_exec::RowKey| {
                    skipped.set(skipped.get() + 1);
                    Ok(())
                };
                evaluator.audit = Some(&audit);
                let provider = match provider::Provider::load(
                    self, &evaluator, demand, snapshot, dictionary,
                ) {
                    Ok(provider) => provider,
                    Err(_) => return Ok(Err(Refusal::Refused)),
                };
                let mut scoped;
                if !provider.deferred.is_empty() {
                    scoped = evaluator.world.clone();
                    scoped.deferred.extend_from_slice(&provider.deferred);
                    evaluator.world = &scoped;
                }
                evaluator.query_bindings = Some(&provider);
                evaluator.postings = postings.as_ref();
                // The template walk returns only evaluator refusals. Carry a
                // storage failure back to the enclosing snapshot unchanged.
                let mut page_error = None;
                let walk = views::walk(plan, request, |id, window| {
                    view_id = id;
                    visited.insert(id);
                    step = "window";
                    let slot = window
                        .map(|w| views::window_id(plan, w))
                        .transpose()?
                        .unwrap_or_default();
                    let view = &plan.views[&id];
                    let q = &plan.queries[&view.query];
                    let missing_inputs = demand
                        .deferred
                        .get(&id)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|r| {
                            !projection.loaded.contains(r) && !projection.activated.contains(r)
                        })
                        .collect::<BTreeSet<_>>();
                    let mut evaluate = || {
                        let scoped;
                        let mut reader = &evaluator;
                        let source = q.nodes.first().and_then(|n| match n.operator {
                            Operator::Scan { relation }
                                if !has_text
                                    && plan.interface.field_scopes.is_empty()
                                    && !demand.display_views.contains(&id) =>
                            {
                                Some(relation)
                            }
                            _ => None,
                        });
                        if let (Some(relation), Some(directory)) = (source, &selection.directory)
                            && mode == ProjectionMode::Live
                            && plan.relations[&relation].scope == Scope::PerSpace
                            && !self.host.has_instances(self.policy.instance)
                        {
                            scoped = if plan.interface.index_reads.contains_key(&view.query)
                                && has_indexes(relation)
                            {
                                evaluator.with_instance_prefix(
                                    view.query,
                                    snapshot,
                                    key(plan, relation),
                                    &projection.classes,
                                    directory.collection_instance(relation),
                                )
                            } else {
                                evaluator.with_instance_lookup(
                                    view.query,
                                    snapshot,
                                    &projection.classes,
                                    |r| {
                                        // Hydration checks reference types against all
                                        // visible headers, including expired targets.
                                        ((projection.loaded.contains(&r)
                                            || projection.activated.contains(&r)
                                            || missing_inputs.contains(&r))
                                            && stored_collection(r)
                                            && has_indexes(r))
                                        .then(|| directory.collection_instance(r))
                                    },
                                )
                            };
                            reader = &scoped;
                        }
                        let page;
                        let bounded;
                        if !missing_inputs.is_empty() {
                            let candidate = source
                                .map(|relation| {
                                    self.page(
                                        reader,
                                        id,
                                        &display,
                                        &params,
                                        dictionary,
                                        snapshot,
                                        &mut projection.pages,
                                        relation,
                                        &missing_inputs,
                                        &projection.classes,
                                        &projection.inspected,
                                    )
                                })
                                .transpose()
                                .map_err(|error| {
                                    page_error = Some(error);
                                    Refusal::InvalidInput
                                })?
                                .flatten();
                            let Some((rows, bound)) = candidate else {
                                needed.extend(&missing_inputs);
                                return Err(Refusal::Missing);
                            };
                            page = rows;
                            bounded = reader
                                .with_instance_page(&page, bound)
                                .ok_or(Refusal::Missing)?;
                            reader = &bounded;
                        }
                        let source = source
                            .filter(|&relation| !restrict_index && has_indexes(relation))
                            .map(|relation| indexed::Source::Sqlite(snapshot, key(plan, relation)));
                        let access = source.map(|s| indexed::Access {
                            source: s,
                            classes: &projection.classes,
                        });
                        step = "read_view";
                        let attempt = super::window::project_view(
                            reader,
                            request,
                            &display,
                            id,
                            window,
                            &params,
                            dictionary,
                            &mut counters,
                            access,
                            demand.projected_only,
                            demand.project_children,
                            Refusal::Refused,
                        );
                        if attempt.is_err() {
                            needed.extend(&missing_inputs);
                        }
                        let (output, mut packed) = attempt?;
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
                        if !demand.member_interfaces.is_empty() {
                            provider.resolve_handles(id, &mut packed);
                        }
                        Ok(packed)
                    };
                    let rows = if demand.remote.contains(&id) {
                        let mut current = self.positions(plan, demand, id);
                        for input in current.inputs.keys().cloned().collect::<Vec<_>>() {
                            if let ViewInput::NextExpiry { relation } = input {
                                current
                                    .schedule_expiry(
                                        snapshot,
                                        key(plan, relation),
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
                        demand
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
                            .clone()?
                    } else {
                        evaluate()?
                    };
                    step = "restore";
                    let mut window = BTreeMap::from([((id, slot), rows)]);
                    let mut restored = views::restore(plan, &window, dictionary)?;
                    if demand.remote.contains(&id) {
                        result.insert((id, slot), window.pop_first().expect("single window").1);
                    }
                    Ok(restored
                        .remove(&(view.query, slot))
                        .ok_or(Refusal::Missing)?
                        .rows)
                });
                if let Some(error) = page_error {
                    // Do not reuse the walk's placeholder refusal on retry.
                    demand.cache.park();
                    return Err(error);
                }
                if skipped.get() != 0 {
                    eprintln!(
                        "Row-set read skipped {} withheld contributors",
                        skipped.get()
                    );
                }
                if walk.is_ok() {
                    let Ok(bindings) = provider.dependencies(&result) else {
                        return Ok(Err(Refusal::Refused));
                    };
                    applied = bindings;
                }
                Ok(walk)
            })?;
            if matches!(walk, Err(Refusal::Refused))
                && demand.projected_only
                && counters.clearance_denied
            {
                return Err(Box::new(UnavailableProjection));
            }
            // A view that cannot be computed without its wish ends and leaves
            // the others of this session open. A view of an embedded instance
            // returns when the wish does.
            if matches!(walk, Err(Refusal::Refused))
                && counters.refused_wish.is_some_and(|id| {
                    demand.projected_only && demand.wishes.contains(&id)
                        || supplied.get(&id).is_some_and(|value| {
                            matches!(*value.value, commonfabric_core_exec::Value::Reason(_))
                        })
                })
            {
                return Err(Box::new(roots::WishRefused));
            }
            if matches!(
                walk,
                Err(Refusal::Refused | Refusal::InvalidInput | Refusal::Missing)
            ) && (self.host.has_instances(self.policy.instance)
                && world
                    .member_unavailable
                    .values()
                    .any(|v| !matches!(*v.value, commonfabric_core_exec::Value::Bool(false)))
                || provider::hides_instance_input(plan, world, session.clearance(), dictionary)?)
            {
                // A page with an instance input that this reader may not read
                // fails in the same way whether or not the input is set.
                // Withdraw the view even if the failure has another cause. A
                // failed update keeps the rows it sent before, and they can
                // hold the member's old value. A withheld member refuses the
                // read, so only another kind of failure is worth a report.
                if let Err(error @ (Refusal::InvalidInput | Refusal::Missing)) = walk {
                    let failure = Failure::new(step, error).at("projection", view_id);
                    diagnostics::report(
                        Some(verified.hash()),
                        Some(view_id),
                        "projection",
                        step,
                        &failure,
                    );
                }
                return Err(Box::new(UnavailableProjection));
            }
            walk.map_err(|e| Failure::new(step, e).at("projection", view_id))?;
            let evaluator = Evaluator::new(
                verified,
                world,
                &session,
                self.identity,
                &bindings,
                &authority,
            );
            let mounts = if demand.project_children {
                // A mounted reader shares one authorized snapshot per projection.
                // The parent browser policy receives only its own inputs.
                let complete = std::cell::OnceCell::new();
                let with_members = |labels: &LabelDictionary| {
                    let complete = complete.get_or_init(|| {
                        let auth = self.roots.sessions.get(&self.actor.id)?;
                        if !auth.cap().can_read() || auth.live(crate::lifecycle::now()).is_err() {
                            return None;
                        }
                        let mut policy = self.policy.clone();
                        policy.space_members =
                            self.roots.roles.participants(self.actor.principal)?;
                        Some(policy)
                    });
                    Some(complete.as_ref()?.session(self.session, 0, labels).ok()?.0)
                };
                let owners = views::checked_owners(
                    &evaluator,
                    request,
                    display.clone(),
                    &result,
                    dictionary,
                )
                .map_err(|e| Failure::new("check_sinks", e).at("projection", request.view))?;
                let previous = demand.leaves.begin(
                    session.clearance(),
                    &display,
                    self.host.publication.role_revision,
                );
                let mut children = mounts::Windows {
                    owners: Some(owners),
                    previous,
                    read: self,
                    demand,
                    worlds,
                    applied: &mut applied,
                    places: Default::default(),
                };
                mounts::collect(
                    &mut children,
                    &evaluator,
                    request,
                    &display,
                    &result,
                    dictionary,
                    &mounts::Roster::new(&with_members),
                )
                .ok_or("Child projection unavailable")?;
                Some(children.places)
            } else {
                views::check(evaluator, request, display, &result, dictionary)
                    .map_err(|e| Failure::new("check_sinks", e).at("projection", request.view))?;
                None
            };
            self.release_links(
                plan,
                &mut result,
                &mut demand.links,
                &mut demand.targets_read,
            );
            // The browser overlays its local drafts on direct editor copies.
            // Release reconstructs session singletons at their declared defaults.
            // After checking the live sinks, send that baseline for private
            // copies only. Keep presence, labels and computed fields intact.
            for ((id, _), output) in &mut result {
                // A shared editor receives the versioned stream separately.
                if let Some(editors) = plan.interface.text_editors.get(id) {
                    let template = &plan.templates[&plan.views[id]
                        .template
                        .ok_or("Missing text editor template")?];
                    for hole in editors.keys() {
                        let column = template.holes[hole].field;
                        for row in &mut output.rows {
                            if let Some(copy) = row.fields.get_mut(&column.0)
                                && copy.value.is_some()
                            {
                                copy.value = Some(Stored::text(&Text::from("")));
                            }
                        }
                    }
                }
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
                    restore_editor(output, *column, control, default);
                }
            }
            let mut missing = requests.map_or_else(Vec::new, |host| host.take_missing());
            window::retain_requests(plan, visited.iter().copied(), &mut missing);
            demand.missing_requests = missing;
            Ok((result, applied, mounts))
        })();
        // This viewer's requests must not enter a reusable projection.
        world.requests = None;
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
    viewer: columns::Viewer,
) -> HostResult<bool> {
    let plan = verified.executable();
    if collaborative::enabled(plan) {
        return Ok(false);
    }
    let mut worlds = Worlds::default();
    let projection = &mut *worlds.project(verified, viewer, policy, labels, root, None)?;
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
    Ok(store.read(|snapshot| {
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

/// Restore the private baseline only for a direct copy of the checked draft.
/// The client overlays its current text after release.
pub(crate) fn restore_editor(
    output: &mut views::Output,
    column: FieldId,
    control: &views::Field,
    default: &Datum,
) {
    let Value::Text(text) = &*default.value else {
        return;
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
