//! Projects only the selected application and provider windows. Captured
//! collections stay in the authenticated host world, including their order,
//! membership labels and per-user columns.

use super::{compose::ProjectionFor, *};
use crate::exec_core::part_state;
use crate::{
    exec_core::{Handles, composition::Frame, mounts, wished_handles},
    http::{PlanAssets, root_view},
    protocol::Choice,
};
use commonfabric_core_exec::{
    Datum,
    client::{BrowserSubscription, projected, views},
    eval::Evaluator,
};
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_kernel::{Clearance, Label};
use commonfabric_core_store::events::PrincipalId;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Windows {
    branch: Option<u64>,
    classes: Option<LabelStore>,
    /// The stored pattern references of each instance on the page.
    origins: BTreeMap<[u8; 32], pattern::Origins>,
    patterns: pattern::Patterns,
    /// The position in the space at which the page is read.
    pub position: u64,
    assets: BTreeMap<PlanHash, std::sync::Arc<PlanAssets>>,
    pub places: mounts::Places,
    /// Whether the server draws the sub-patterns of the page.
    pub draws_parts: bool,
    pub reads_membership: bool,
    pub plans: BTreeMap<PlanHash, Vec<u8>>,
    pub dependencies: std::collections::BTreeSet<[u8; 32]>,
    /// What the root of the space declares, by the name of the export.
    offers: BTreeMap<Text, Offer>,
    /// What the parts have read of that root.
    root: root::Readings,
    pub expiry: ProviderExpiry,
    time: u64,
    pub providers: BTreeMap<[u8; 32], PlanHash>,
}

impl Windows {
    pub(super) fn new(installed: &InstancePlan, time: u64) -> Self {
        let branch = installed.branch.as_ref().map(|(view, _)| view.branch_id);
        Self {
            time,
            branch,
            patterns: pattern::Patterns::on(branch),
            ..Default::default()
        }
    }

    pub(super) fn add_origins(&mut self, id: [u8; 32], origins: pattern::Origins) {
        self.origins.insert(id, origins);
    }

    pub(super) fn assets(
        &mut self,
        live: &Live,
        hash: PlanHash,
    ) -> Option<std::sync::Arc<PlanAssets>> {
        if let Some(assets) = self.assets.get(&hash) {
            return Some(assets.clone());
        }
        let assets = live.application.assets(live.core.store(), hash).ok()?;
        for key in assets.entries.keys() {
            self.assets.insert(*key, assets.clone());
        }
        Some(assets)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn collect(
        &mut self,
        live: &Live,
        peer: &Peer,
        eval: &Evaluator,
        request: &BrowserSubscription,
        display: &Clearance,
        image: &views::Image,
        labels: &mut LabelDictionary,
        roster: &mounts::Roster,
    ) -> Option<views::PartAddresses> {
        self.places.names_parts = peer.verified.failed_parts;
        let mut host = DirectoryWindows {
            live,
            peer,
            windows: self,
        };
        mounts::collect(&mut host, eval, request, display, image, labels, roster)
    }
}
struct DirectoryWindows<'a> {
    live: &'a Live,
    peer: &'a Peer,
    windows: &'a mut Windows,
}

impl DirectoryWindows<'_> {
    /// Supplies what the root of the space exports to the wishes of a part, if the
    /// viewer may read the space. An optional wish that the root does not declare
    /// reads as absent.
    fn look_up_in_space(
        &mut self,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        let (live, peer) = (self.live, self.peer);
        let readable = peer.read_access(live).is_some_and(|role| role.can_read());
        if self.windows.branch.is_some() || !readable {
            return Some(());
        }
        let core = &live.core;
        for &id in open {
            let input = &part.inputs[&id];
            let wish = input.wish.as_ref()?;
            if wish.source != WishSource::Space
                || !matches!(part.types[input.ty.0 as usize], TypeDef::Optional { .. })
            {
                continue;
            }
            let offer = match self.windows.offers.get(&wish.name) {
                Some(&offer) => offer,
                None => {
                    let mut reader = live.reader.borrow_mut();
                    let offer = Offer::read(&mut reader, live, None, &wish.name)?;
                    self.windows.offers.insert(wish.name.clone(), offer);
                    offer
                }
            };
            match offer {
                Offer::NoRoot => world.wishes.no_root(core.space_id()),
                Offer::Missing(root) => {
                    self.windows.dependencies.insert(*root.as_bytes());
                    world.wishes.no_export(part.hash(), id);
                }
                Offer::Other => {}
            }
        }
        let names = root::names(part.hash(), part, open.iter().copied(), world);
        let windows = &mut *self.windows;
        let limit = peer.limit(live);
        live.read_exports(
            peer,
            names,
            None,
            world,
            labels,
            &windows.root,
            limit.as_ref(),
        )
        .track(&mut windows.dependencies, &mut windows.expiry);
        Some(())
    }
}

