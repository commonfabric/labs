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
    Historical,
}

/// Everything that a projection was computed from. Another one gives the same
/// page while nothing of it changes.
pub(super) struct Basis {
    positions: Positions,
    policy: BrowserPolicy,
    grants: (usize, usize),
    /// Which members can make the requests of a page.
    roles: u64,
    // Includes rows that a query read through an index.
    expiry: ProviderExpiry,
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
    pub revisions: &'a revisions::Revisions,
    pub reshaped: &'a BTreeMap<RelationKey, u64>,
    pub store: &'a Store,
}

/// An external read can lose the recipient between loads of a refresh.
/// Start both again after that transition, which is final.
fn for_recipient<T>(departed: impl Fn() -> bool, mut load: impl FnMut() -> T) -> T {
    let left = departed();
    let result = load();
    if !left && departed() {
        return load();
    }
    result
}

#[test]
fn a_departure_invalidates_both_loads_of_a_refresh() {
    use std::cell::Cell;
    let gone = Cell::new(false);
    let mut reads = 0;
    let mut loads = 0;
    let mut load = || {
        loads += 1;
        if gone.get() {
            return None;
        }
        reads += 1;
        gone.set(true);
        Some(1)
    };
    let pair = for_recipient(|| gone.get(), || (load(), load()));
    assert_eq!(pair, (None, None));
    assert_eq!(loads, 4);
    assert_eq!(reads, 1);

    // Without an interrupted read the comparison sees both original values.
    let pair = for_recipient(|| false, || (Some(1), Some(2)));
    assert_eq!(pair, (Some(1), Some(2)));
}