impl mounts::Source for DirectoryWindows<'_> {
    fn restore_part_text(
        &mut self,
        world: &mut commonfabric_core_exec::World,
        plan: &ExecutablePlan,
        field: commonfabric_core_store::sequencer::text::Field,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Option<()> {
        let store = self.live.core.store();
        let classes = &mut self.windows.classes;
        store
            .read_accounted(|snapshot| {
                if classes.is_none() {
                    *classes = Some(LabelStore::load(snapshot).map_err(|_| {
                        commonfabric_core_store::binding::Error::Format("Missing text labels")
                    })?);
                }
                // A view needs the version and current offsets. A handler
                // that names an older version loads its edits on demand.
                crate::exec_core::collaborative::restore_field(
                    world,
                    plan,
                    classes.as_ref().unwrap(),
                    snapshot,
                    field,
                    labels,
                    &mut None,
                    false,
                )
            })
            .ok()
    }

    fn reader(&self) -> Option<PrincipalId> {
        Some(self.peer.session.principal)
    }

    fn field(
        &mut self,
        at: &part_state::Address,
        scope: Scope,
        field: &FieldUse,
    ) -> Option<Option<(commonfabric_core_store::schema::Value, FactoredLabel)>> {
        let store = self.live.core.store();
        let value = if scope == Scope::PerSession {
            let key = at.tab(self.live.core.space_id(), field);
            self.peer
                .columns
                .lock()
                .expect("session columns")
                .get(&key)
                .cloned()
        } else {
            store
                .read_accounted(|s| at.read(s, self.peer.session.principal, scope, field))
                .ok()?
        };
        let Some(value) = value else {
            return Some(None);
        };
        if self.windows.classes.is_none() {
            self.windows.classes = Some(
                store
                    .read_accounted(|s| Ok(LabelStore::load(s)))
                    .ok()?
                    .ok()?,
            );
        }
        let classes = self.windows.classes.as_ref()?;
        classes.label(value.label)?;
        Some(Some((
            value.value,
            classes.class_shape(value.label)?.clone(),
        )))
    }

    fn opens_parts(&self) -> bool {
        self.peer.verified.parts
    }

    fn draws_applications(&self) -> bool {
        self.windows.draws_parts
    }

    fn session_lock(&mut self, id: [u8; 32]) -> Option<commonfabric_core_compiler::PlanLock> {
        let installed = self
            .live
            .instance_plan(self.peer, id, self.windows.branch)?;
        let Some(bytes) = installed.lock.as_deref() else {
            return crate::exec_core::install::installed_lock(
                self.live.core.store(),
                installed.hash,
            )
            .ok()?;
        };
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(bytes).ok()?).ok()
    }

    fn choice(&self, subscription: u32) -> Choice {
        self.peer.verified.choice(subscription)
    }

    fn part(&mut self, id: Id) -> Option<String> {
        self.live.part_address(self.peer, id)
    }

    fn watchers(&mut self, id: Id) -> Option<Label> {
        self.windows.reads_membership = true;
        self.live
            .part_watchers(self.peer, id, &mut self.windows.dependencies)
    }

    fn assets(&mut self, hash: PlanHash) -> Option<Arc<PlanAssets>> {
        self.windows.assets(self.live, hash)
    }

    fn member(
        &mut self,
        id: Id,
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<mounts::Member> {
        let (live, peer) = (self.live, self.peer);
        // The instance's row decides which plan it runs. The set at hand can
        // hold that plan only as a sub-pattern of this page.
        let mut installed =
            live.instance_with_asset(peer, *id.as_bytes(), self.windows.branch, |hash| {
                self.windows.assets.get(&hash)?.entries.get(&hash)
            })?;
        let hash = installed.hash;
        let assets = self.windows.assets(live, hash)?;
        let asset = assets.entries.get(&hash)?;
        installed.ui = Some(Ui::load(
            live.core.store(),
            &installed.plan,
            hash,
            *id.as_bytes(),
        )?);
        let mut execution = live.execution();
        execution.member_asset = Some(asset);
        execution.capture = Some(Capture::Member);
        // Its values are those of its own page, whichever page draws it.
        let trail = trail.restart(*id.as_bytes());
        let projection = {
            let limit = peer.limit(live);
            execution.composed(
                peer,
                &installed,
                labels,
                &trail,
                ProjectionFor::View(limit.as_ref()),
            )?
        };
        self.windows.dependencies.extend(projection.dependencies);
        self.windows.expiry.include(projection.provider_expiry);
        self.windows.add_origins(*id.as_bytes(), projection.origins);

        *labels = projection.labels;
        Some(mounts::Member {
            hash,
            world: projection.world,
            context: None,
        })
    }

    fn program(&mut self, id: [u8; 32], number: SubPlanUseId) -> Option<Arc<Program>> {
        let origins = self.windows.origins.get(&id);
        if let Some(origin) = origins.and_then(|o| o.get(number)) {
            // The page is read again when one of these changes, also while the
            // reference cannot be used.
            self.windows.dependencies.extend(origin.instances());
            let program = self.windows.patterns.find(self.live, self.peer, origin)?;
            // The store has no plan that was saved on a branch only.
            for (hash, assets) in program.plans() {
                let known = self.windows.assets.entry(hash);
                known.or_insert_with(|| assets.clone());
            }
            return Some(program);
        }
        self.windows.dependencies.insert(id);
        let source = self
            .live
            .instance_plan(self.peer, id, self.windows.branch)?;
        Some(Program::load(self.live, &source)?.part(number)?.into())
    }

    fn look_up(
        &mut self,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        instances: &Handles,
        page: &Evaluator,
        world: &mut World,
        labels: &mut LabelDictionary,
        trail: &Trail,
    ) -> Option<()> {
        let (live, peer) = (self.live, self.peer);
        let actor = peer.session.principal;
        let session = BrowserSession {
            principal: did(&actor.0),
            id: peer.id.to_vec(),
        };
        world.wishes.reset(live.core.space_id());
        let homes = &live.application.homes;
        let home = homes.attach(actor, Some(&peer.verified), part, &[], world);
        let mut wishes = open.iter().filter_map(|id| part.inputs[id].wish.as_ref());
        if wishes.any(|wish| wish.source == WishSource::Home) {
            let people = std::iter::once(actor).chain(home.person);
            self.windows.dependencies.extend(people.map(|id| id.0));
        }
        let expiry = home.expiry(part, |id| open.contains(id), self.windows.time);
        self.windows.expiry.include(expiry);
        self.look_up_in_space(part, open, world, labels)?;
        let supplied = home
            .bind_selected(part, world, page.session, page.identity, labels, Some(open))
            .ok()?;
        let mut handles = instances.clone();
        {
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let eval = Evaluator::new(
                part,
                world,
                page.session,
                page.identity,
                &bindings,
                &authority,
            );
            let selected = |id: &InputId| open.contains(id);
            wished_handles(&eval, &supplied, labels, selected, &mut handles).ok()?;
        }
        // A branch has no projections of other instances.
        if handles.is_empty() || self.windows.branch.is_some() {
            return Some(());
        }
        let mut frame = Frame::directory(
            part.hash(),
            world.issue_instance?,
            session,
            page.session.clone(),
            std::mem::take(world),
            self.windows.position,
        );
        let projected = live.project_wished(
            peer,
            &mut frame,
            part,
            handles,
            labels,
            &mut self.windows.dependencies,
            // A part can show the page that it is on.
            &trail.detached(),
        );
        *world = frame.world;
        self.windows.expiry.include(projected?);
        Some(())
    }

    fn observe(&mut self, id: [u8; 32]) {
        self.windows.dependencies.insert(id);
    }

    fn expires(&mut self, plan: &ExecutablePlan, view: ViewId) {
        let expiry = ProviderExpiry::shown(plan, view, self.windows.time);
        self.windows.expiry.include(expiry);
    }

    fn membership(&mut self) {
        self.windows.reads_membership = true;
    }
    fn release(&mut self, plan: &ExecutablePlan, image: &mut views::Image) {
        self.live
            .release_links(self.peer, plan, image, &mut self.windows.dependencies);
    }
    fn deliver(
        &mut self,
        assets: &PlanAssets,
        instance: Id,
        hash: PlanHash,
        member: bool,
    ) -> Option<()> {
        if member {
            self.windows.providers.insert(*instance.as_bytes(), hash);
        }
        for h in assets.delivery_hashes([hash]).ok()? {
            let asset = &assets.entries[&h];
            if let std::collections::btree_map::Entry::Vacant(entry) = self.windows.plans.entry(h) {
                entry.insert(encode_executable(asset.installed.verified().executable()).ok()?);
            }
        }

        Some(())
    }
    fn places(&mut self) -> &mut mounts::Places {
        &mut self.windows.places
    }
    fn list_reasons(&self) -> bool {
        self.peer.verified.list_reason
    }
}

/// Rebuilds only bindings of a currently mounted control under the viewer's display ceiling.
pub(in crate::directory) struct Action {
    pub contract: commonfabric_core_ir::plan::UiContract,
    /// The whole text of the control, or the name of its action.
    pub words: Option<String>,
    pub disclosed: BTreeMap<String, String>,
    pub acts: Vec<commonfabric_core_kernel::trusted::interaction::Act>,
    pub bindings: BTreeMap<String, (Vec<u8>, Vec<u8>)>,
    pub inputs: BTreeMap<u32, String>,
    /// Optional numeric fields supplied by a pointer press.
    pub fractions: BTreeSet<u32>,
    pub input_wrappers: BTreeMap<u32, u32>,
    pub captures: BTreeMap<u32, Datum>,
    pub positions: Positions,
}

pub(super) enum Review<'a> {
    Fresh(&'a mut LabelDictionary),
    Shared(PlanHash, &'a mut Projection),
}

// The wire slot is the ordinal of the containing list window. Region
// templates inherit their parent's slot and the subscription root uses zero.
fn review_slot(plan: &ExecutablePlan, root: ViewId, target: TemplateId) -> Option<views::Slot> {
    review_path(plan, root, target).map(|p| p.0)
}

/// A signed delivery selects its subscription root, including for a child
/// template under a list. Only a separate challenge can search other roots.
fn review_roots(plan: &ExecutablePlan, delivered: Option<ViewId>) -> impl Iterator<Item = ViewId> {
    root_view(plan)
        .into_iter()
        .chain(plan.interface.presentations.keys().copied())
        .filter(move |view| delivered.is_none_or(|id| id == *view))
}

/// Returns the unique window and all views that can select its template.
pub(crate) fn review_path(
    plan: &ExecutablePlan,
    root: ViewId,
    target: TemplateId,
) -> Option<(views::Slot, std::collections::BTreeSet<ViewId>)> {
    let mut work = vec![(
        plan.views.get(&root)?.template?,
        0,
        std::collections::BTreeSet::from([root]),
    )];
    let mut paths = BTreeMap::new();
    let mut found = None;
    while let Some((id, slot, mut path)) = work.pop() {
        let template = plan.templates.get(&id)?;
        path.insert(template.view);
        // A shared list can inherit additional selectors after its first
        // visit. Propagate each new dependency through its descendants.
        let selectors = paths
            .entry((id, slot))
            .or_insert_with(std::collections::BTreeSet::new);
        if path.is_subset(selectors) {
            continue;
        }
        selectors.extend(path);
        if id == target {
            if found.is_some_and(|other| other != slot) {
                return None;
            }
            found = Some(slot);
            continue;
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => nodes.extend(children),
                TemplateNode::List { window, item, .. } => work.push((
                    *item,
                    views::window_id(plan, window).ok()?,
                    selectors.clone(),
                )),
                TemplateNode::Region { arms, default, .. } => work.extend(
                    arms.values()
                        .chain(default)
                        .map(|id| (*id, slot, selectors.clone())),
                ),
                _ => {}
            }
        }
    }
    let slot = found?;
    Some((
        (plan.templates[&target].view, slot),
        paths.remove(&(target, slot))?,
    ))
}