impl Read<'_> {
    fn released_page(&self, k: RelationKey, owner: &[u8; 32]) -> Option<&world::ReleasedPage> {
        self.host
            .released_page
            .as_ref()
            .filter(|page| page.at(self.root, k, owner))
    }

    pub(super) fn collection_len(
        &self,
        snapshot: &binding::Snapshot,
        k: RelationKey,
        scope: binding::RowScope,
    ) -> binding::Result<usize> {
        if scope.partition != 0 {
            return snapshot.collection_len(k, scope);
        }
        let owner = &scope.owner;
        if !binding::is_unwanted()
            && let Some(page) = self.released_page(k, owner)
        {
            return Ok(page.count());
        }
        snapshot.collection_len_in(self.root, k, owner)
    }

    /// Whether the viewer's page can show why a list has no rows.
    pub(super) fn list_reasons(&self) -> bool {
        let session = self.roots.sessions.get(&self.actor.id);
        session.is_some_and(|session| session.list_reason)
    }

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
                Some(|handle| resolver.inside(self.store, handle)),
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
        let k = key(plan, source);
        let shared = scope
            .selection
            .directory
            .as_ref()
            .filter(|_| plan.relations[&source].scope == Scope::PerSpace)
            .and_then(|d| self.released_page(k, &d.collection_instance(source)));
        for id in ids {
            let Some(row) = pages.read_page(self.root, snapshot, shared, k, id.as_bytes())? else {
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
                let Some(row) = pages.get(self.root, snapshot, key(plan, target), &id)? else {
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
        let instance = Id::from_bytes(self.policy.instance);
        if !self
            .roots
            .sees(self.actor, self.store, self.labels, instance)
        {
            return Err("Instance unavailable".into());
        }
        Ok(())
    }

    /// Whether a row that this reader may read was valid at `since` and has
    /// expired by now. If `since` is not known, a row that expired at any time
    /// counts. The reader can see the answer, so a row that is withheld from them
    /// does not count.
    fn lost_row(
        &self,
        plan: &ExecutablePlan,
        relations: &BTreeSet<RelationId>,
        since: impl FnOnce() -> HostResult<Option<u64>>,
    ) -> HostResult<bool> {
        let scope = self.host.reader(self.actor.principal, self.policy.instance);
        let mut expired = Vec::new();
        for &relation in relations {
            let source = self.root.relation(key(plan, relation));
            let source = source.ok_or("Unloaded relation")?;
            for row in source
                .slots()
                .filter_map(|slot| calls::header(plan, relation, source, slot))
            {
                if let Some(end) = row.expiry.and_then(|end| u64::try_from(end).ok())
                    && end < self.policy.time
                    && scope.visible(plan, relation, &row)
                {
                    expired.push((end, relation, row.labels.existence));
                }
            }
        }
        if !expired.is_empty()
            && let Some(time) = since()?
        {
            expired.retain(|&(end, ..)| end >= time);
        }
        if expired.is_empty() {
            return Ok(false);
        }
        let mut labels = LabelDictionary::new();
        labels.advance_positions(self.policy.position)?;
        let mut classes = BTreeMap::new();
        for (id, label) in table(self.labels, self.policy, &[])? {
            classes.insert(id, labels.intern(label)?);
        }
        let mut world = commonfabric_core_exec::World::default();
        checked(cfc::resolve(
            plan,
            self.policy,
            &classes,
            &mut labels,
            &mut world,
        ))?;
        let (session, display) = checked(self.policy.session(self.session, 0, &labels))?;
        for (_, relation, class) in expired {
            let existence = labels.intern(portable_class(self.labels, class)?)?;
            let membership = commonfabric_core_exec::runtime::Destination::Membership(relation);
            let membership = &world.destinations[&membership].ceiling;
            let mut readable = true;
            for bound in [&world.existence[&relation], membership, &existence] {
                for clearance in [session.clearance(), &display] {
                    readable &= labels.can_access_id(clearance, bound)?;
                }
            }
            if readable {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The last change to rows in this reader's collection. Loading a new
    /// image counts as a change to every collection.
    pub(super) fn revision(&self, plan: &ExecutablePlan, relation: RelationId) -> u64 {
        let selection = &self.host.installations[&self.policy.instance].selection;
        let scope = plan.relations[&relation].scope;
        let key = key(plan, relation);
        // A call in a list belongs to the row that made it. Its owner can
        // differ from the owner of the collection.
        let revision = if calls::caller(plan, relation).is_some() {
            self.revisions.get(&key).copied().unwrap_or_default()
        } else {
            self.revisions
                .selected(key, selection, scope, self.actor.principal)
        };
        revision.max(self.host.loaded)
    }

    fn positions(&self, plan: &ExecutablePlan, demand: &Demand, view: ViewId) -> Positions {
        let pos = self.root.positions();
        // An optional reference depends on whether its row is there, and not on
        // the fields of that row.
        let reshaped = |targets: Option<&BTreeSet<RelationId>>| {
            let batches = targets.into_iter().flatten().map(|&target| {
                let changed = self.reshaped.get(&key(plan, target)).copied();
                changed.unwrap_or(0).max(self.host.loaded)
            });
            batches.max().unwrap_or(0)
        };
        let revision = |r| {
            self.revision(plan, r)
                .max(reshaped(demand.optional_targets.get(&r)))
        };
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
                            let own = demand
                                .controls
                                .get(field)
                                .map_or_else(|| revision(field.relation), |v| v.0);
                            own.max(reshaped(demand.optional_values.get(field)))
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
        for &relation in demand.calls.get(&view).into_iter().flatten() {
            let input = ViewInput::Relation { relation };
            result.inputs.insert(input, revision(relation));
        }
        result.tick(self.policy.time);
        result
    }

    /// The positions of all that the views of the page read, and of the rows
    /// that the browser gets beside them.
    fn page_positions(&self, plan: &ExecutablePlan, demand: &Demand) -> Positions {
        let pos = self.root.positions();
        let mut page = Positions {
            generation: pos.generation,
            batch: pos.batch,
            inputs: BTreeMap::new(),
        };
        for &view in &demand.mounted {
            page.inputs
                .extend(self.positions(plan, demand, view).inputs);
        }
        for relation in demand.released_relations() {
            let revision = self.revision(plan, relation);
            page.inputs
                .insert(ViewInput::Relation { relation }, revision);
        }
        page
    }

    /// What the finished projection was computed from, or `None` if the page
    /// shows something that has no position of its own. Its next refresh then
    /// computes it.
    fn basis(
        &self,
        plan: &ExecutablePlan,
        demand: &Demand,
        classes: &BTreeMap<u32, commonfabric_core_kernel::TimedLabel>,
    ) -> HostResult<Option<Box<Basis>>> {
        // Both patterns name every field, so that a new one does not compile
        // before it has a place here. What can change with no change of a
        // position belongs into `elsewhere` or into `Basis`.
        let Demand {
            // A page with one of these is computed at each commit.
            join_responses,
            // A basis for a page with parts also has to have the instance that
            // each stored pattern reference comes from, the parts that failed,
            // and the values that the tab holds for each drawn instance.
            project_children,
            opens_parts,
            missing_requests,
            applied,
            member_interfaces,
            wishes,
            // The instances that references lead to have no position here, and
            // neither have the ones that those read.
            targets_read,
            // The basis has the positions of what these name, and the expiry.
            mounted: _,
            calls: _,
            bindings: _,
            controls: _,
            prediction: _,
            holds: _,
            known: _,
            projected_editors: _,
            expiry,
            // `unchanged` or its caller compares these.
            position: _,
            policies: _,
            viewer_role: _,
            role_revision: _,
            withdrawn: _,
            cache: _,
            read: _,
            // These decide which rows the page is told are missing. The caller
            // makes that list before it asks `unchanged`, and the list is a part
            // of the policy.
            chosen: _,
            carried: _,
            rights: _,
            reference_expiry: _,
            missing: _,
            loaded: _,
            // These follow from the plan and the subscription. The basis has the
            // positions of the lists that the optional references name.
            optional_targets: _,
            optional_values: _,
            subscription: _,
            request_id: _,
            parameters: _,
            relations: _,
            targets: _,
            tab_targets: _,
            deferred: _,
            optional: _,
            children: _,
            captures: _,
            slots: _,
            display_views: _,
            session_inputs: _,
            session_editors: _,
            text_properties: _,
            projected_only: _,
            remote: _,
            // `targets_read` tells whether the page met a reference. The basis
            // has the position of the place that a later one is written to.
            shows_exports: _,
            reads_members: _,
            // These are results of a projection, or calls that wait for one.
            links: _,
            leaves: _,
            waiting: _,
            members_changed: _,
        } = demand;
        let Read {
            roots,
            host,
            // The basis has the positions in these, and the policy.
            root: _,
            revisions: _,
            reshaped: _,
            labels: _,
            policy: _,
            store: _,
            // An index for a search changes how it is computed, not its result.
            sites: _,
            // These stay the same for the subscription and its plan.
            assets: _,
            actor: _,
            session: _,
            identity: _,
        } = self;
        // A public address in a stored row follows the position of that
        // row. A private opening reads its audience through targets_read.
        let addresses_only = *opens_parts
            && plan.inputs.values().all(|input| input.wish.is_none())
            && self
                .assets
                .entries
                .get(&demand.subscription.plan)
                .is_some_and(|asset| asset.addresses_only());
        let elsewhere = *join_responses
            || (*project_children || *opens_parts) && !addresses_only
            || !missing_requests.is_empty()
            || !applied.is_empty()
            || !member_interfaces.is_empty()
            || !wishes.is_empty()
            || !targets_read.is_empty()
            || host.has_instances(self.policy.instance)
            || roots.has_read_grant(self.actor);
        let interface = &plan.interface;
        let outside_rows = !interface.field_scopes.is_empty()
            || !interface.text_contracts.is_empty()
            || collaborative::enabled(plan);
        // A label can end at a time of its own.
        let timed = || {
            classes
                .keys()
                .filter(|&&id| id != 0)
                .any(|&id| self.labels.class_shape(id).is_none_or(|l| !l.is_static()))
        };
        if elsewhere || outside_rows || timed() {
            return Ok(None);
        }
        let positions = self.page_positions(plan, demand);
        let mut due = positions.clone();
        let now = self.policy.time as i64;
        let relations = positions.inputs.keys().filter_map(|input| match input {
            ViewInput::NextExpiry { relation } => Some(key(plan, *relation)),
            _ => None,
        });
        self.store.read(|snapshot| {
            relations
                .into_iter()
                .try_for_each(|relation| due.schedule_expiry(snapshot, relation, now))
        })?;
        let mut expiry = *expiry;
        for (input, &end) in &due.inputs {
            if matches!(input, ViewInput::NextExpiry { .. }) && end > 0 {
                expiry.include(ProviderExpiry(i64::try_from(end - 1).ok()));
            }
        }
        Ok(Some(Box::new(Basis {
            positions,
            policy: self.policy.clone(),
            grants: self.labels.grant_revision(),
            roles: self.host.publication.role_revision,
            expiry,
        })))
    }

    /// Whether a value that the page looks up depends on the instance of the page.
    /// A press can change that instance before the server knows of it.
    fn looks_up_itself(&self, plan: &ExecutablePlan, demand: &Demand) -> bool {
        let own = self.policy.instance;
        let reads_own = |id: &[u8; 32]| {
            let installation = self.host.installations.get(id);
            let directory = installation.and_then(|i| i.selection.directory.as_ref());
            *id == own
                || directory.is_some_and(|d| d.borrowed.values().any(|lender| *lender == own))
        };
        // The targets lack the wishes of the page itself that the space supplies.
        let mut wishes = demand
            .wishes
            .iter()
            .filter_map(|id| plan.inputs[id].wish.as_ref());
        let space = wishes.any(|wish| wish.source == WishSource::Space);
        let root = self.roots.local_root(self.actor).filter(|_| space);
        root.is_some_and(|root| reads_own(&root.instance()))
            || demand.targets_read.iter().any(|target| match target {
                Target::Handle(id) => reads_own(id),
                Target::Wish { instance, .. } => instance.as_ref().is_some_and(reads_own),
            })
    }

    /// Whether another projection would give the page that the browser has.
    pub(super) fn unchanged(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &Demand,
        shown: Option<&views::Image>,
    ) -> bool {
        let Some(basis) = &demand.read else {
            return false;
        };
        let plan = verified.executable();
        let policy = BrowserPolicy {
            time: self.policy.time,
            ..basis.policy.clone()
        };
        // A change outside of the rows empties the cache.
        let same = demand.cache.retained() > 0
            && demand.position == self.policy.position
            && policy == *self.policy
            && basis.grants == self.labels.grant_revision()
            && basis.roles == self.host.publication.role_revision
            && basis.policy.time <= self.policy.time
            && !basis.expiry.passed(self.policy.time as i64)
            && basis.positions.current(&self.page_positions(plan, demand))
            && self.check_existence().is_ok();
        if same && cursor::check_loads() {
            let fresh = self.fresh(verified, demand).map(|(mut image, ..)| {
                demand.holds.omit(&mut image);
                image
            });
            assert!(
                fresh.is_ok_and(|image| Some(&image) == shown),
                "A page that was not computed again has changed"
            );
        }
        same
    }

    /// Computes the page with a new dictionary and no rows or results of an
    /// earlier projection.
    fn fresh(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &Demand,
    ) -> HostResult<world::Output> {
        let mut cold = Demand::new(
            self.assets,
            verified.executable(),
            demand.subscription.clone(),
            self.policy,
            self.host.installations[&self.policy.instance]
                .selection
                .directory
                .is_some(),
            self.roots.abilities(self.actor),
        )?;
        cold.controls.clone_from(&demand.controls);
        cold.deferred.clone_from(&demand.deferred);
        self.project_at(
            verified,
            &mut cold,
            &mut Worlds::default(),
            ProjectionMode::Reference,
        )
    }

    pub fn project(
        &self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        demand: &mut Demand,
        worlds: &mut Worlds,
    ) -> HostResult<world::Output> {
        let (actual, expected) = for_recipient(
            || self.departed(),
            || {
                let offers = cursor::check_loads().then(|| self.roots.home_offers(self.actor));
                let actual = self.to_recipient(|| {
                    self.project_at(verified, demand, worlds, ProjectionMode::Live)
                });
                let expected = offers.map(|before| {
                    let fresh = self.to_recipient(|| self.fresh(verified, demand));
                    (before, fresh)
                });
                (actual, expected)
            },
        );
        if let Some((before, expected)) = expected {
            // A Home can publish a new snapshot between loads. That publication
            // asks for another projection with the new offers.
            assert!(
                self.roots.offers_changed(self.actor, &before)
                    || actual.as_ref().map_err(ToString::to_string)
                        == expected.as_ref().map_err(ToString::to_string),
                "Incremental projection disagrees with fresh hydration"
            );
        }
        actual
    }

    fn departed(&self) -> bool {
        self.host
            .directory_links
            .get(&self.actor.id)
            .is_some_and(|links| links.departed())
    }

    fn to_recipient(
        &self,
        load: impl FnOnce() -> HostResult<world::Output>,
    ) -> HostResult<world::Output> {
        if self.departed() {
            return Err(UnavailableProjection.into());
        }
        load()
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
        let mut viewer = self.host.viewer(
            self.actor,
            self.policy.instance,
            columns::Source::Store(self.store),
        );
        if demand.join_responses {
            viewer.reader.answers = Some(AnswerReaders::for_page(
                self.policy.instance,
                self.actor,
                self.roots,
            ));
        }
        let mut projection = worlds.project_without(
            &demand.optional,
            verified,
            viewer,
            self.policy,
            self.labels,
            self.root,
            None,
        )?;
        demand.begin(self.policy.time);
        if self.host.has_instances(self.policy.instance)
            || super::composition::lists_absent(verified)
        {
            let read = demand.shows_exports.then_some(self);
            demand.cache.park();
            self.host.compose_inputs(
                &mut projection,
                self.actor,
                self.session,
                self.policy,
                self.labels,
                columns::Source::Store(self.store),
                &|id| self.roots.sees(self.actor, self.store, self.labels, id),
                Some(demand),
                read,
                &Trail::new(self.policy.instance),
            )?;
        }
        if mode != ProjectionMode::Historical && !demand.deferred.is_empty() {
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
        let historical = mode == ProjectionMode::Historical;
        demand.read = None;
        demand.known = Default::default();
        if demand.position != self.policy.position || demand.policies != self.policy.bindings {
            demand.cache.park();
            demand.links = Default::default();
            demand.position = self.policy.position;
            demand.policies.clone_from(&self.policy.bindings);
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
            let edits = mode == ProjectionMode::Reference;
            self.store
                .read_accounted(|s| projection.restore_text(plan, self.labels, s, edits))?;
        }
        self.roots
            .check_projection(self.actor, self.labels, projection)?;
        self.host.bind_local_roles(
            plan,
            self.roots.access(self.actor),
            self.policy,
            self.session,
            projection,
            self.labels,
            columns::Source::Store(self.store),
            |id| self.roots.sees(self.actor, self.store, self.labels, id),
        )?;
        projection.classes.insert(0, projection.dictionary.public());
        let mut saved = BTreeMap::new();
        let mut replaced = vec![];
        let (loaded, activated) = (&projection.loaded, &projection.activated);
        let dictionary = &mut projection.dictionary;
        let world = &mut projection.world;
        let homes = self.roots.attach(self.actor, plan, world);
        homes.track(self.roots, self.actor, plan, self.policy, demand, false);
        if !plan.interface.text_contracts.is_empty() {
            demand.cache.park();
        }
        let result = (|| -> HostResult<world::Output> {
            let (session, display) = checked(self.policy.session(self.session, 0, dictionary))?;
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
                let row = world.rows.get(&key).ok_or("Missing session singleton")?;
                saved.entry(key.clone()).or_insert_with(|| row.clone());
                let value = checked(client::SessionValue::new(
                    world,
                    plan,
                    ty,
                    value,
                    session.clearance(),
                    &|relation| loaded.contains(&relation) || activated.contains(&relation),
                    dictionary,
                ))?;
                let at = (plan, self.policy);
                replaced.push(checked(value.store(world, at, &key, field.field))?);
            }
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
                    self.host.installations[&self.policy.instance]
                        .creator
                        .map(|_| self.roots.askers(self.actor)),
                ))
            });
            if let Some(requests) = &requests {
                self.host.effects.bind_embeddings(plan, world, dictionary);
                demand.expiry.include(requests.expiry());
            }
            world.requests = requests
                .clone()
                .map(|host| host as std::rc::Rc<dyn commonfabric_core_exec::requests::Host>);
            let before_handles = demand.targets_read.len();
            // A page with a text editor stays here even if one of its parts
            // reads an instance. Any other page here needs only the instances
            // that its own views look up.
            let has_editor = plan.shared_editors().next().is_some();
            let wishes = demand.wishes.clone();
            let addresses_only = demand.opens_parts
                && wishes.is_empty()
                && self
                    .assets
                    .entries
                    .get(&verified.hash())
                    .is_some_and(|asset| asset.addresses_only());
            if !addresses_only {
                let externals = self.resolve_handles(
                    verified,
                    &supplied,
                    world,
                    &session,
                    dictionary,
                    worlds,
                    demand,
                    &|wish| has_editor || wishes.contains(&wish),
                    (&Trail::new(self.policy.instance), false),
                )?;
                if !externals.is_empty() || demand.targets_read.len() > before_handles {
                    demand.cache.park();
                }
            }
            if super::composition::lists_absent(plan) {
                let clearance = session.clearance();
                super::composition::named_lists(verified, clearance, dictionary, world)?;
            }
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            // The mounted instances are parts of the same page.
            let calls = Default::default();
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
            let share =
                !historical
                    && self.host.released_page.as_ref().is_some_and(|page| {
                        page.prefix(verified.hash(), self.policy.time).is_some()
                    });
            let project = |snapshot: &binding::Snapshot| {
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
                // SQLite indexes describe the head. Rewound projections read
                // their materialized relations in the private image.
                let lineage = plan.header.lineage;
                let ready = if historical {
                    None
                } else if !restrict_index {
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
                let scoped = provider.scope(evaluator.world);
                evaluator.world = scoped.as_ref().unwrap_or(evaluator.world);
                evaluator.query_bindings = Some(&provider);
                evaluator.postings = postings.as_ref();
                evaluator.repeated_calls = Some(&calls);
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
                            !historical
                                && !projection.loaded.contains(r)
                                && !projection.activated.contains(r)
                        })
                        .collect::<BTreeSet<_>>();
                    let mut evaluate = || {
                        let scoped;
                        let index;
                        let mut reader = &evaluator;
                        let source = q.nodes.first().and_then(|n| match n.operator {
                            Operator::Scan { relation }
                                if !historical
                                    && !has_text
                                    && plan.interface.field_scopes.is_empty()
                                    && !demand.display_views.contains(&id) =>
                            {
                                Some(relation)
                            }
                            _ => None,
                        });
                        if let (Some(relation), Some(directory)) = (source, &selection.directory)
                            && mode == ProjectionMode::Live
                            && matches!(
                                plan.relations[&relation].scope,
                                Scope::PerSpace | Scope::PerUser
                            )
                            && !self.host.has_instances(self.policy.instance)
                        {
                            scoped = if plan.interface.index_reads.contains_key(&view.query)
                                && has_indexes(relation)
                            {
                                index = indexed::InstanceIndex::new(
                                    snapshot,
                                    key(plan, relation),
                                    directory.collection_scope(
                                        relation,
                                        plan.relations[&relation].scope,
                                        self.actor.principal,
                                    ),
                                );
                                if let Some(page) = self.released_page(
                                    key(plan, relation),
                                    &directory.collection_instance(relation),
                                ) && let Some(prefix) =
                                    page.prefix(verified.hash(), self.policy.time)
                                {
                                    index.use_prefix(prefix, self.policy.time as i64);
                                }
                                evaluator.with_instance_prefix(
                                    view.query,
                                    &index,
                                    &projection.classes,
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
                                        .then(|| {
                                            directory.collection_scope(
                                                r,
                                                plan.relations[&r].scope,
                                                self.actor.principal,
                                            )
                                        })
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
                            if let Some(relation) = source
                                && let Some(proof) = &mut projection.prefix
                            {
                                proof.keep_prefix(key(plan, relation), reader);
                            }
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
                        // A list can fail for want of rows that are not loaded.
                        if attempt.as_ref().map_or(true, |(output, _)| output.is_err())
                            && !missing_inputs.is_empty()
                        {
                            needed.extend(&missing_inputs);
                            return Err(attempt.err().unwrap_or(Refusal::Missing));
                        }
                        let (output, mut packed) = attempt?;
                        if let Ok(output) = &output
                            && let Some(properties) = demand.text_properties.get(&id)
                        {
                            step = "component_property";
                            redact_properties(
                                &evaluator,
                                &display,
                                id,
                                properties,
                                output,
                                &mut packed,
                                dictionary,
                            )?;
                        }
                        // Where the server draws the parts, it finds the plan
                        // of each instance and marks one that it cannot draw.
                        if !demand.member_interfaces.is_empty() && !demand.project_children {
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
                    let restored = restored
                        .remove(&(view.query, slot))
                        .ok_or(Refusal::Missing)?;
                    // Such a page may also compute the list itself, so it is
                    // not enough to look for the reason in what it gets.
                    if restored.is_err() && !self.list_reasons() {
                        return Err(Refusal::Refused);
                    }
                    Ok(restored.map(|output| output.rows))
                });
                if let Some(error) = page_error {
                    // Do not reuse the walk's placeholder refusal on retry.
                    demand.cache.park();
                    return Err(error);
                }
                if skipped.get() != 0 && !historical {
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
            };
            let walk = if share {
                self.store.read_projection(project)?
            } else {
                self.store.read_accounted(project)?
            };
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
                // Another wish of the view can be the one that waits. What the
                // view lacks is known only once every home can be read.
                let waits = counters
                    .refused_wish
                    .iter()
                    .chain(&demand.wishes)
                    .filter_map(|id| plan.inputs.get(id)?.wish.as_ref())
                    .filter_map(|wish| world.wishes.waits(wish, &session))
                    .map(|home| self.roots.homes.closed.retry_ms(home))
                    .max();
                return Err(Box::new(roots::WishRefused { waits }));
            }
            if matches!(
                walk,
                Err(Refusal::Refused | Refusal::InvalidInput | Refusal::Missing)
            ) && ((self.host.has_instances(self.policy.instance) || demand.reads_members)
                && world.lacks_member()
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
            if let Err(error) = walk {
                let failure = Failure::new(step, error).at("projection", view_id);
                let bound = counters.limit.filter(|_| error == Refusal::Limit);
                // Which limit was reached depends on every row given to the
                // evaluation, and on what its query read from elsewhere, such
                // as an index or a wish. The label of the query covers that.
                let visible = bound.is_some()
                    && counters.take_failure_or_bound().is_some_and(|read| {
                        dictionary.can_access_id(&display, &read.label) == Ok(true)
                    })
                    && world.visible(&display, dictionary);
                return Err(Box::new(failure.reached(bound, visible)));
            }
            let mut evaluator = Evaluator::new(
                verified,
                world,
                &session,
                self.identity,
                &bindings,
                &authority,
            );
            evaluator.repeated_calls = Some(&calls);
            if let Some((wishes, members)) = demand.holds.lookups()
                && !self.looks_up_itself(plan, demand)
            {
                demand.known = client::lookups::Known::new(
                    &evaluator,
                    dictionary,
                    [session.clearance(), &display],
                    &supplied,
                    wishes.into_iter(),
                    &members,
                );
            }
            let mut parts = Default::default();
            let mounts = if demand.project_children || demand.opens_parts {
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
                let draws = demand.project_children;
                let opens = demand.opens_parts;
                let collect = |part_targets: Option<&binding::Snapshot<'_>>| {
                    let mut children = mounts::Windows {
                        part_targets,
                        has_external_instances: None,
                        owners: Some(owners),
                        previous,
                        read: self,
                        demand,
                        worlds,
                        applied: &mut applied,
                        places: mounts::Places::naming_parts(
                            self.roots
                                .sessions
                                .get(&self.actor.id)
                                .is_none_or(|verified| verified.failed_parts),
                        ),
                    };
                    let parts = mounts::collect(
                        &mut children,
                        &evaluator,
                        request,
                        &display,
                        &result,
                        dictionary,
                        &mounts::Roster::new(&with_members),
                    )?;
                    Some((parts, draws.then_some(children.places)))
                };
                // Look up every part on the same snapshot, including the
                // decision that this space holds no external references.
                let (addresses, places) = if opens {
                    self.store.read(|snapshot| Ok(collect(Some(snapshot))))?
                } else {
                    collect(None)
                }
                .ok_or("Child projection unavailable")?;
                parts = addresses;
                places
            } else {
                views::check(evaluator, request, display, &result, dictionary)
                    .map_err(|e| Failure::new("check_sinks", e).at("projection", request.view))?;
                None
            };
            views::release_parts(&mut result, &parts);
            // `prediction_rows` compares stored rows with these columns.
            if demand.project_children && demand.prediction.is_empty() {
                views::empty_captures(plan, &mut result, dictionary);
            }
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
            // A shared editor receives the versioned stream separately.
            let mut shared = BTreeMap::new();
            for (template, hole, _) in plan.shared_editors() {
                let template = &plan.templates[&template];
                shared
                    .entry(template.view)
                    .or_insert_with(BTreeSet::new)
                    .insert(template.holes[&hole].field);
            }
            for ((id, _), output) in &mut result {
                for column in shared.get(id).into_iter().flatten() {
                    for row in &mut output.rows {
                        if let Some(copy) = row.fields.get_mut(&column.0)
                            && copy.value.is_some()
                        {
                            copy.value = Some(Stored::text(&Text::from("")));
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
            if !historical {
                let mut missing = requests.map_or_else(Vec::new, |host| host.take_missing());
                window::retain_requests(plan, visited.iter().copied(), &mut missing);
                demand.missing_requests = missing;
            }
            Ok((result, applied, mounts))
        })();
        // This viewer's requests must not enter a reusable projection.
        world.requests = None;
        world.rows.extend(saved);
        for replaced in replaced {
            replaced.unbury(world);
        }
        if mode == ProjectionMode::Live && result.is_ok() {
            demand.read = self.basis(plan, demand, &projection.classes)?;
        }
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

/// The relations that the views of the page can read. A projection gives a field
/// of the page its default if the image does not have the relation of that field,
/// so the result includes these relations even if no view scans them.
fn retained_relations(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
) -> BTreeSet<RelationId> {
    let mut relations = demand.relations.clone();
    let fields = policy.inputs.values().map(|field| field.relation);
    relations.extend(fields.filter(|r| plan.relations[r].scope != Scope::PerSession));
    demand.include_responses(plan, &mut relations);
    if demand.project_children {
        relations.extend(&demand.captures);
    }
    for view in &demand.mounted {
        relations.extend(demand::collections(
            plan,
            plan.views[view].inputs.iter().cloned(),
        ));
    }
    demand::include_targets(plan, &mut relations);
    relations
}

/// Rebuilds the demanded relations at a confirmed pair of partition positions.
/// A position can span several batches, including writes by other principals.
fn retained_image(
    read: &CoreRead,
    requested: crate::protocol::Positions,
    part: u32,
    plan: &ExecutablePlan,
    relations: &BTreeSet<RelationId>,
) -> HostResult<MemoryImage> {
    use commonfabric_core_store::{log, sequencer::change_floor};

    let store = read.store();
    let keys: Vec<_> = relations.iter().map(|&r| key(plan, r)).collect();
    let (base, state) = store.read(|snapshot| {
        let head = snapshot.image_positions()?;
        let invalid = binding::Error::Format("Unavailable subscription position");
        let Some(user) = requested.user else {
            return Err(invalid);
        };
        if requested.space < change_floor(snapshot, 0)? || user < change_floor(snapshot, part)? {
            return Err(invalid);
        }
        let floor = log::history_floor(snapshot)?;
        let mut batch = head.batch;
        while batch >= floor && batch > 0 {
            let Some(record) = log::read_batch(snapshot, head.generation, batch)? else {
                return Err(invalid);
            };
            let header = record.header;
            let position = header.partition_positions.get(&part).copied().unwrap_or(0);
            if header.generation != head.generation
                || header.space_position < requested.space
                || position < user
            {
                return Err(invalid);
            }
            if (header.space_position, position) == (requested.space, user) {
                break;
            }
            batch -= 1;
        }
        if batch < floor || (batch == 0 && (requested.space != 0 || user != 0)) {
            return Err(invalid);
        }
        let base = image::Positions {
            generation: head.generation,
            batch,
            space_position: requested.space,
            partitions: [(part, user)].into_iter().collect(),
        };
        Ok((
            base,
            log::rebuild_at_batch(snapshot, head.generation, batch, &keys)?,
        ))
    })?;
    let mut image = MemoryImage::new(base.clone());
    for (key, rows) in state {
        let mut columns = checked(client::storage_columns(plan, key.relation))?;
        columns.indexes = store.image_indexes(key)?;
        let loaded = image.accounting().build_relation(
            key,
            &columns,
            rows.into_values().map(image::Row::from),
        )?;
        image.install_relation(loaded, &base, &[])?;
    }
    Ok(image)
}

/// The time in seconds of the first batch at the positions of `held`. A page can
/// hold the positions since then, because a write to another user's partition
/// does not change them. Returns nothing where the history does not reach back
/// to that batch.
fn held_since(
    store: &binding::Store,
    held: &image::Positions,
    part: u32,
) -> HostResult<Option<u64>> {
    use commonfabric_core_store::log;

    let user = held.partitions.get(&part).copied().unwrap_or(0);
    Ok(store.read(|snapshot| {
        let floor = log::history_floor(snapshot)?.max(1);
        if held.batch < floor {
            return Ok(None);
        }
        // Positions never decrease from one batch to the next.
        let (mut first, mut last) = (floor, held.batch);
        while first < last {
            let middle = first + (last - first) / 2;
            let header = log::batch_header(snapshot, middle)?;
            // An older record omits a partition that it did not write. The page
            // can have been open then.
            let position = *header.partition_positions.get(&part).unwrap_or(&user);
            if (header.space_position, position) == (held.space_position, user) {
                last = middle;
            } else {
                first = middle + 1;
            }
        }
        // A page at the initial positions can be older than the first batch.
        if first == floor && (floor > 1 || (held.space_position, user) == (0, 0)) {
            return Ok(None);
        }
        let time = log::batch_header(snapshot, first)?.coarse_time_ms;
        Ok(u64::try_from(time).ok().map(|time| time / 1000))
    })?)
}

impl ExecSpaceCore {
    /// Computes a catch-up frame against the newly admitted, checked window.
    /// The historical read has private demand and cannot advance the live peer.
    /// `held` names the plans of the page (SERVER-18).
    pub fn resume(
        &self,
        read: CoreRead,
        actor: ActingSession,
        sub: u32,
        requested: crate::protocol::Positions,
        held: &[[u8; 32]],
    ) -> HostResult<crate::protocol::FrameMessage> {
        self.resume_window(read, actor, sub, requested, Some(held))
    }

    /// As `resume`. Without `held`, the page still has the session in which it
    /// got its view. The directory ends the sessions of an engine when the
    /// running plan changes, so the page shows the version that runs now.
    pub(crate) fn resume_window(
        &self,
        read: CoreRead,
        actor: ActingSession,
        sub: u32,
        requested: crate::protocol::Positions,
        held: Option<&[[u8; 32]]>,
    ) -> HostResult<crate::protocol::FrameMessage> {
        diagnostics::report_withheld(|| self.resume_delivery(read, actor, sub, requested, held))
    }

    fn resume_delivery(
        &self,
        read: CoreRead,
        actor: ActingSession,
        sub: u32,
        requested: crate::protocol::Positions,
        held: Option<&[[u8; 32]]>,
    ) -> HostResult<crate::protocol::FrameMessage> {
        let host = &self.bindings;
        let peer = host
            .peers
            .get(&actor.id)
            .filter(|peer| peer.actor == actor && host.roots.can_read(actor))
            .ok_or("Unknown session")?;
        let current = peer.demand.get(&sub).ok_or("Unknown subscription")?;
        let subscription = current.subscription.clone();
        // The changes are those of the version that runs now. A page of an
        // earlier version shows other views of the rows.
        if held.is_some_and(|plans| !plans.contains(&subscription.plan.0)) {
            return Err("The page holds another version of the pattern".into());
        }
        let verified = host.assets.entries[&subscription.plan].installed.verified();
        let plan = verified.executable();
        let mut policy = host.policy(
            subscription.instance.as_slice().try_into()?,
            plan,
            read.labels,
            actor,
            policy_time(read.sequencer)?,
            host.roots.limit(actor).as_ref(),
        )?;
        let installation = &host.installations[&policy.instance];
        let mut demand = Demand::new(
            &host.assets,
            plan,
            subscription.clone(),
            &policy,
            installation.selection.directory.is_some(),
            host.roots.abilities(actor),
        )?;
        // A retained position cannot distinguish an input hold from a
        // finished window after an earlier withdrawal. A diff cannot erase
        // that window. Send the fresh checked baseline in either case.
        if !demand.holds.is_empty() {
            return Err("Input holds require a fresh baseline".into());
        }
        // These inputs have no historical representation in the row log. Whether
        // an instance input is set does not decide this, because a reconnecting
        // reader sees the difference and may have no access to the input.
        if collaborative::enabled(plan)
            || provider::declares_instances(plan)
            || demand.reads_members
            || plan.reads_membership()
            || demand.project_children
            || demand.opens_parts
            || demand.join_responses
            || !host.installations[&policy.instance].members.is_empty()
            || plan.inputs.values().any(|i| i.wish.is_some())
            || !plan.interface.field_scopes.is_empty()
            || !current.controls.is_empty()
            // The old rows would be read with the people of today, so nothing
            // would tell the page to drop what its reader may not read any more.
            || crate::directory::application::inputs::uses_roles(plan)
        {
            return Err("Subscription requires a fresh baseline".into());
        }
        let relations = retained_relations(plan, &policy, &demand);
        let old = retained_image(&read, requested, policy.partition, plan, &relations)?;
        // The projection reads the values that are bound to the inputs now.
        if installation.rebound > Some(old.sequenced().positions().batch) {
            return Err("An input was bound again since the retained position".into());
        }
        // The old image is evaluated at the current time, which hides the end
        // of a period since the page received its last update.
        let now = i64::try_from(policy.time)?;
        let since = || {
            let held = old.sequenced().positions();
            held_since(read.store(), held, policy.partition)
        };
        let end = |time| demand.period_end(plan, time);
        if end(policy.time).0.is_some() && since()?.is_none_or(|time| end(time).passed(now)) {
            return Err("A period ended since the retained position".into());
        }
        let read_old = Read {
            roots: &host.roots,
            sites: &host.sites,
            assets: &host.assets,
            host,
            root: old.sequenced(),
            actor,
            session: &peer.session,
            labels: read.labels,
            policy: &policy,
            identity: host.identity.as_ref().ok_or("Missing identity")?,
            revisions: &host.revisions,
            reshaped: &host.reshaped,
            store: read.store(),
        };
        // An evaluation at the current time also hides the rows that expired
        // since then.
        if !demand.remote.is_empty() && read_old.lost_row(plan, &relations, since)? {
            return Err("A row expired since the retained position".into());
        }
        // It also hides, on both sides, what the reader may no longer read.
        let calls = demand.calls.values().flatten().copied().collect();
        let release = Release {
            plan: &verified,
            policy: &policy,
            session: &peer.session,
        };
        if let Some(states) = host.call_states(release, actor, read.labels, &calls)? {
            // The positions do not say which limits an earlier session had. What
            // this session may not know of must not decide the answer.
            let same_session = held.is_none();
            if !same_session && host.roots.has_read_grant(actor) {
                return Err("The page can hold states of calls outside a limit".into());
            }
            let reader = host.reader(actor.principal, policy.instance);
            for state in world::rows(old.sequenced(), plan, reader, calls)? {
                if !states.returns(&state.row, same_session)? {
                    return Err("The page can hold another state of a call".into());
                }
            }
        }
        let (views, applied, mounts) = read_old.project_at(
            &verified,
            &mut demand,
            &mut Worlds::default(),
            ProjectionMode::Historical,
        )?;
        mounts::Places::deliver(mounts, &mut policy);
        let inputs = policy.inputs.clone();
        let mut rows = host.reader_rows(
            old.sequenced(),
            Release {
                plan: &verified,
                policy: &policy,
                session: &peer.session,
            },
            actor,
            read.labels,
            &demand.relations,
        )?;
        rows.extend(demand.prediction_rows(
            Release {
                plan: &verified,
                policy: &policy,
                session: &peer.session,
            },
            old.sequenced(),
            &host.viewer(actor, policy.instance, columns::Source::Store(read.store())),
            read.labels,
            &views,
        )?);
        host.bind_slots(&mut policy, &demand, &applied, &rows)?;
        let support = demand.support(
            old.sequenced(),
            plan,
            host.reader(actor.principal, policy.instance),
            host.knows(actor, &peer.session, &policy, read.labels)?,
            &rows,
        )?;
        let mut classes = table(read.labels, &policy, &rows)?;
        classes.extend(table(read.labels, &policy, &support)?);
        // Positions carry no record of the old reads-for delegation. Only
        // another user's identity can change exposure under redact_for_viewer.
        let depends_on_reader = |atom: &Atom| matches!(atom, Atom::User(id) | Atom::DisplayableToUser(id) if id != &peer.session.principal);
        let resume_classes = |classes: BTreeMap<u32, Label>| -> HostResult<Vec<_>> {
            if held.is_some()
                && classes.values().any(|label| {
                    label
                        .confidentiality
                        .iter()
                        .flatten()
                        .any(depends_on_reader)
                        || label.integrity.iter().any(|atom| {
                            matches!(
                                atom,
                                IntegrityAtom::PolicyCertified {
                                    enforcer: Some(enforcer),
                                    ..
                                } if depends_on_reader(enforcer)
                            )
                        })
                })
            {
                return Err("Label exposure requires a fresh baseline".into());
            }
            Ok(classes.into_iter().collect())
        };
        let classes = resume_classes(classes)?;
        let reader = take_reader(&mut policy);
        let baseline = client::First {
            policy: policy.clone(),
            session: peer.session.clone(),
            subscription,
            request_id: 1,
            sequence: 1,
            space_position: requested.space,
            user_position: requested.user,
            rows,
            plans: vec![],
        };
        let release = Release {
            plan: &verified,
            session: &peer.session,
            policy: &policy,
        };
        let first = checked(with_release_reader(reader.clone(), || {
            release.first_views(&baseline, &support, &classes, None, views)
        }))?;
        let mut prior = Recipient::new(peer.session.clone());
        checked(prior.admit(&first))?;
        let next_views = peer.recipient.views(sub).ok_or("Missing current window")?;
        let changes = views::diff(first.views(), next_views);
        let mut projections = views::Frames::new();
        if !changes.is_empty() {
            projections.insert(sub, changes);
        }
        policy.inputs = inputs;
        let root = host.root.as_ref().ok_or("Missing current image")?;
        let release = Release {
            plan: &verified,
            policy: &policy,
            session: &peer.session,
        };
        let mut rows = with_release_reader(reader.clone(), || {
            host.reader_rows(root, release, actor, read.labels, &current.relations)
        })?;
        rows.extend(with_release_reader(reader.clone(), || {
            current.prediction_rows(
                Release {
                    plan: &verified,
                    policy: &policy,
                    session: &peer.session,
                },
                root,
                &host.viewer(actor, policy.instance, columns::Source::Store(read.store())),
                read.labels,
                next_views,
            )
        })?);
        let mut remaining = baseline
            .rows
            .iter()
            .chain(&support)
            .map(|row| (row.row.id, row))
            .collect::<BTreeMap<_, _>>();
        let mut edits = Vec::new();
        for (row, supporting) in rows
            .iter()
            .map(|r| (r, false))
            .chain(peer.recipient.support(sub).map(|r| (r, true)))
        {
            if remaining
                .remove(&row.row.id)
                .is_none_or(|old| old.row != row.row)
            {
                let value = Box::new(row.clone());
                edits.push(if supporting {
                    client::RowEdit::PutSupport(value)
                } else {
                    client::RowEdit::Put(value)
                });
            }
        }
        for row in remaining.into_values() {
            edits.push(client::RowEdit::Remove {
                relation: row.relation,
                id: row.row.id,
            });
        }
        let shown = peer.recipient.policy(sub).ok_or("Missing current policy")?;
        policy.mounts = shown.mounts.clone();
        policy.undrawn = shown.undrawn.clone();
        policy.removed = shown.removed.clone();
        host.bind_slots(&mut policy, current, &current.applied, &rows)?;
        let release = Release {
            plan: &verified,
            session: &peer.session,
            policy: &policy,
        };
        let head = read.sequencer.durable();
        let frame = client::Frame {
            sequence: 1,
            deltas: vec![client::ConfirmedDelta {
                session: vec![],
                subscription: sub,
                request_id: None,
                window: None,
                policy: Some(policy.clone()),
                space_position: head.space_position,
                user_position: Some(
                    *head
                        .partition_positions
                        .get(&policy.partition)
                        .unwrap_or(&0),
                ),
                edits,
            }],
            plans: vec![],
            settlements: vec![],
        };
        let mut classes = table(read.labels, &policy, &rows)?;
        for row in peer.recipient.support(sub) {
            classes.extend(table(read.labels, &policy, std::slice::from_ref(row))?);
        }
        let classes = resume_classes(classes)?;
        let delivery = checked(with_release_reader(reader.clone(), || {
            CheckedFrame::check_views(
                &frame,
                &classes,
                &prior,
                &[(sub, release)].into(),
                projections,
            )
        }))?;
        let bytes = view_encoding(&host.roots, peer)
            .frame(
                &delivery,
                &BrowserBindings::delivery_labels(&host.roots, &host.assets, peer, reader)?,
            )
            .ok_or("Invalid resume frame")?;
        let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes)? else {
            return Err("Expected resume frame".into());
        };
        Ok(frame)
    }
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