impl Live {
    pub(in crate::directory) fn named_review_target(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        installed: &InstancePlan,
        handler: HandlerId,
    ) -> Option<Option<(commonfabric_core_exec::RowKey, UiContract)>> {
        // A named export can be reviewed before its first subscription.
        // Resolve the storage key without reading the user's other rows.
        let plan = &installed.plan;
        // Reference actions need a review of the actual event and destination.
        if plan.interface.trusted_actions.contains_key(&handler) {
            return None;
        }
        if plan.field_actions(handler).next().is_none() {
            return Some(None);
        }
        let actor = peer.session.principal;
        let ui = Ui::load(self.core.store(), plan, installed.hash, instance)?;
        let mut policy = BrowserPolicy {
            instance,
            ..Default::default()
        };
        if ui.configured() {
            ui.bind_columns(plan, &mut policy)?;
        } else {
            bind_inputs(
                plan,
                installed.lock.as_deref(),
                &mut policy,
                &Default::default(),
                &mut Vec::new(),
                &LabelDictionary::new().public(),
            )?;
        }
        let target = commonfabric_core_exec::cfc::ReviewTarget::resolve(plan, handler, |input| {
            policy.inputs.get(&input).cloned()
        })
        .ok()?;
        Some(target.map(|(relation, contract)| {
            let scope = plan.relations[&relation].scope;
            // Session singletons use the browser image key even on a
            // configured mount. They never have a stored owner row.
            let row = if ui.configured() && scope != Scope::PerSession {
                let id = crate::exec_core::state_id(
                    &self.application.identity,
                    plan.header.lineage,
                    instance,
                    relation,
                    (scope == Scope::PerUser).then_some(actor),
                );
                commonfabric_core_exec::RowKey {
                    relation,
                    id: Id::from_bytes(id),
                }
            } else {
                let partition = match scope {
                    Scope::PerSpace => 0,
                    Scope::PerUser | Scope::PerSession => crate::exec_core::partition(actor),
                };
                client::session_key(instance, relation, partition)
            };
            (row, contract)
        }))
    }

    pub(in crate::directory) fn template_action(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        handler: HandlerId,
        action: &commonfabric_core_abi::space::TemplateReview,
        dictionary: &mut LabelDictionary,
    ) -> Option<Action> {
        self.review_action(
            peer,
            instance,
            handler,
            action,
            None,
            Review::Fresh(dictionary),
        )
    }

    /// Reconstructs a refused disclosure for audit only. It cannot authorize an event.
    pub(super) fn original_action(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        handler: HandlerId,
        action: &commonfabric_core_abi::space::TemplateReview,
        delivered: Option<ViewId>,
        installed: &InstancePlan,
    ) -> Option<Action> {
        let mut execution = self.execution();
        execution.render_positions = Some(action.positions);
        let labels = &mut LabelDictionary::new();
        let mut original = {
            let (trail, limit) = (Trail::new(instance), peer.limit(self));
            execution.composed(
                peer,
                installed,
                labels,
                &trail,
                ProjectionFor::View(limit.as_ref()),
            )?
        };
        self.review_action(
            peer,
            instance,
            handler,
            action,
            delivered,
            Review::Shared(installed.hash, &mut original),
        )
    }

    pub(super) fn review_action(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        handler: HandlerId,
        action: &commonfabric_core_abi::space::TemplateReview,
        delivered: Option<ViewId>,
        source: Review<'_>,
    ) -> Option<Action> {
        let mut installed = self.instance_plan(peer, instance, None)?;
        let plan = &installed.plan;
        let id = template_id(plan, action)?;
        installed.ui = Some(Ui::load(self.core.store(), plan, installed.hash, instance)?);
        let mut fresh;
        let (projection, dictionary) = match source {
            Review::Fresh(dictionary) => {
                let trail = Trail::new(instance);
                fresh = self.execution().composed(
                    peer,
                    &installed,
                    dictionary,
                    &trail,
                    ProjectionFor::View(peer.limit(self).as_ref()),
                )?;
                (&mut fresh, Some(dictionary))
            }
            Review::Shared(hash, projection) => {
                if installed.hash != hash || projection.policy.instance != instance {
                    return None;
                }
                (projection, None)
            }
        };
        let action = self.review_window(
            peer,
            instance,
            &installed,
            1,
            delivered,
            id,
            projection,
            |eval, request, display, image, labels, positions| {
                action_for(
                    &self.core, peer, handler, action, instance, eval, request, display, image,
                    labels, positions,
                )
            },
        )?;
        if let Some(dictionary) = dictionary {
            *dictionary = std::mem::take(&mut projection.labels);
        }
        Some(action)
    }

    #[allow(clippy::too_many_arguments)]
    fn review_window<T>(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        installed: &InstancePlan,
        sub_id: u32,
        delivered: Option<ViewId>,
        id: TemplateId,
        projection: &mut Projection,
        read: impl FnOnce(
            &Evaluator,
            &BrowserSubscription,
            Clearance,
            &views::Image,
            &mut LabelDictionary,
            Positions,
        ) -> Option<T>,
    ) -> Option<T> {
        let plan = &installed.plan;
        let assets = self
            .application
            .assets(self.core.store(), installed.hash)
            .ok()?;
        let verified = assets.root(installed.hash)?.installed.verified();
        let (view, selected, controls) = review_roots(plan, delivered).find_map(|view| {
            let (_, selected) = review_path(plan, view, id)?;
            let controls = self.mounted_controls(peer, 0, instance, installed.hash, view)?;
            Some((view, selected, controls))
        })?;
        let request = BrowserSubscription {
            id: sub_id,
            space: self.core.space_id().to_vec(),
            instance: instance.to_vec(),
            plan: installed.hash,
            view,
            params: vec![],
            window: Default::default(),
        };
        let labels = &mut projection.labels;
        let saved = bindings::apply_controls(
            &controls,
            plan,
            &projection.policy,
            &mut projection.world,
            labels,
        )?;
        let (caller, display) = projection
            .policy
            .session(&projection.session, 0, labels)
            .ok()?;
        let bindings = Default::default();
        let authority = Default::default();
        let calls = Default::default();
        let mut eval = Evaluator::new(
            &verified,
            &projection.world,
            &caller,
            &self.application.identity,
            &bindings,
            &authority,
        );
        eval.repeated_calls = Some(&calls);
        let mut members = bindings::collection(
            &projection.classes,
            &selected,
            self,
            peer,
            installed,
            labels,
            &eval,
            &assets,
            projection
                .member_branch
                .as_ref()
                .map(|b| (b, &projection.contextual)),
            projection.historical.as_deref_mut(),
            &mut projection.dependencies,
        )?;
        if !plan.sub_plans.is_empty() {
            let views = selected.iter().map(|id| &plan.views[id]);
            let id = Id::from_bytes(instance);
            if let Some(provider) = &mut members {
                provider.add_arrays(&eval, id, labels, views).ok()?;
            } else {
                members = Some(
                    crate::exec_core::Provider::arrays(&eval, &assets, id, labels, views).ok()?,
                );
            }
        }
        let scoped;
        if let Some(provider) = &members {
            scoped = provider.scope(eval.world);
            eval.world = scoped.as_ref().unwrap_or(eval.world);
            eval.query_bindings = Some(provider);
        }
        let image = projection
            .mounted
            .image(
                self,
                &request,
                &eval,
                &display,
                labels,
                bindings::is_directory(installed),
                Some(&selected),
            )?
            .ok()?;
        let result = read(
            &eval,
            &request,
            display,
            &image,
            labels,
            projection.positions,
        )?;
        bindings::restore_controls(saved, &projection.policy, &mut projection.world)?;
        Some(result)
    }
}

/// The view and execution inputs of the handler at an application site.
pub(super) struct Application {
    pub parent: (Arc<PlanAsset>, bool),
    pub state: part_state::Rows,
    pub page: PlanHash,
    pub plan: Arc<PlanAsset>,
    pub projection: Projection,
    pub action: Option<Action>,
}

impl Live {
    /// Rebuilds the selected applications from this person's page. The handler
    /// gets precisely the world in which the innermost control was drawn.
    pub(super) fn applied_action(
        &self,
        peer: &Peer,
        message: &crate::protocol::EventMessage,
        positions: Option<Positions>,
    ) -> Option<Application> {
        use crate::directory::gesture;
        use commonfabric_core_abi::collaborative::{EDIT, Submission};
        use commonfabric_core_exec::render::event_binding;
        let (sub_id, at, node) = if message.handler == EDIT {
            let editor = Submission::decode(&message.arguments)?.editor;
            let at = editor.at?;
            if message.plan != Some(at.plan)
                || message.space != at.space
                || message.instance != at.instance
            {
                return None;
            }
            (editor.sub_id, at, None)
        } else {
            let control = super::super::engine::applied_control(message)?;
            (control.sub_id, control.at, Some(control.node))
        };
        let first = at.path.first()?;
        let mut page = self.instance_plan(peer, at.instance, None)?;
        page.ui = Some(Ui::load(
            self.core.store(),
            &page.plan,
            page.hash,
            at.instance,
        )?);
        let challenge = gesture::challenge(peer, message);
        let delivered = challenge.as_ref().and_then(|(_, view)| *view);
        let mut execution = self.execution();
        execution.render_positions = positions;
        let mut projection = execution.composed(
            peer,
            &page,
            &mut LabelDictionary::new(),
            &Trail::new(at.instance),
            ProjectionFor::View(peer.limit(self).as_ref()),
        )?;
        let mut windows = Windows::new(&page, projection.policy.time);
        windows.position = projection.positions.space;
        windows.add_origins(at.instance, std::mem::take(&mut projection.origins));
        windows.assets(self, page.hash)?;
        let mut source = DirectoryWindows {
            live: self,
            peer,
            windows: &mut windows,
        };
        let members = projection.mount_members.take();
        let mut policy = projection.policy.clone();
        let session = projection.session.clone();
        let with_members = |labels: &LabelDictionary| {
            let mut policy = policy.clone();
            if policy.space_members.is_empty() {
                policy.space_members = members
                    .as_ref()?
                    .snapshot()?
                    .into_iter()
                    .map(Into::into)
                    .collect();
            }
            Some(policy.session(&session, 0, labels).ok()?.0)
        };
        let (part, action) = self.review_window(
            peer,
            at.instance,
            &page,
            sub_id,
            delivered,
            TemplateId(first.template),
            &mut projection,
            |eval, request, display, image, labels, positions| {
                let part = mounts::review_path(
                    &mut source,
                    eval,
                    request,
                    &display,
                    image,
                    labels,
                    &mounts::Roster::new(&with_members),
                    &at.path,
                )?;
                let plan = part.plan.verified();
                if plan.hash().0 != at.plan {
                    return None;
                }
                // The editor names a hole in this part. Its input is
                // checked against the text editors of the resolved plan.
                let Some(node) = node else {
                    return Some((part, None));
                };
                let template = plan.templates.get(&TemplateId(at.template))?;
                let (_, binding) = event_binding(&template.root, &mut (node as usize))?;
                let (bindings, authority) = Default::default();
                let eval = Evaluator::new(
                    &plan,
                    &part.world,
                    &part.session,
                    eval.identity,
                    &bindings,
                    &authority,
                );
                let handler = HandlerId(message.handler);
                if !plan.handlers.get(&handler)?.bound {
                    return None;
                }
                let action = match binding.target {
                    EventBindingTarget::Reviewed {
                        handler: writer,
                        node,
                        ..
                    } if writer == handler => {
                        let (action, _) = challenge?;
                        if node != action.action_node
                            || template_hash(template).ok()? != action.template_hash
                        {
                            return None;
                        }
                        let root = at.path.last()?.row;
                        if template.view != part.request.view && at.row != Some(action.owning_row) {
                            return None;
                        }
                        Some(action_for(
                            &self.core,
                            peer,
                            handler,
                            &action,
                            root,
                            &eval,
                            &part.request,
                            display,
                            &part.image,
                            labels,
                            positions,
                        )?)
                    }
                    EventBindingTarget::Handler { handler: writer } if writer == handler => {
                        projected::control_row(
                            &eval,
                            &part.request,
                            display,
                            &part.image,
                            labels,
                            TemplateId(at.template),
                            at.row,
                        )
                        .ok()?;
                        None
                    }
                    _ => return None,
                };
                Some((part, action))
            },
        )?;
        if part.plan.reads_space_members() && policy.space_members.is_empty() {
            policy.space_members = members
                .as_ref()?
                .snapshot()?
                .into_iter()
                .map(Into::into)
                .collect();
        }
        projection.world = part.world;
        policy.inputs.clear();
        policy.bindings.clear();
        policy.floors.clear();
        projection.policy = policy;
        projection.seeks.clear();
        projection.home_inputs = part.inputs;
        projection.external_fields.clear();
        projection.borrowed.clear();
        let parent = (page.plan, projection.configured);
        projection.configured = false;
        Some(Application {
            parent,
            state: part.state,
            page: page.hash,
            plan: part.plan,
            projection,
            action,
        })
    }
}

fn template_id(
    plan: &ExecutablePlan,
    action: &commonfabric_core_abi::space::TemplateReview,
) -> Option<TemplateId> {
    let mut candidates = plan
        .templates
        .iter()
        .filter(|(_, t)| template_hash(t).ok() == Some(action.template_hash));
    let (&id, _) = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    Some(id)
}

#[allow(clippy::too_many_arguments)]
fn action_for(
    core: &SpaceInstance,
    peer: &Peer,
    handler: HandlerId,
    action: &commonfabric_core_abi::space::TemplateReview,
    root: [u8; 32],
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    positions: Positions,
) -> Option<Action> {
    let plan = eval.plan();
    let id = template_id(plan, action)?;
    let template = &plan.templates[&id];
    let (event, contract) = template.reviewed_action(action.action_node, &plan.constants)?;
    let EventBindingTarget::Reviewed {
        handler: writer,
        discloses,
        ..
    } = &event.target
    else {
        return None;
    };
    if *writer != handler {
        return None;
    }
    if template.view == request.view && root != action.owning_row {
        return None;
    }
    let row = projected::control_row(
        eval,
        request,
        display,
        image,
        labels,
        id,
        Some(action.owning_row),
    )
    .ok()?;
    let mut disclosed = BTreeMap::new();
    let mut bindings = BTreeMap::new();
    let disclosure = if discloses.is_empty() {
        None
    } else {
        let row = row.as_ref()?;
        let output = image.get(&review_slot(plan, request.view, id)?)?;
        let delivered = output.rows.iter().find(|r| r.id == row.id)?;
        Some((row, output, delivered))
    };
    for hole in discloses {
        let (row, output, delivered) = disclosure?;
        let column = template.holes[hole].field;
        let value = row.field(column).ok()?;
        // The browser receives canonical, viewer-specific labels. Bind the
        // field and its containing row and view, including optional wrappers.
        let field = delivered.fields.get(&column.0)?;
        let mut record = commonfabric_core_protocol::wire::Writer::payload();
        for label in [&output.existence, &delivered.label]
            .into_iter()
            .chain(&field.labels)
        {
            commonfabric_core_protocol::payload::evidence::encode(
                &mut record,
                &peer.verified.redact(label.clone()),
            )
            .ok()?;
        }
        let mut provenance = template.view.0.to_le_bytes().to_vec();
        provenance.extend(row.id.as_bytes());
        provenance.extend(column.0.to_le_bytes());
        bindings.insert(hole.0.to_string(), (record.finish(), provenance));
        let shown =
            commonfabric_core_exec::cfc::disclosure_text(plan, template.holes[hole].ty, value)?;
        disclosed.insert(hole.0.to_string(), shown);
    }
    let TypeDef::Row { fields } = &plan.types[event.argument_row_type.0 as usize] else {
        return None;
    };
    let mut inputs = BTreeMap::new();
    let mut fractions = BTreeSet::new();
    let mut input_wrappers = BTreeMap::new();
    let mut captures = BTreeMap::new();
    for (field, argument) in &event.arguments {
        match argument {
            EventArgument::Payload { name } => {
                // CLIENT-67. The same typed component event as the browser
                // can carry one signed scalar inside a detail record.
                let input = fields.get(field)?;
                if let TypeDef::Record { fields: nested } = &plan.types[input.ty.0 as usize] {
                    let (&key, inner) = nested.first_key_value()?;
                    if nested.len() != 1
                        || !matches!(plan.types[inner.ty.0 as usize], TypeDef::String)
                    {
                        return None;
                    }
                    input_wrappers.insert(field.0, key);
                }
                if input.optional
                    && matches!(plan.types[input.ty.0 as usize], TypeDef::Number)
                    && matches!(name.index_key(), b"fractionX" | b"fractionY")
                {
                    fractions.insert(field.0);
                }
                inputs.insert(field.0, String::from_utf16(&name.to_utf16()).ok()?);
            }
            EventArgument::Column { field: column } => {
                captures.insert(field.0, row.as_ref()?.field(*column).ok()?.clone());
            }
            EventArgument::Compute { function } => {
                let value = commonfabric_core_exec::space_instance::captured_principal(
                    plan,
                    *function,
                    row.as_ref()?,
                    labels,
                )?;
                captures.insert(field.0, value);
            }
            EventArgument::Constant { value } => {
                captures.insert(field.0, eval.constant(*value, labels).ok()?);
            }
            _ => return None,
        }
    }
    Some(Action {
        contract,
        words: template.reviewed_words(action.action_node, &plan.constants, &|hole| {
            disclosed.get(&hole.0.to_string()).cloned()
        }),
        acts: commonfabric_core_exec::space_instance::access_acts(
            core.space_id(),
            || core.queue_roles().count(),
            template,
            &disclosed,
        )?,
        disclosed,
        bindings,
        inputs,
        fractions,
        input_wrappers,
        captures,
        positions,
    })
}

#[test]
fn child_captures_keep_only_selected_rows_and_their_labeled_order() {
    use commonfabric_core_exec::{Row, RowKey};
    use mounts::captured_world;
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(super::event::authored(
            commonfabric_core_store::events::PrincipalId([7; 32]),
        ))
        .unwrap();
    let key = |relation, byte| RowKey {
        relation: RelationId(relation),
        id: Id::from_bytes([byte; 32]),
    };
    let mut parent = World::default();
    for row in [key(1, 255), key(2, 0), key(2, 255), key(3, 0)] {
        parent.rows.insert(
            row.clone(),
            Row {
                existence: private.clone(),
                fields: Default::default(),
            },
        );
        parent.row_order.insert(row, (17, private.clone()));
    }
    parent.inputs.insert(InputId(0), (key(1, 255), FieldId(1)));
    for row in [key(1, 1), key(2, 1)] {
        parent.omitted.insert(row, ());
    }
    let mut child = captured_world(&parent, &[RelationId(2)].into());
    assert!(child.omitted.keys().eq([&key(2, 1)]));
    assert_eq!(child.rows.len(), 2);
    assert_eq!(child.row_order.len(), 2);
    for row in [key(2, 0), key(2, 255)] {
        assert_eq!(child.rows[&row], parent.rows[&row]);
        assert_eq!(child.row_order[&row], (17, private.clone()));
    }
    assert!(child.inputs.is_empty());
    child.rows.remove(&key(2, 0));
    assert_eq!(parent.rows.len(), 4);
    let empty = captured_world(&parent, &Default::default());
    assert!(empty.rows.is_empty() && empty.row_order.is_empty() && empty.omitted.is_empty());
}

#[test]
fn reviewed_templates_sharing_a_view_select_their_own_list_windows() {
    use crate::exec_core::fixture::{VIEW, fixture};
    let mut plan = fixture();
    let item = plan.templates[&TemplateId(0)].clone();
    let mut lists = vec![];
    for n in [1, 2] {
        let mut child = item.clone();
        child.view = ViewId(1);
        child.holes.get_mut(&HoleId(0)).unwrap().field = FieldId(n);
        plan.templates.insert(TemplateId(n), child);
        lists.push(TemplateNode::List {
            view: ViewId(1),
            item: TemplateId(n),
            key: ElementIdentity::Untraced,
            window: Window {
                order: vec![],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(n) },
            },
        });
    }
    plan.templates.get_mut(&TemplateId(0)).unwrap().root =
        TemplateNode::Fragment { children: lists };
    assert_eq!(
        review_slot(&plan, VIEW, TemplateId(1)),
        Some((ViewId(1), 2))
    );
    assert_eq!(
        review_slot(&plan, VIEW, TemplateId(2)),
        Some((ViewId(1), 1))
    );
}

#[test]
fn a_signed_review_resolves_only_under_the_delivered_root() {
    use crate::exec_core::fixture::{VIEW, fixture};
    let mut plan = fixture();
    let named = ViewId(7);
    let other = TemplateId(7);
    let mut view = plan.views[&VIEW].clone();
    view.template = Some(other);
    plan.views.insert(named, view);
    let mut template = plan.templates[&TemplateId(0)].clone();
    template.view = named;
    plan.templates.insert(other, template);
    plan.interface
        .presentations
        .insert(named, UiTarget::member("terminal").unwrap());
    let resolves = |delivered, target| {
        review_roots(&plan, delivered).any(|root| review_path(&plan, root, target).is_some())
    };
    assert!(resolves(Some(named), other));
    assert!(resolves(Some(VIEW), TemplateId(0)));
    assert!(!resolves(Some(VIEW), other));
    assert!(!resolves(Some(named), TemplateId(0)));
    assert!(resolves(None, other));
}
