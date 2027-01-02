//! Browser projections over the checked branch image. Only singleton inputs
//! and their references travel as local rows. Collection windows are evaluated
//! at the branch position and released through the browser's sink checks.

use super::*;
pub(super) use crate::exec_core::window::{ReadFailure, view_image};
use crate::{
    exec_core::{
        LinkWindow,
        demand::{passes_storage, shows_members},
        embedded, install,
    },
    protocol::{Dictionaries, ServerMessage, SubscribeMessage},
};
use commonfabric_core_exec::{
    cfc::integrity_floor,
    client::{
        BrowserSubscription, RowEdit, SessionValue, lookups,
        release::{CheckedFrame, Recipient, Release},
        views,
    },
    eval::Evaluator,
    space_instance::PrincipalId,
};
use commonfabric_core_kernel::{FactoredLabel, Label};
use commonfabric_core_store::{instances::ExternalInstance, schema::Value};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, Weak},
};

#[derive(Default)]
pub(in crate::directory) struct Ui {
    pub(super) inputs: Option<Vec<[u32; 3]>>,
    pub(super) edits: std::cell::RefCell<Controls>,
    /// The rows that the values of the tab name which the last event carried.
    pub(super) named: std::cell::RefCell<BTreeMap<FieldUse, BTreeSet<[u8; 32]>>>,
    /// What the last run leaves in the tab of its event (CLIENT-54).
    pub(super) returned: std::cell::RefCell<Option<client::TabChanges>>,
}

impl Ui {
    pub(super) fn load(
        store: &Store,
        plan: &ExecutablePlan,
        hash: PlanHash,
        instance: [u8; 32],
    ) -> Option<Self> {
        Some(
            Self::installed(store, plan, hash, instance)
                .ok()?
                .unwrap_or_default(),
        )
    }

    /// A row subscription only needs controls when the lineage has an installation.
    pub(super) fn installed(
        store: &Store,
        plan: &ExecutablePlan,
        hash: PlanHash,
        instance: [u8; 32],
    ) -> HostResult<Option<Self>> {
        let Some(descriptor) = store.installation(plan.header.lineage)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            inputs: install::ui_inputs(store, &descriptor, plan, hash, instance)?,
            ..Default::default()
        }))
    }

    /// The state of a configured instance whose inputs read these columns.
    pub(super) fn with_inputs(inputs: Vec<[u32; 3]>) -> Self {
        Self {
            inputs: Some(inputs),
            ..Default::default()
        }
    }

    pub(super) fn supplied(&self, classes: &LabelStore, actor: PrincipalId) -> Option<u32> {
        let label = FactoredLabel::try_from(event::authored(actor)).ok()?;
        classes.find_class(&label)
    }

    pub(super) fn configured(&self) -> bool {
        self.inputs.is_some()
    }

    /// Column resolution does not need a materialized viewer or its labels.
    pub(super) fn bind_columns(
        &self,
        plan: &ExecutablePlan,
        policy: &mut BrowserPolicy,
    ) -> Option<()> {
        if let Some(inputs) = &self.inputs {
            for &[input, relation, field] in inputs {
                if plan.inputs.contains_key(&InputId(input)) {
                    let field = FieldUse {
                        relation: RelationId(relation),
                        field: FieldId(field),
                    };
                    if policy
                        .inputs
                        .insert(InputId(input), field.clone())
                        .is_some_and(|old| old != field)
                    {
                        return None;
                    }
                }
            }
        }
        Some(())
    }

    /// Finds the label classes that the plan's policies have for the acting person.
    /// It adds none. An event adds its own before this, on a branch too.
    pub(super) fn bind(
        &self,
        plan: &ExecutablePlan,
        policy: &mut BrowserPolicy,
        store: &LabelStore,
        actor: PrincipalId,
    ) -> Option<()> {
        self.bind_columns(plan, policy)?;
        let name = did(&actor.0);
        for (&id, definition) in &plan.policies {
            let label = crate::exec_core::audience(definition, &name, &BTreeMap::new()).ok()?;
            let class = store.find_class(&FactoredLabel::try_from(label).ok()?)?;
            policy.bindings.insert(id, class);
            if definition.integrity != IntegrityExpr::None {
                let floor = integrity_floor(&definition.integrity, &name).ok()?;
                policy.floors.insert(id, floor);
            }
        }
        Some(())
    }
}

pub(super) fn portable(shape: &FactoredLabel) -> Option<Label> {
    shape.exchange_units().is_empty().then(|| Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    })
}

/// The rows of a page's own inputs and those that they reference. A row that
/// `admits` leaves out adds no references, because they can depend on a field that
/// the viewer may not read.
pub(super) fn local_rows(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    rows: &[ConfirmedRow],
    mut admits: impl FnMut(&ConfirmedRow) -> bool,
) -> Vec<ConfirmedRow> {
    fn references(value: &Value, ids: &mut BTreeSet<[u8; 32]>) {
        match value {
            Value::Ref(id) => {
                ids.insert(*id);
            }
            Value::Record(fields) => fields.values().for_each(|v| references(v, ids)),
            Value::Array(items) => items.iter().flatten().for_each(|v| references(v, ids)),
            Value::Union(_, Some(v)) => references(v, ids),
            _ => {}
        }
    }
    let relations = policy
        .inputs
        .values()
        .map(|f| f.relation)
        .collect::<BTreeSet<_>>();
    let mut pending = BTreeSet::new();
    let mut available = BTreeMap::new();
    for row in rows {
        if plan.relations[&row.relation].scope == Scope::PerSession {
            continue;
        }
        if relations.contains(&row.relation) {
            pending.insert(row.row.id);
        }
        available.insert(row.row.id, row);
    }
    let mut local: Vec<ConfirmedRow> = vec![];
    let mut withheld = vec![];
    // The rows that refer to each row.
    let mut referrers = BTreeMap::<[u8; 32], Vec<[u8; 32]>>::new();
    while let Some(id) = pending.pop_first() {
        let Some(row) = available.remove(&id) else {
            continue;
        };
        if !admits(row) {
            withheld.push(id);
            continue;
        }
        let mut targets = BTreeSet::new();
        for value in row.row.fields.values() {
            references(value, &mut targets);
        }
        for &target in &targets {
            referrers.entry(target).or_default().push(id);
        }
        pending.extend(targets);
        let mut row = row.clone();
        row.row.visibility.clear();
        local.push(row);
    }
    // The browser refuses a page with a reference to a row that it does not get.
    let mut left_out = BTreeSet::new();
    while let Some(id) = withheld.pop() {
        if left_out.insert(id) {
            withheld.extend(referrers.remove(&id).unwrap_or_default());
        }
    }
    local.retain(|entry| !left_out.contains(&entry.row.id));
    local
}

type Key = ([u8; 32], u64, [u8; 32], PlanHash);
pub(crate) type Controls = BTreeMap<FieldUse, views::Field>;
pub(super) type State = Arc<Mutex<Mounted>>;

/// What calls into other spaces change in a page when they commit, by the
/// sequence of the call.
#[derive(Clone, Default)]
pub(crate) struct Waiting(BTreeMap<u64, Controls>);

impl Waiting {
    pub(crate) fn add(&mut self, call: u64, values: Controls) {
        self.0.insert(call, values);
    }

    pub(crate) fn take(&mut self, call: u64) -> Option<Controls> {
        self.0.remove(&call)
    }

    /// Keeps the values just `written` from the calls made before. `call` is
    /// the one that wrote them. Without it, an event or a refresh did, which
    /// comes after every call that waits.
    pub(crate) fn overwrite(&mut self, written: &Controls, call: Option<u64>) {
        for (_, values) in self.0.range_mut(..call.unwrap_or(u64::MAX)) {
            values.retain(|field, _| !written.contains_key(field));
        }
    }
}

/// The session values shared by the views of a mount.
#[derive(Default)]
pub(super) struct Mounted {
    pub(super) controls: Controls,
    pub(super) waiting: Waiting,
}

impl Mounted {
    /// Writes the values of `call`, or of an event or a refresh.
    pub(super) fn write(&mut self, values: Controls, call: Option<u64>) {
        self.waiting.overwrite(&values, call);
        self.controls.extend(values);
    }
}

impl From<Controls> for Mounted {
    fn from(controls: Controls) -> Self {
        Self {
            controls,
            ..Self::default()
        }
    }
}

pub(super) fn is_directory(installed: &InstancePlan) -> bool {
    installed.branch.is_none() && !installed.ui.as_ref().is_some_and(Ui::configured)
}

/// Whether a row chooses a pattern that `plan` draws. It can be of another program,
/// with inputs that only the server knows.
fn chooses_parts(plan: &ExecutablePlan) -> bool {
    let mut templates = plan.templates.values();
    templates.any(|template| {
        let sites = client::projected::sites(&template.root);
        sites.into_iter().any(|node| {
            matches!(node, TemplateNode::Application { sub_plan, .. }
                if plan.interface.ref_sites.contains_key(sub_plan))
        })
    })
}

/// Whether `plan` draws an instance that one of its rows names.
fn shows_instances(plan: &ExecutablePlan) -> bool {
    let mut templates = plan.templates.values();
    templates.any(|t| client::projected::member_holes(t).next().is_some())
}

/// How a page gets the slots that show another view.
#[derive(Clone, Copy, PartialEq)]
enum Slots {
    /// The browser fills all of them from the rows of the page.
    Browser,
    /// The server names the instances. The browser draws the parts, because it
    /// alone has the fields that one of them keeps.
    Named,
    /// The server draws the parts and names or draws the instances.
    Drawn,
}

fn slots(
    installed: &InstancePlan,
    assets: Option<&crate::http::PlanAssets>,
    opens_parts: bool,
) -> Option<Slots> {
    // Only the server has the address of an instance that a row names.
    let names = |plan: &ExecutablePlan| opens_parts && shows_instances(plan);
    let mut named = names(&installed.plan);
    if let Some(assets) = assets {
        let mut needs_window = false;
        for hash in assets.part_hashes([installed.hash]).ok()? {
            let part = assets.entries.get(&hash)?.installed.verified();
            named |= names(&part);
            needs_window |= hash != installed.hash
                && crate::exec_core::demand::needs_mounted_window(assets, &installed.plan, &part);
        }
        let keep_field = assets.entries.get(&installed.hash)?.parts.keep_field;
        if named && keep_field && !needs_window {
            return Some(Slots::Named);
        }
    }
    Some(if named || draws_parts(installed, assets)? {
        Slots::Drawn
    } else {
        Slots::Browser
    })
}

/// Whether the server draws the parts of a page.
pub(super) fn server_draws(
    installed: &InstancePlan,
    assets: &crate::http::PlanAssets,
    opens_parts: bool,
) -> bool {
    slots(installed, Some(assets), opens_parts) == Some(Slots::Drawn)
}

/// The columns of the session fields that the parts of a page keep. A browser
/// that draws the parts reads and writes the fields there.
pub(in crate::directory) fn part_sessions(
    installed: &InstancePlan,
    assets: &crate::http::PlanAssets,
    store: &commonfabric_core_store::binding::Store,
) -> HostResult<PlanTable<PlanHash, PlanTable<InputId, FieldUse>>> {
    let mut parts = vec![];
    for hash in assets.part_hashes([installed.hash])? {
        let part = assets.entries.get(&hash).ok_or("Missing part")?;
        let part = part.installed.verified();
        let mut relations = part.relations.values();
        if hash != installed.hash && relations.any(|r| r.scope == Scope::PerSession) {
            parts.push((hash, part));
        }
    }
    let mut sessions = PlanTable::new();
    if !parts.is_empty()
        && let Some(lock) = installed.part_lock(store)?
    {
        for (hash, part) in parts {
            let mut fields = PlanTable::new();
            crate::exec_core::cursor::session_inputs(&part, &lock, &mut fields)?;
            sessions.insert(hash, fields);
        }
    }
    Ok(sessions)
}

/// Outside links require a checked projection even on a branch. Local
/// composition could send the source row alongside a withheld destination.
fn draws_parts(installed: &InstancePlan, assets: Option<&crate::http::PlanAssets>) -> Option<bool> {
    if !installed.plan.interface.reviewed_writers.is_empty()
        || (installed.branch.is_some() && !installed.plan.sub_plans.is_empty())
        || installed.plan.templates.values().any(|template| {
            template
                .holes
                .values()
                .any(|hole| hole.sink == SinkClass::OutsideLink)
        })
    {
        return Some(true);
    }
    // The server can also draw parts that keep fields, but not on the configured
    // root of a space.
    let binds_kept = is_directory(installed);
    let Some(assets) = assets else {
        return Some(binds_kept && shows_instances(&installed.plan));
    };
    let parts = &assets.entries.get(&installed.hash)?.parts;
    if !parts.composed().is_empty() || binds_kept && !parts.lookups.is_empty() {
        return Some(true);
    }
    let mut plans = vec![];
    for hash in assets.part_hashes([installed.hash]).ok()? {
        let child = assets.entries.get(&hash)?.installed.verified();
        let plan = child.executable();
        // The browser does not get the values of other instances for a part, and the
        // server finds the editor of a shared text by the part that has it.
        let served = || {
            plan.shows_member_exports(plan.views.keys().copied())
                || !plan.interface.opened_handlers.is_empty()
                || plan.shared_editors().next().is_some()
        };
        if binds_kept && chooses_parts(plan)
            || hash != installed.hash
                && (binds_kept && served()
                    || crate::exec_core::demand::needs_mounted_window(
                        assets,
                        &installed.plan,
                        &child,
                    ))
        {
            return Some(true);
        }
        plans.push(plan);
    }
    // The browser does not get an instance that a row names. Only it has the
    // fields that a part keeps.
    let mut shown = plans.iter();
    let shows = if binds_kept {
        shown.any(|plan| shows_instances(plan))
    } else {
        !parts.keep_field && shown.any(|plan| shows_members(plan))
    };
    Some(shows || passes_storage(assets, plans, binds_kept))
}

impl Live {
    // Resolve as the recipient under the target's existence label and
    // deployment authority before release.
    pub(super) fn link_address(
        &self,
        peer: &Peer,
        id: [u8; 32],
        dependencies: &mut BTreeSet<[u8; 32]>,
    ) -> Option<String> {
        use commonfabric_core_abi::resolve::Resolved;
        use commonfabric_core_address::{Address, Entity};
        dependencies.insert(id);
        let remote;
        let (live, id) = if let Some(target) = self
            .reader
            .borrow_mut()
            .read(|s| s.external_instance(Id::from_bytes(id)))
            .ok()?
        {
            if !peer.verified.covers(&target.space) || target.space == self.core.space_id() {
                return None;
            }
            dependencies.insert(target.space);
            let directory = self.application.directory.upgrade()?;
            if directory.elsewhere(target.space) {
                // The address cache keeps the cut that showed the target.
                return self
                    .notes
                    .observed
                    .borrow()
                    .contains_key(&target.space)
                    .then(|| self.notes.remote.borrow().address(peer, &target))
                    .flatten();
            }
            remote = self.source(target.space)?;
            (remote.slot.live.as_deref()?, *target.instance.as_bytes())
        } else {
            (self, id)
        };
        let role = peer.direct_read(live).filter(|r| r.can_read())?;
        let address = Address::new(
            peer.authority.clone(),
            Some(did(&live.core.space_id())),
            Some(Entity::Row(id)),
            vec![],
        )
        .ok()?;
        let Resolved::Found { canonical, .. } = live.resolve(role, &address, peer, None)? else {
            return None;
        };
        Some(canonical)
    }

    /// Where the instance of a reference is stored. `None` if it cannot be read.
    fn part_target(&self, peer: &Peer, id: Id) -> Option<ExternalInstance> {
        let external = self.reader.borrow_mut().read(|s| s.external_instance(id));
        if let Some(target) = external.ok()? {
            return Some(target);
        }
        let homes = &self.application.homes;
        let target = homes.external(peer.session.principal, Some(&peer.verified), id);
        Some(target.unwrap_or(ExternalInstance {
            space: self.core.space_id(),
            instance: id,
        }))
    }

    /// The address of an instance that a page shows and opens itself. Whether
    /// the person may open it is for the server that stores it to say.
    pub(super) fn part_address(&self, peer: &Peer, id: Id) -> Option<String> {
        embedded::address(&peer.authority, &self.part_target(peer, id)?)
    }

    /// Those who can see that `peer` opened `id`. `None` means nobody, also if
    /// `peer` cannot open it.
    pub(super) fn part_watchers(
        &self,
        peer: &Peer,
        id: Id,
        dependencies: &mut BTreeSet<[u8; 32]>,
    ) -> Option<Label> {
        dependencies.insert(*id.as_bytes());
        // Nobody can be shown to read the reference while the plan and the
        // members of the target are not known.
        let unknown = Some(Label::default());
        let Some(target) = self.part_target(peer, id) else {
            return unknown;
        };
        if target.space == self.core.space_id() {
            return self.watchers(peer, target.instance);
        }
        dependencies.insert(target.space);
        if !peer.verified.covers(&target.space) {
            return None;
        }
        let Some(directory) = self.application.directory.upgrade() else {
            return unknown;
        };
        if directory.elsewhere(target.space) {
            return unknown;
        }
        let source = self.source(target.space);
        match source.as_ref().and_then(|s| s.slot.live.as_deref()) {
            Some(live) => live.watchers(peer, target.instance),
            None => unknown,
        }
    }

    /// As [`Self::part_watchers`], for an instance of this space.
    pub(in crate::directory) fn watchers(&self, peer: &Peer, id: Id) -> Option<Label> {
        peer.read_access(self).filter(|role| role.can_read())?;
        let Ok(visible) = self.try_visible_instance(peer, id, None) else {
            return Some(Label::default());
        };
        let (row, _) = visible?;
        let members = self.core.store().members();
        self.inspect_row_plan(&row, |_, plan| embedded::watchers(plan, members))
            .unwrap_or_else(|| Some(Label::default()))
    }

    /// Releases the links of `image` without an earlier decision about them.
    pub(super) fn release_links(
        &self,
        peer: &Peer,
        plan: &ExecutablePlan,
        image: &mut views::Image,
        dependencies: &mut BTreeSet<[u8; 32]>,
    ) -> LinkWindow {
        let mut window = LinkWindow::default();
        let dependencies = std::cell::RefCell::new(dependencies);
        let address = |id| self.link_address(peer, id, &mut dependencies.borrow_mut());
        let targets = &mut Default::default();
        window.release_checked(plan, acting(peer), Some(address), image, targets);
        window
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collection<'a>(
    classes: &LabelStore,
    views: &BTreeSet<ViewId>,
    live: &Live,
    peer: &Peer,
    installed: &InstancePlan,
    labels: &mut LabelDictionary,
    eval: &Evaluator<'a>,
    assets: &'a crate::http::PlanAssets,
    branch: Option<(&commonfabric_core_store::history::Branch, &context::Rows)>,
    mut historical: Option<&mut HistoricalRender>,
    dependencies: &mut BTreeSet<[u8; 32]>,
) -> Option<Option<crate::exec_core::Provider<'a>>> {
    if installed.ui.as_ref().is_some_and(Ui::configured)
        && inputs::member_input(&installed.plan).is_some()
    {
        let store = live.core.store();
        let principal = peer.session.principal;
        if installed.branch.is_some() != branch.is_some() {
            return None;
        }
        let actor = peer
            .direct_read(live)
            .filter(|r| r.can_read())
            .map(|_| peer.session.principal);
        let reader = peer.reader(live);
        let time = live
            .reader
            .borrow()
            .snapshot_time()
            .unwrap_or_else(|| now() / 1000);
        let seed =
            install::local_bindings(live.core.store(), &installed.plan, installed.hash).ok()?;
        let render_positions = historical.as_ref().map(|render| render.positions);
        let provider = crate::exec_core::Provider::configured(
            eval,
            assets,
            classes,
            views,
            labels,
            &seed,
            |collection, order, dictionary| {
                let read = |snapshot: &commonfabric_core_store::binding::Snapshot| {
                    let batch = installed
                        .branch
                        .as_ref()
                        .map(|(view, _)| view.base_batch)
                        .or_else(|| historical.as_ref().map(|render| render.state.batch));
                    let removed = installed
                        .branch
                        .as_ref()
                        .map_or(&[][..], |(_, image)| image.removed.as_slice());
                    snapshot.projected_interfaces_where(
                        collection,
                        order,
                        batch,
                        |instance| {
                            let id = Id::from_bytes(*instance);
                            !removed.contains(instance)
                                && match batch {
                                    Some(batch) => live.core.instance_at(id, batch),
                                    None => live.core.live_instance(id),
                                }
                        },
                        |source, row| {
                            let key = source.key();
                            let id = &source.row;
                            let mut resolve = || {
                                if let Some(render) = historical.as_deref_mut() {
                                    return render.state.source(snapshot, key, id);
                                }
                                if let Some((branch, contextual)) = branch {
                                    // Contextual edits live in the directory branch log.
                                    // `Projection::stored` applies the labels, as it does
                                    // to a row of the main line.
                                    if key.lineage == installed.plan.header.lineage
                                        && installed.plan.relations.contains_key(&key.relation)
                                        && let Some(row) = contextual.get(key, *id)
                                    {
                                        return Ok(row.cloned());
                                    }
                                    // The evaluator applies the limit of the session.
                                    let clearance = crate::describe::clearance_at(
                                        principal, classes, time, None,
                                    );
                                    branch
                                        .member_source(store, principal, &clearance, key, id)
                                        .map_err(|_| {
                                            commonfabric_core_store::binding::Error::Format(
                                                "Unreadable branch member",
                                            )
                                        })
                                } else {
                                    snapshot.get(key, id)
                                }
                            };
                            commonfabric_core_exec::members::Projection::stored(
                                eval,
                                dictionary,
                                classes,
                                source,
                                resolve()?.as_ref(),
                                row,
                            )
                        },
                        |view, columns, row| {
                            // The version already contains the main view at this batch.
                            // Only a branch needs to apply its private edits.
                            if render_positions.is_some() {
                                return Ok(true);
                            }
                            use commonfabric_core_store::binding::Error;
                            let unavailable = || Error::Format("Unavailable member export");
                            let asset = assets.entries.get(&PlanHash(row.plan));
                            let mut child = live
                                .instance_with_asset(
                                    peer,
                                    row.instance,
                                    installed.branch.as_ref().map(|(v, _)| v.branch_id),
                                    |_| asset,
                                )
                                .ok_or_else(unavailable)?;
                            if child.hash.0 != row.plan || child.branch.is_none() {
                                return Err(unavailable());
                            }
                            child.ui = Some(
                                Ui::load(store, &child.plan, child.hash, row.instance)
                                    .ok_or_else(unavailable)?,
                            );
                            let mut execution = live.execution();
                            execution.member_asset = asset;
                            execution.capture = Some(super::Capture::Member);
                            let mut data = execution
                                .project_for(principal, Some(peer), row.instance, &child, false)
                                .ok_or_else(unavailable)?;
                            let (checked, linked);
                            let verified = match (asset, child.checked()) {
                                (Some(asset), _) => asset.verified(),
                                (None, Some(plan)) => {
                                    checked = plan;
                                    checked.verified()
                                }
                                (None, None) => {
                                    let assets = live.application.assets(store, child.hash);
                                    linked = assets.map_err(|_| unavailable())?;
                                    let root = linked.root(child.hash);
                                    root.ok_or_else(unavailable)?.verified()
                                }
                            };
                            let (session, _) = data
                                .policy
                                .session(&data.session, 0, &data.labels)
                                .map_err(|_| unavailable())?;
                            let bindings = Default::default();
                            let authority = Default::default();
                            let evaluator = Evaluator::new(
                                &verified,
                                &data.world,
                                &session,
                                &live.application.identity,
                                &bindings,
                                &authority,
                            );
                            commonfabric_core_exec::members::Projection::reproject(
                                &evaluator,
                                ViewId(view),
                                &mut data.labels,
                                classes,
                                columns,
                                row,
                            )
                        },
                    )
                };
                // Evaluating a branch export borrows the live reader for its child.
                if branch.is_some() {
                    store.reader()?.read(read)
                } else {
                    live.reader.borrow_mut().read(read)
                }
            },
            |classes, id| {
                crate::exec_core::roots::check_local_labels(
                    &peer.verified,
                    actor,
                    reader,
                    classes,
                    time,
                    std::iter::once(id),
                )
            },
            &mut |member, interface, field, labels| {
                let id = *member.instance.as_bytes();
                let asset = assets.entries.get(&member.plan)?;
                let ui = Ui::load(
                    store,
                    asset.installed.verified().executable(),
                    member.plan,
                    id,
                )?;
                let mut child = if render_positions.is_some() && ui.configured() {
                    live.historical_member(peer, member, asset)?
                } else {
                    live.instance_with_asset(
                        peer,
                        id,
                        installed.branch.as_ref().map(|(v, _)| v.branch_id),
                        |_| Some(asset),
                    )?
                };
                child.ui = Some(ui);
                let mut execution = live.execution();
                execution.member_asset = Some(asset);
                execution.capture = Some(super::Capture::Member);
                execution.render_positions = render_positions;
                let mut data = execution.project_for(principal, Some(peer), id, &child, true)?;
                // Publications identify the instance owning the relation. Keep
                // upstream bindings too, including keys outside the visible slice.
                dependencies.insert(id);
                dependencies.append(&mut data.dependencies);
                let provider = asset.installed.verified();
                let address = member
                    .resolve_text(eval.plan(), &provider, &data.world, interface, field, false)
                    .ok()?;
                let (caller, _) = data.policy.session(&data.session, 0, &data.labels).ok()?;
                let value = data
                    .world
                    .project_text(&mut data.labels, caller.clearance(), &provider, address)
                    .ok()?;
                commonfabric_core_exec::across::transfer(&value, &data.labels, labels).ok()
            },
        )
        .ok()?;
        return Some(Some(provider));
    }
    if !is_directory(installed) || inputs::member_input(&installed.plan).is_none() {
        return Some(None);
    }
    Some(Some(crate::exec_core::Provider::without_members(
        eval, assets, labels,
    )))
}

/// Checks the values that a browser sends for session fields of its mount.
pub(crate) fn checked_controls(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    fields: &PlanKeys<FieldUse>,
    bytes: &[u8],
    labels: &LabelDictionary,
) -> Option<Controls> {
    controls(plan, policy, fields, bytes, labels, false)?.collect()
}

/// Returns each value of the message, or nothing in the place of an invalid
/// one. A `subscribe` may not name a row, because the server may not have sent
/// that row to this session.
fn controls<'a>(
    plan: &'a ExecutablePlan,
    policy: &'a BrowserPolicy,
    fields: &'a PlanKeys<FieldUse>,
    bytes: &[u8],
    labels: &'a LabelDictionary,
    subscribe: bool,
) -> Option<impl Iterator<Item = Option<(FieldUse, views::Field)>> + 'a> {
    let inputs =
        commonfabric_core_abi::Core::session_inputs(bytes, &labels.public(), &Default::default())?;
    Some(inputs.into_iter().map(move |((row, field), value)| {
        let slot = FieldUse {
            relation: row.relation,
            field,
        };
        let key = client::session_key(policy.instance, row.relation, policy.partition);
        if !fields.contains(&slot) || row != key {
            return None;
        }
        let ty = &plan.relations[&slot.relation].fields[&field].ty;
        if !crate::resolve::valid_principals(&value)
            || !client::valid_input(plan, ty, &value)
            || subscribe && client::refers_to_row(&value)
        {
            return None;
        }
        Some((slot, views::Field::pack(plan, ty, &value, labels).ok()?))
    }))
}

/// Returns the values that a tab brings to a view that it subscribes to again
/// (CLIENT-7). The tab can have given them to an older version of the pattern.
/// A field keeps its number in every version. The value of a removed field, of
/// a field that no view reads any more, or of a field with another type has no
/// place here.
pub(crate) fn resumed_controls(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    bytes: &[u8],
    labels: &LabelDictionary,
) -> Controls {
    if bytes.is_empty() || bytes.len() > commonfabric_core_protocol::MAX_SESSION_VALUES {
        return Controls::default();
    }
    let fields = views::session_fields(plan, policy, plan.views.keys().copied());
    controls(plan, policy, &fields, bytes, labels, true)
        .map(|values| values.flatten().collect())
        .unwrap_or_default()
}

type Defaults = BTreeMap<FieldUse, (views::Field, client::Replaced)>;

/// CLIENT-90 binds a review to the same session-scoped controls used to
/// project the mounted template, including conditionally visible actions.
pub(super) fn apply_controls(
    controls: &State,
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    session: &BrowserSession,
    complete: &BTreeSet<RelationId>,
    world: &mut World,
    labels: &mut LabelDictionary,
) -> Option<Defaults> {
    apply_fields(
        &controls.lock().ok()?.controls,
        plan,
        policy,
        session,
        complete,
        world,
        labels,
    )
}

/// Puts the session fields of one instance into its world. Returns the values
/// that they replace.
pub(super) fn apply_fields(
    fields: &Controls,
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    session: &BrowserSession,
    complete: &BTreeSet<RelationId>,
    world: &mut World,
    labels: &mut LabelDictionary,
) -> Option<Defaults> {
    let (session, _) = policy.session(session, 0, labels).ok()?;
    let reader = session.clearance();
    let mut saved = BTreeMap::new();
    for (field, packed) in fields {
        let ty = &plan.relations[&field.relation].fields[&field.field].ty;
        let value = packed.restore(plan, ty, labels).ok()?;
        let loaded = |relation| complete.contains(&relation);
        let at = (plan, policy);
        let value = SessionValue::new(world, plan, ty, value, reader, &loaded, labels).ok()?;
        let row = client::session_key(policy.instance, field.relation, policy.partition);
        let replaced = value.store(world, at, &row, field.field).ok()?;
        saved.insert(field.clone(), (packed.clone(), replaced));
    }
    Some(saved)
}

/// The handler receives its own admitted session inputs. A field absent
/// before review must also be absent when the handler starts.
pub(super) fn restore_controls(
    saved: Defaults,
    policy: &BrowserPolicy,
    world: &mut World,
) -> Option<()> {
    for (field, (_, replaced)) in saved {
        let key = client::session_key(policy.instance, field.relation, policy.partition);
        replaced.restore(world, &key)?;
    }
    Some(())
}

/// A live subscription owns the only strong reference to its controls.
#[derive(Clone, Default)]
pub(super) struct Mounts(BTreeMap<Key, Weak<Mutex<Mounted>>>);

impl Live {
    /// Only the main branch can recover an answer after a reconnect.
    pub(in crate::directory) fn return_again(
        &self,
        peer: &Peer,
        kept: &crate::exec_core::answers::Kept,
    ) -> bool {
        self.give_back(peer, kept, None)
    }

    /// Returns the answer through the subscription that sent the event. Two
    /// views can share a mount but have separate pending events. A live answer
    /// goes to the view with its mount first. The server draws an instance inside
    /// a page without a mount that lasts.
    pub(super) fn give_back(
        &self,
        peer: &Peer,
        kept: &crate::exec_core::answers::Kept,
        mount: Option<&State>,
    ) -> bool {
        let Some(subscriber) = self.subscribers.get(&peer.id) else {
            return false;
        };
        for (&id, demand) in &subscriber.demands {
            if (mount.is_none() && demand.branch.unwrap_or(0) != 0)
                || kept.subscription.is_some_and(|sub| sub != id)
            {
                continue;
            }
            // A save can have replaced the plan while the page was away. The
            // pending event still names the plan that produced its answer.
            if let Some(app) = &demand.application
                && let Some(browser) = &app.browser
                && (app.instance() == kept.instance
                    || browser.providers.contains_key(&kept.instance))
                && mount.is_none_or(|state| browser.mounts().any(|m| Arc::ptr_eq(state, m)))
            {
                *browser.returned.lock().expect("event answer") = kept.results.clone();
                return true;
            }
        }
        false
    }

    /// Returns the controls for an active mount in this exact signing session.
    pub(super) fn mounted_controls(
        &self,
        peer: &Peer,
        branch: u64,
        instance: [u8; 32],
        hash: PlanHash,
        view: ViewId,
    ) -> Option<State> {
        if branch == 0
            && let Some(engine) = &self.engine
            && let Some(values) = engine.mounted_controls(peer, instance, hash, view)
        {
            return Some(Arc::new(Mutex::new(values.into())));
        }
        let mut embedded = false;
        let shown = self
            .subscribers
            .get(&peer.id)?
            .demands
            .values()
            .filter(|demand| demand.branch.unwrap_or(0) == branch)
            .filter_map(|demand| demand.application.as_ref())
            .any(|app| {
                app.browser.as_ref().is_some_and(|browser| {
                    embedded |= browser.providers.contains_key(&instance);
                    app.instance() == instance && app.hash == hash && app.window.slot == view
                })
            });
        if shown {
            let mounts = self.application.mounts.borrow();
            return mounts.get(peer, branch, instance, hash);
        }
        let member = embedded
            && self.inspect_plan(peer, instance, |h, p| {
                h == hash && crate::http::web_view(p) == Some(view)
            }) == Some(true);
        member.then(|| {
            let fields = self.execution().session_fields(peer, instance, hash);
            Arc::new(Mutex::new(fields.unwrap_or_default().into()))
        })
    }

    /// Whether the session has a page of this instance, whose browser then
    /// holds the session fields and sends those that a handler reads.
    pub(super) fn has_page(&self, peer: &Peer, instance: [u8; 32], hash: PlanHash) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| engine.has_page(peer, instance, hash))
            || self.subscribers.get(&peer.id).is_some_and(|subscriber| {
                subscriber
                    .demands
                    .values()
                    .filter_map(|demand| demand.application.as_ref())
                    .any(|app| {
                        app.browser.is_some() && app.instance() == instance && app.hash == hash
                    })
            })
    }
}

impl Execution<'_> {
    /// The session fields that the server holds for an instance which this
    /// session shows inside a page or calls.
    pub(super) fn session_fields(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        hash: PlanHash,
    ) -> Option<Controls> {
        let values = peer.columns.lock().expect("session values");
        let mount = (self.core?.space_id(), instance, hash);
        values.fields.get(&mount).cloned()
    }

    /// The lists of an instance that called verbs changed for this session.
    pub(super) fn session_lists(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        hash: PlanHash,
    ) -> std::collections::BTreeSet<RelationId> {
        let values = peer.columns.lock().expect("session values");
        let space = self.core.map(|core| core.space_id());
        space.map_or_else(Default::default, |space| {
            values.lists_of(&(space, instance, hash))
        })
    }

    /// The session fields of an instance that called verbs wrote, under any version
    /// of the plan: those that the browser has `stated`, and those that only the
    /// server knows of.
    pub(super) fn given_fields(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        plan: &ExecutablePlan,
        stated: &client::TabValues,
    ) -> std::collections::BTreeSet<FieldUse> {
        let stated = stated.given.get(&instance).into_iter().flatten();
        let mut given: std::collections::BTreeSet<_> = stated.cloned().collect();
        let values = peer.columns.lock().expect("session values");
        let space = self.core.map(|core| core.space_id());
        let here = |mount: &crate::exec_core::columns::Mount| {
            Some(mount.0) == space && mount.1 == instance
        };
        let fields = values.given.iter().filter(|(mount, _)| here(mount));
        given.extend(fields.map(|(_, field)| field.clone()));
        for (_, relation) in values.lists.iter().filter(|(mount, _)| here(mount)) {
            given.extend(client::tab_lists::given_list(plan, *relation));
        }
        given
    }

    /// Adds those fields to the rows of an instance. An instance with a page of
    /// its own has them in the browser.
    pub(super) fn add_session_fields(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        current: &mut Projection,
    ) -> Option<()> {
        let instance = current.policy.instance;
        let Some(mut fields) = self.session_fields(peer, instance, installed.hash) else {
            return Some(());
        };
        // A projection can leave out the singleton that holds a field.
        fields.retain(|field, _| {
            let key = client::session_key(instance, field.relation, current.policy.partition);
            current.world.rows.contains_key(&key)
        });
        apply_fields(
            &fields,
            &installed.plan,
            &current.policy,
            &current.session,
            &current.complete,
            &mut current.world,
            &mut current.labels,
        )?;
        Some(())
    }
}

impl Mounts {
    pub(super) fn get(
        &self,
        peer: &Peer,
        branch: u64,
        instance: [u8; 32],
        hash: PlanHash,
    ) -> Option<State> {
        self.0.get(&(peer.id, branch, instance, hash))?.upgrade()
    }
}

#[derive(Default)]
struct Addresses(BTreeMap<[u8; 32], String>);

impl crate::exec_core::LinkResolver for Addresses {
    fn inside(&self, _: crate::session::ActingSession, id: [u8; 32]) -> Option<String> {
        self.0.get(&id).cloned()
    }
}

#[derive(PartialEq)]
struct Authority {
    peer: [u8; 32],
    generation: u64,
    role: commonfabric_core_store::schema::Role,
    position: commonfabric_core_kernel::MemoPosition,
    time: u64,
}

/// Destinations belong to one checked subscription. Foreign links also
/// require the same published source and authority as the original lookup.
#[derive(Default)]
pub(super) struct Destinations {
    window: LinkWindow,
    authority: Option<Authority>,
    batch: u64,
    addresses: Addresses,
    foreign: BTreeMap<[u8; 32], ([u8; 32], crate::directory::remote::SourceCut)>,
    handles: BTreeSet<[u8; 32]>,
}

impl Destinations {
    // Resolve direct links to the current page in one reader snapshot.
    // A different installation, an alias, or an ambiguous target goes
    // through the general address resolver.
    fn page_addresses(
        live: &Live,
        peer: &Peer,
        installed: &InstancePlan,
        authority: &Authority,
        batch: u64,
        cached: impl Fn(&[u8; 32]) -> bool,
    ) -> Option<Addresses> {
        use commonfabric_core_address::{Address, Entity};
        use commonfabric_core_ir::identity::{Cause, Partition, mint};
        use commonfabric_core_store::instances::mint_instance;
        let pages = live.application.pages.borrow();
        let page = pages.page.lock().expect("index page");
        let (key, rows) = page.as_ref()?.current(authority.generation, batch)?;
        let plan = &installed.plan;
        if !authority.role.can_read()
            || !installed.ui.as_ref()?.configured()
            || key.lineage != plan.header.lineage
            || plan.relations.get(&key.relation)?.scope != Scope::PerSpace
        {
            return None;
        }
        let store = live.core.store();
        let space = live.core.space_id();
        let actor = peer.session.principal;
        let roles = commonfabric_core_exec::roles::SpaceRoles::new(store.members());
        let resolver = crate::resolve::Resolver {
            verified: Some(&peer.verified),
            authority: &peer.authority,
            space,
            actor,
            roles: &roles,
        };
        let access = crate::exec_core::RowAccess {
            actor,
            role: authority.role,
            authority: Some(&peer.verified),
        };
        let configured = install::configured(store, key.lineage).ok()??;
        if configured.plan != installed.hash
            || !resolver
                .active_owner(store, *configured.id.as_bytes())
                .ok()?
        {
            return None;
        }
        let mut owners = BTreeSet::new();
        let mut addresses = Addresses::default();
        live.reader
            .borrow_mut()
            .read(|s| {
                if s.instance_plans(key.lineage)? != [installed.hash] {
                    return Ok(());
                }
                let Ok(mut labels) = LabelStore::load(s) else {
                    return Ok(());
                };
                let prior = s
                    .relations()
                    .into_iter()
                    .take_while(|k| *k != key)
                    .map(|k| {
                        let identity = &live.application.identity;
                        let owner = mint_instance(identity, 0, SiteId(k.lineage.0), 0);
                        let mut site = k.lineage.0;
                        site[..4].copy_from_slice(&k.relation.0.to_le_bytes());
                        (
                            k,
                            mint(
                                identity,
                                &Cause::State {
                                    owner,
                                    site: SiteId(site),
                                    partition: Partition::Space,
                                },
                            ),
                        )
                    })
                    .collect::<Vec<_>>();
                'row: for row in rows {
                    let id = Id::from_bytes(row.id);
                    if cached(&row.id)
                        || row.partition != 0
                        || row.id == live.instance
                        || s.instance(id)?.is_some()
                        || s.external_instance(id)?.is_some()
                    {
                        continue;
                    }
                    for (other, alias) in &prior {
                        if id == *alias || s.get(*other, &row.id)?.is_some() {
                            continue 'row;
                        }
                    }
                    if !owners.contains(&row.owner) {
                        if s.instance(Id::from_bytes(row.owner))?.is_some()
                            || !resolver.active_owner(store, row.owner).unwrap_or(false)
                        {
                            continue;
                        }
                        owners.insert(row.owner);
                    }
                    if access
                        .effective(s, &mut labels, key, row, plan, None)
                        .is_some()
                        && let Ok(address) = Address::new(
                            peer.authority.clone(),
                            Some(did(&space)),
                            Some(Entity::Row(row.id)),
                            vec![],
                        )
                    {
                        addresses.0.insert(row.id, address.to_string());
                    }
                }
                Ok(())
            })
            .ok()?;
        Some(addresses)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn release(
        &mut self,
        live: &Live,
        peer: &Peer,
        installed: &InstancePlan,
        policy: &BrowserPolicy,
        position: &commonfabric_core_store::image::Positions,
        image: &mut views::Image,
        dependencies: &mut BTreeSet<[u8; 32]>,
    ) -> Option<()> {
        let plan = &installed.plan;
        if !plan
            .templates
            .values()
            .flat_map(|t| t.holes.values())
            .any(|h| matches!(h.sink, SinkClass::InsideLink | SinkClass::OutsideLink))
        {
            return Some(());
        }
        if installed.branch.is_some() || !peer.direct() {
            *self = Self {
                window: live.release_links(peer, plan, image, dependencies),
                ..Default::default()
            };
            return Some(());
        }
        let authority = Authority {
            peer: peer.id,
            generation: position.generation,
            role: peer.direct_read(live)?,
            position: policy.position,
            time: policy.time,
        };
        let dirty = live.application.changed.as_ref().filter(|(batch, _)| {
            *batch == position.batch && self.batch.checked_add(1) == Some(*batch)
        });
        let reuse = self.authority.as_ref() == Some(&authority)
            && (dirty.is_some() || position.batch == self.batch);
        let cached = |id: &[u8; 32]| {
            reuse
                && dirty.is_none_or(|(_, keys)| !keys.contains(id))
                && self.addresses.0.contains_key(id)
        };
        let mut handles = BTreeSet::new();
        let mut prepared = None;
        let mut next = Addresses::default();
        let mut foreign = BTreeMap::new();
        for ((view, _), output) in image.iter() {
            for hole in plan
                .templates
                .values()
                .filter(|t| t.view == *view)
                .flat_map(|t| t.holes.values())
                .filter(|h| h.sink == SinkClass::InsideLink)
            {
                for row in &output.rows {
                    let Some(Value::Ref(id)) =
                        row.fields.get(&hole.field.0).and_then(|f| f.value.as_ref())
                    else {
                        continue;
                    };
                    dependencies.insert(*id);
                    if !handles.insert(*id) {
                        continue;
                    }
                    if cached(id)
                        && let Some((space, old)) = self.foreign.get(id)
                        && let Some(head) = live.observe(*space)
                        && old.is_head(&head)
                    {
                        dependencies.insert(*space);
                        live.notes.remote_dependencies.borrow_mut().insert(*space);
                        foreign.insert(*id, (*space, old.clone()));
                        next.0.insert(*id, self.addresses.0[id].clone());
                        continue;
                    }
                    if cached(id) && !self.foreign.contains_key(id) {
                        next.0.insert(*id, self.addresses.0[id].clone());
                        continue;
                    }
                    let page = prepared.get_or_insert_with(|| {
                        Self::page_addresses(
                            live,
                            peer,
                            installed,
                            &authority,
                            position.batch,
                            cached,
                        )
                        .unwrap_or_default()
                    });
                    if let Some(address) = page.0.get(id) {
                        next.0.insert(*id, address.clone());
                        continue;
                    }
                    let mut targets = BTreeSet::new();
                    if let Some(address) = live.link_address(peer, *id, &mut targets) {
                        if let Some(&space) = targets.iter().find(|&t| t != id) {
                            let observed = live.notes.observed.borrow();
                            foreign.insert(*id, (space, observed.get(&space)?.cut.clone()));
                        }
                        next.0.insert(*id, address);
                    }
                    dependencies.extend(targets);
                }
            }
        }
        // Entering and leaving rows do not invalidate retained rows. A
        // changed resolution of an existing handle can change identical
        // raw output, including a previously withheld destination.
        if !reuse
            || handles
                .intersection(&self.handles)
                .any(|id| next.0.get(id) != self.addresses.0.get(id))
        {
            self.window = Default::default();
        }
        self.handles = handles;
        let targets = &mut Default::default();
        self.window
            .release(plan, acting(peer), Some(&next), image, targets);
        self.batch = position.batch;
        self.authority = Some(authority);
        self.foreign = foreign;
        self.addresses = next;
        Some(())
    }
}

fn acting(peer: &Peer) -> crate::session::ActingSession {
    let [id, ..] = peer.id.as_chunks().0 else {
        unreachable!("an identifier has 32 bytes")
    };
    crate::session::ActingSession {
        id: crate::session::SessionId(u64::from_le_bytes(*id)),
        principal: peer.session.principal,
    }
}

fn released_value(value: &Value, shown: Option<&Value>, link: Option<&[u8; 32]>) -> bool {
    match (value, shown) {
        (Value::Ref(id), Some(Value::Opaque(address))) => !address.is_empty() && link == Some(id),
        _ => shown == Some(value),
    }
}

pub(super) struct Browser {
    pub(super) unchanged: bool,
    policy: Option<BrowserPolicy>,
    /// The session rows that the tab may name, until the frame that brings
    /// their policy is sent.
    session_inputs: Option<BTreeSet<[u8; 32]>>,
    pub(super) paint: Option<Vec<u8>>,
    include_changes: bool,
    held: Vec<[u8; 32]>,
    providers: BTreeMap<[u8; 32], State>,
    controls: State,
    // The values of the subscription's message, until the first projection.
    resumed: Mutex<Vec<u8>>,
    returned: Mutex<Vec<client::SessionResult>>,
    detached: bool,
    rows: BTreeMap<[u8; 32], RelationId>,
    window: Option<commonfabric_core_exec::subs::ViewWindow>,
}

impl Subscription {
    pub(in crate::directory) fn take_session_inputs(&mut self) -> Option<BTreeSet<[u8; 32]>> {
        self.browser.as_mut()?.session_inputs.take()
    }
}

impl Browser {
    pub(super) fn new(request: &SubscribeMessage, detached: bool) -> Self {
        Self {
            unchanged: false,
            policy: None,
            paint: None,
            session_inputs: None,
            providers: Default::default(),
            include_changes: request.include_changes,
            held: request.held_plan_hashes.clone(),
            controls: Default::default(),
            resumed: Mutex::new(request.session_values.clone()),
            returned: Mutex::default(),
            detached,
            rows: Default::default(),
            window: None,
        }
    }

    pub(super) fn attach(
        &mut self,
        live: &Live,
        peer: &Peer,
        branch: u64,
        instance: [u8; 32],
        hash: PlanHash,
    ) {
        if self.detached {
            return;
        }
        let mut mounts = live.application.mounts.borrow_mut();
        if let Some(controls) = mounts.get(peer, branch, instance, hash) {
            self.controls = controls;
        } else {
            mounts.0.retain(|_, state| state.strong_count() != 0);
            mounts.0.insert(
                (peer.id, branch, instance, hash),
                Arc::downgrade(&self.controls),
            );
        }
    }
}
impl Subscription {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn project(
        &self,
        live: &Live,
        peer: &Peer,
        installed: &InstancePlan,
        verified: &VerifiedPlan,
        assets: Option<&crate::http::PlanAssets>,
        request: &BrowserSubscription,
        mut projection: Projection,
        dependencies: &mut BTreeSet<[u8; 32]>,
        failure: &mut Option<(ReadFailure, bool)>,
        scan: &mut Option<super::TextRead>,
        delta: bool,
        mut holds: Option<Holds>,
    ) -> Option<crate::exec_core::window::Rendered> {
        let plan: &ExecutablePlan = &installed.plan;
        let mut windows = windows::Windows::new(installed, projection.policy.time);
        let browser = self.browser.is_some();
        let saved = if let Some(mount) = &self.browser {
            let resumed = std::mem::take(&mut *mount.resumed.lock().ok()?);
            let resumed = resumed_controls(plan, &projection.policy, &resumed, &projection.labels);
            for (field, value) in resumed {
                // A sibling subscription can hold a newer value.
                let mut mounted = mount.controls.lock().ok()?;
                mounted.controls.entry(field).or_insert(value);
            }
            apply_controls(
                &mount.controls,
                plan,
                &projection.policy,
                &projection.session,
                &projection.complete,
                &mut projection.world,
                &mut projection.labels,
            )?
        } else {
            Default::default()
        };
        let mut request = request.clone();
        let prepared = projection.prepare_search(
            live,
            &mut request,
            installed,
            verified,
            !browser,
            failure,
            scan,
        )?;
        let request = &request;
        let policy = &projection.policy;
        let session = &projection.session;
        let positions = projection.positions;
        let labels = &mut projection.labels;
        let world = &mut projection.world;
        let slots = if browser {
            slots(installed, assets, peer.verified.parts)?
        } else {
            Slots::Browser
        };
        let project = if browser {
            slots != Slots::Browser
        } else {
            plan.views[&request.view].template.is_some()
        };
        windows.draws_parts = slots == Slots::Drawn;
        let mut parts = views::PartAddresses::default();
        // The worker of a long list takes the labels of this world with it.
        let has_world = projection.page.is_none();
        let mut image = if let Some(inputs) = projection.page.take() {
            let installed = installed.checked()?;
            let identity = live.application.identity.clone();
            let token = self.window.token.clone();
            let labels = std::mem::take(labels);
            let (policy, session, request) = (policy.clone(), session.clone(), request.clone());
            let draw = move |worlds: &mut crate::exec_core::Worlds| {
                worlds.project_window(
                    token, installed, identity, labels, inputs, policy, session, request, browser,
                    project,
                )
            };
            // A one-time read has its own worker and snapshot. Sharing the
            // live projection cache would put saves behind this read again.
            if live.application.directory.copied.is_some() {
                draw(&mut crate::exec_core::Worlds::default())
            } else {
                live.projection_worker()
                    .ok()?
                    .run(move |worlds| Ok(draw(worlds)))
                    .ok()?
            }?
            .inspect_err(|&error| *failure = Some(error))
            .ok()?
        } else {
            let (caller, display) = policy.session(session, 0, labels).ok()?;
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let calls = Default::default();
            let mut eval = Evaluator::new(
                verified,
                world,
                &caller,
                &live.application.identity,
                &bindings,
                &authority,
            );
            eval.prepared_search = prepared.as_ref();
            eval.repeated_calls = Some(&calls);
            // A list in a view reads its rows through an input operator. Resolve
            // them in the viewer's snapshot for every client, because the
            // server evaluates the views of a client without the engine too.
            let assets_for_members;
            let views = crate::exec_core::demand::input_views(plan, request.view);
            let members = if let Some(views) = views {
                assets_for_members = windows.assets(live, installed.hash)?;
                let members = collection(
                    &projection.classes,
                    &views,
                    live,
                    peer,
                    installed,
                    labels,
                    &eval,
                    &assets_for_members,
                    projection
                        .member_branch
                        .as_ref()
                        .map(|b| (b, &projection.contextual)),
                    projection.historical.as_deref_mut(),
                    dependencies,
                )?;
                let instance = Id::from_bytes(policy.instance);
                let views = views.iter().map(|id| &plan.views[id]);
                Some(match members {
                    Some(mut provider) => {
                        provider.add_arrays(&eval, instance, labels, views).ok()?;
                        provider
                    }
                    None => crate::exec_core::Provider::arrays(
                        &eval,
                        &assets_for_members,
                        instance,
                        labels,
                        views,
                    )
                    .ok()?,
                })
            } else {
                None
            };
            let scoped;
            if let Some(provider) = &members {
                scoped = provider.scope(eval.world);
                eval.world = scoped.as_ref().unwrap_or(eval.world);
                eval.query_bindings = Some(provider);
            }
            let image = projection
                .mounted
                .image(live, request, &eval, &display, labels, project, None)?
                .inspect_err(|&error| {
                    *failure = Some((error, error.visible(world, &display, labels)));
                    if error.cause != commonfabric_core_exec::Refusal::Limit {
                        self.unread.set(eval.world.withheld.read());
                    }
                })
                .ok()?;
            windows.add_origins(policy.instance, projection.origins);
            windows.position = positions.space;
            if browser && project {
                // All mounted readers share one snapshot for this delivery. Only
                // their checked windows travel in the parent browser policy.
                let complete = std::cell::OnceCell::new();
                let with_members = |labels: &LabelDictionary| {
                    let complete = complete.get_or_init(|| {
                        let mut policy = policy.clone();
                        if policy.space_members.is_empty() {
                            let entries = projection.mount_members.as_ref()?.snapshot()?;
                            policy.space_members = entries.into_iter().map(Into::into).collect();
                        }
                        Some(policy)
                    });
                    Some(complete.as_ref()?.session(session, 0, labels).ok()?.0)
                };
                let collected = windows.collect(
                    live,
                    peer,
                    &eval,
                    request,
                    &display,
                    &image,
                    labels,
                    &crate::exec_core::mounts::Roster::new(&with_members),
                );
                dependencies.append(&mut windows.dependencies);
                if delta && !dependencies.is_disjoint(&live.notes.busy_sources.borrow()) {
                    return None;
                }
                parts = collected?;
            }
            if browser {
                let check = if project {
                    views::check_window
                } else {
                    views::check
                };
                check(eval, request, display, &image, labels)
                    .inspect_err(|&cause| {
                        *failure = Some((ReadFailure { cause, bound: None }, false))
                    })
                    .ok()?;
            }
            image
        };
        if browser && !peer.verified.list_reason && views::has_reason(&image) {
            let cause = commonfabric_core_exec::Refusal::Refused;
            *failure = Some((ReadFailure { cause, bound: None }, false));
            return None;
        }
        // Preserve the field identity across link release. A withheld
        // destination cannot authorize a raw reference for prediction.
        let mut links = BTreeMap::new();
        if browser && !projection.pins.is_empty() {
            for (slot, output) in &image {
                for row in &output.rows {
                    for (&field, value) in &row.fields {
                        if let Some(Value::Ref(id)) = value.value {
                            links.insert((*slot, row.id, field), id);
                        }
                    }
                }
            }
        }
        views::release_parts(&mut image, &parts);
        // The reference read must not inherit cached destination decisions.
        let reference = browser && cursor::check_loads() && !projection.narrowed;
        let checked = reference.then(|| live.release_links(peer, plan, &mut image, dependencies));
        if !reference {
            self.destinations.borrow_mut().release(
                live,
                peer,
                installed,
                policy,
                &projection.head,
                &mut image,
                dependencies,
            )?;
        }
        if !saved.is_empty() {
            for ((view, _), output) in &mut image {
                // Conditional regions share the enclosing view's columns.
                // Their editors can first appear after a successful action.
                for (template_id, hole_id, hole) in plan
                    .templates
                    .iter()
                    .filter(|(_, template)| template.view == *view)
                    .flat_map(|(&id, template)| {
                        template
                            .holes
                            .iter()
                            .map(move |(&key, hole)| (id, key, hole))
                    })
                {
                    if let Some(editor) = verified.text_editor(template_id, hole_id)
                        && let Some(field) = policy.inputs.get(&editor.input)
                        && field.field == editor.field
                        && let Some((control, replaced)) = saved.get(field)
                        && let Some(default) = &replaced.value
                    {
                        crate::exec_core::restore_editor(output, hole.field, control, default);
                    }
                }
            }
        }
        let mut policy = policy.clone();
        if browser
            && slots != Slots::Drawn
            && let Some(assets) = assets
        {
            // Without the columns the browser cannot draw the parts that keep
            // a session field. It still shows the rest of the page.
            policy.children = part_sessions(installed, assets, live.core.store())
                .inspect_err(|error| {
                    let id = Id::from_bytes(policy.instance);
                    let what = "The session fields of its parts cannot be read";
                    live.application
                        .report_once(id, installed.hash, what, error);
                })
                .unwrap_or_default();
        }
        if browser
            && project
            && plan
                .templates
                .values()
                .any(|t| !client::projected::sites(&t.root).is_empty())
        {
            let places = windows.draws_parts.then_some(windows.places);
            crate::exec_core::mounts::Places::deliver(places, &mut policy);
        }
        let release = Release {
            plan: verified,
            session,
            policy: &projection.policy,
        };
        let mut admission = if projection.local.is_empty() && projection.whole.rows.is_empty() {
            None
        } else {
            let (viewer, display) = release.policy.session(session, 0, labels).ok()?;
            let class = |id| portable(super::cursor::resolved_class(&projection.classes, id)?);
            Some(
                release
                    .admission([viewer.clearance(), &display], class)
                    .ok()?,
            )
        };
        let mut admits = |entry: &ConfirmedRow| admission.as_mut().is_some_and(|a| a.admits(entry));
        let pins = subscription::visible_pins(projection.pins, &image);
        let rows = if !browser {
            // A row export checks direct editor copies against session
            // defaults and never receives durable singleton state.
            policy.inputs.retain(|_, field| {
                project && plan.relations[&field.relation].scope == Scope::PerSession
            });
            vec![]
        } else if installed.branch.is_some() && !project {
            let rows = local_rows(plan, &policy, &projection.local, admits);
            // A press that needs a row which the browser lacks waits for the server.
            policy.inputs.retain(|_, field| {
                plan.relations[&field.relation].scope == Scope::PerSession
                    || rows.iter().any(|row| row.relation == field.relation)
            });
            rows
        } else {
            // A mapped window can rename columns. Keep the storage key
            // only when the checked row released every stored value.
            let mut candidates = projection
                .local
                .into_iter()
                .map(|entry| (entry.row.id, entry))
                .collect::<BTreeMap<_, _>>();
            let mut confirmed = Vec::new();
            for (slot, output) in &image {
                for shown in &output.rows {
                    if let Some(entry) = candidates.remove(shown.id.as_bytes())
                        && admits(&entry)
                        && !entry.row.fields.is_empty()
                        && entry.row.fields.values().all(|v| {
                            shown.fields.iter().any(|(&field, f)| {
                                released_value(
                                    v,
                                    f.value.as_ref(),
                                    links.get(&(*slot, shown.id, field)),
                                )
                            })
                        })
                    {
                        confirmed.push(entry);
                    }
                }
            }
            if let Some(holds) = &mut holds {
                let whole = std::mem::take(&mut projection.whole);
                // A press can change this instance before the server knows of it.
                // A value that depends on the instance would then be out of date.
                let apart = has_world && !dependencies.contains(&policy.instance);
                let known = match holds.lookups().filter(|_| apart) {
                    Some((wishes, members)) => {
                        let (caller, display) = policy.session(session, 0, labels).ok()?;
                        let (bindings, authority) = Default::default();
                        let identity = &live.application.identity;
                        let evaluator = Evaluator::new(
                            verified, world, &caller, identity, &bindings, &authority,
                        );
                        lookups::Known::new(
                            &evaluator,
                            labels,
                            [caller.clearance(), &display],
                            &projection.home_inputs,
                            wishes.into_iter(),
                            &members,
                        )
                    }
                    None => Default::default(),
                };
                let held =
                    holds.deliver_read(plan, &policy, &mut image, whole, &known, &mut admits);
                let (held, looked_up) = held.ok()?;
                policy.looked_up = looked_up;
                policy.removed = holds.removed().to_vec();
                confirmed.retain(|entry| !holds.complete().contains(&entry.relation));
                confirmed.extend(held);
                policy.computed = holds.computed();
                let window = &self.destinations.borrow().window;
                policy.links = checked.as_ref().unwrap_or(window).addresses(holds);
            }
            // A finished view contains the fields that it shows. The row of an
            // input goes to the page only if the person may read all of it.
            policy.inputs.retain(|_, field| {
                plan.relations[&field.relation].scope == Scope::PerSession
                    || holds
                        .as_ref()
                        .is_some_and(|holds| holds.complete().contains(&field.relation))
            });
            confirmed
        };

        let mut used = policy.bindings.values().copied().collect::<BTreeSet<_>>();
        for r in &rows {
            used.insert(r.row.labels.existence);
            used.extend(r.row.field_labels.values());
            for f in r.row.fields.keys() {
                used.insert(*r.row.field_labels.get(f).unwrap_or(&r.row.labels.derived));
            }
        }
        used.remove(&0);
        let classes = used
            .into_iter()
            .map(|id| Some((id, portable(projection.classes.class_shape(id)?)?)))
            .collect::<Option<Vec<_>>>()?;
        if let Some(read) = projection.publication {
            drop(admission);
            read.finish(projection.classes);
        }
        // The choice of the confirmed rows above compares the full columns.
        if windows.draws_parts {
            views::empty_captures(plan, &mut image, labels);
        }
        let mut expiry = projection.provider_expiry;
        expiry.include(windows.expiry);
        expiry.include(ProviderExpiry::shown(plan, request.view, policy.time));
        Some(crate::exec_core::window::Rendered {
            missing_requests: projection
                .requests
                .map_or_else(Vec::new, |host| host.take_missing()),
            expiry,
            pins,
            holds,
            policy,
            classes,
            positions,
            image,
            rows,
            mounted_membership: windows.reads_membership,
            plans: windows.plans,
            providers: windows.providers,
        })
    }
}
impl Browser {
    fn mounts(&self) -> impl Iterator<Item = &State> {
        std::iter::once(&self.controls).chain(self.providers.values())
    }

    /// Whether an event left values that no frame has brought to the tab.
    pub(super) fn has_results(&self) -> bool {
        self.returned
            .lock()
            .is_ok_and(|results| !results.is_empty())
    }

    /// Takes the results that the session may hold. Each settles one event of
    /// this connection. A browser without a result replays the handler.
    fn take_results(&self, release: &Release<'_>) -> Option<Vec<client::SessionResult>> {
        let results = std::mem::take(&mut *self.returned.lock().ok()?);
        Some(
            results
                .into_iter()
                .filter(|result| matches!(release.may_hold(result), Ok(true)))
                .collect(),
        )
    }

    /// Releases the results alone, for a page whose rows wait for another
    /// space. A browser uses a result only in the frame that settles its event.
    /// It keeps the rows, the policy and the positions of its last delivery.
    pub(super) fn release_results(
        &self,
        sub: u32,
        peer: &Peer,
        tables: &mut Dictionaries,
        recipient: &mut Recipient,
        release: Release<'_>,
        positions: crate::protocol::Positions,
    ) -> Option<Vec<u8>> {
        let policy = self.policy.as_ref()?;
        let mut session = self.take_results(&release)?;
        // The browser checks them by the policy that it has.
        let release = Release { policy, ..release };
        session.retain(|result| matches!(release.may_hold(result), Ok(true)));
        if session.is_empty() {
            return None;
        }
        let frame = client::Frame {
            sequence: 1,
            plans: vec![],
            settlements: vec![],
            deltas: vec![client::ConfirmedDelta {
                session,
                subscription: sub,
                request_id: None,
                window: None,
                policy: None,
                space_position: positions.space,
                user_position: positions.user,
                edits: vec![],
            }],
        };
        encode_delta(
            &frame,
            &[],
            peer,
            tables,
            recipient,
            (sub, release),
            Default::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn release(
        &mut self,
        live: Option<&Live>,
        peer: &Peer,
        request_id: u32,
        tables: &mut Dictionaries,
        recipient: &mut Recipient,
        installed: &InstancePlan,
        assets: Option<&crate::http::PlanAssets>,
        release: Release<'_>,
        request: BrowserSubscription,
        rendered: &crate::exec_core::window::Rendered,
        delta: bool,
    ) -> Option<Vec<u8>> {
        let plan: &ExecutablePlan = &installed.plan;
        let session = release.session;
        let policy = &rendered.policy;
        let positions = rendered.positions;
        let window = request.window.clone();
        let sub = request.id;
        let rows = rendered.rows.clone();
        let classes = &rendered.classes;
        let image = &rendered.image;
        let current = rows
            .iter()
            .map(|r| (r.row.id, r.relation))
            .collect::<BTreeMap<_, _>>();
        let mut extra = vec![];
        for (hash, bytes) in &rendered.plans {
            if !self.held.contains(&hash.0) {
                extra.push(client::PlanBytes {
                    hash: *hash,
                    bytes: bytes.clone(),
                });
            }
        }
        let delivered = extra.iter().map(|e| e.hash.0).collect::<Vec<_>>();
        let bytes = if delta {
            let mut edits = vec![];
            for row in rows {
                if recipient
                    .confirmed(sub, &row.row.id)
                    .is_none_or(|old| old.row != row.row)
                {
                    edits.push(RowEdit::Put(Box::new(row)));
                }
            }
            for (&id, &relation) in &self.rows {
                if !current.contains_key(&id) {
                    edits.push(RowEdit::Remove { relation, id });
                }
            }
            let changed = self.window.as_ref() != Some(&window);
            let session = self.take_results(&release)?;
            let frame = client::Frame {
                sequence: 1,
                plans: extra,
                settlements: vec![],
                deltas: vec![client::ConfirmedDelta {
                    session,
                    subscription: sub,
                    request_id: changed.then_some(request_id),
                    window: changed.then(|| window.clone()),
                    policy: Some(policy.clone()),
                    space_position: positions.space,
                    user_position: positions.user,
                    edits,
                }],
            };
            let changes = views::diff_finished(recipient.views(sub)?, image, &policy.computed);
            self.unchanged = !changed
                && frame.plans.is_empty()
                && frame.deltas[0].edits.is_empty()
                && frame.deltas[0].session.is_empty()
                && changes.values().all(Vec::is_empty)
                && self.policy.as_mut().is_some_and(|old| {
                    old.time = policy.time;
                    old == policy
                });
            encode_delta(
                &frame,
                classes,
                peer,
                tables,
                recipient,
                (sub, release),
                [(sub, changes)].into(),
            )?
        } else {
            let mut plans = vec![];
            let mut seen = BTreeSet::new();
            let mut pending = vec![(installed.hash, plan)];
            let mut verified = vec![(installed.hash, installed.plan.installed.clone())];
            while let Some((hash, code)) = pending.pop() {
                if !seen.insert(hash) {
                    continue;
                }
                if !self.held.contains(&hash.0) {
                    plans.push(client::PlanBytes {
                        hash,
                        bytes: encode_executable(code).ok()?,
                    });
                }
                if !plan.sub_plans.is_empty() {
                    for link in code.sub_plans.values() {
                        if let SubPlanTarget::Plan { hash } = link.target {
                            let part = &assets?.entries.get(&hash)?.installed;
                            verified.push((hash, part.clone()));
                            pending.push((hash, part.verified().executable()));
                        }
                    }
                }
            }
            for entry in extra {
                if seen.insert(entry.hash) {
                    if let Some(part) = assets.and_then(|a| a.entries.get(&entry.hash)) {
                        verified.push((entry.hash, part.installed.clone()));
                    }
                    plans.push(entry);
                }
            }
            let first = client::First {
                sequence: 1,
                request_id,
                policy: policy.clone(),
                session: session.clone(),
                subscription: request,
                space_position: positions.space,
                user_position: positions.user,
                rows,
                plans,
            };
            // First paint is an optional cache of the client's render. The
            // checked baseline is still required if composition needs a mount
            // that has not yet been delivered on this connection.
            let paint = self.include_changes && installed.branch.is_none() && self.held.is_empty();
            let paint = paint.then_some(verified.as_slice());
            let mut checked = release
                .first_views(&first, &[], classes, paint, image.clone())
                .ok()?;
            let encoded = checked.encode_with(|checked| {
                peer.verified
                    .views
                    .first(checked, &|label| peer.verified.redact(label.clone()))
            })?;
            let ServerMessage::First(first) = ServerMessage::decode(&encoded).ok()? else {
                return None;
            };
            recipient.admit(&checked).ok()?;
            self.paint = first.changes;
            *tables = first.dictionaries;
            first.rows
        };
        // Session rows are derived locally from the released binding table.
        // The socket must recognize their keys when the browser echoes a draft.
        let session_inputs = policy
            .inputs
            .values()
            .filter(|field| plan.relations[&field.relation].scope == Scope::PerSession)
            .map(|field| {
                *client::session_key(policy.instance, field.relation, policy.partition)
                    .id
                    .as_bytes()
            })
            .collect();
        self.session_inputs = Some(session_inputs);
        self.policy = Some(policy.clone());
        self.held.extend(delivered);
        self.providers
            .retain(|key, _| rendered.providers.contains_key(key));
        if !self.detached {
            for (&key, &hash) in &rendered.providers {
                let live = live?;
                let mut mounts = live.application.mounts.borrow_mut();
                let state = mounts.get(peer, 0, key, hash).unwrap_or_default();
                mounts
                    .0
                    .insert((peer.id, 0, key, hash), Arc::downgrade(&state));
                self.providers.insert(key, state);
            }
        }
        self.rows = current;
        self.window = Some(window);
        Some(bytes)
    }
}

/// Checks and encodes the one delta of `frame`, and records what the recipient
/// then holds.
fn encode_delta(
    frame: &client::Frame,
    classes: &[(u32, Label)],
    peer: &Peer,
    tables: &mut Dictionaries,
    recipient: &mut Recipient,
    (sub, release): (u32, Release<'_>),
    changes: views::Frames,
) -> Option<Vec<u8>> {
    let releases = [(sub, release)].into();
    let checked = CheckedFrame::check_views(frame, classes, recipient, &releases, changes).ok()?;
    let bytes = peer
        .verified
        .views
        .frame(&checked, &|label| peer.verified.redact(label.clone()))?;
    let ServerMessage::Frame(mut frame) = ServerMessage::decode(&bytes).ok()? else {
        return None;
    };
    *tables = frame.dictionaries;
    *recipient = checked.into_recipient();
    Some(frame.deltas.pop()?.delta)
}

impl MountedSearch {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn image(
        &self,
        live: &Live,
        request: &BrowserSubscription,
        eval: &Evaluator,
        display: &commonfabric_core_kernel::Clearance,
        labels: &mut LabelDictionary,
        directory: bool,
        selected: Option<&BTreeSet<ViewId>>,
    ) -> Option<Result<views::Image, ReadFailure>> {
        let mut render = |evaluator: &Evaluator| {
            view_image(
                eval.plan(),
                request,
                evaluator,
                display,
                labels,
                directory,
                selected,
            )
        };
        if self.sites.is_empty() {
            return Some(render(eval));
        }
        live.reader
            .borrow_mut()
            .read(|snapshot| {
                let postings = commonfabric_core_exec::eval::postings::Postings {
                    snapshot,
                    sites: &self.sites,
                    expired: &Default::default(),
                    classes: &self.classes,
                };
                Ok(render(&eval.with_postings(&postings)))
            })
            .ok()
    }
}

fn count(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.first_chunk()?))
}

/// The directory publishes every changed subscription in one frame. Each
/// checked root contributes one policy and may reuse the same label classes.
/// New provider plans can enter several mounted windows in the same frame.
pub(in crate::directory) fn append_delta(
    tables: &mut Dictionaries,
    next: Dictionaries,
) -> Option<()> {
    if tables.identifiers.is_empty() {
        *tables = next;
        return Some(());
    }
    // A delta without rows leaves the policy of its subscription as it is.
    if next.identifiers.is_empty() {
        return merge_classes(tables, &next);
    }
    let policies = count(&tables.identifiers)?.checked_add(count(&next.identifiers)?)?;
    merge_classes(tables, &next)?;
    tables.identifiers[..4].copy_from_slice(&policies.to_le_bytes());
    tables.identifiers.extend(&next.identifiers[4..]);
    Some(())
}

/// Keeps the row bindings together and the mount ranges aligned with
/// their browser deltas when one commit reaches both kinds of subscription.
pub(in crate::directory) fn combine_deliveries(
    encoding: commonfabric_core_abi::ViewEncoding,
    batch: &mut crate::protocol::FrameMessage,
    engine: Option<crate::queue::FrameDelivery>,
    mut rows: crate::queue::FrameDelivery,
    policies: &mut Vec<std::ops::Range<usize>>,
) -> Option<()> {
    let mut engine_policies = None;
    if let Some(delivery) = engine {
        if batch.deltas.is_empty() {
            batch.dictionaries = delivery.dictionaries;
        } else {
            merge_classes(&mut batch.dictionaries, &delivery.dictionaries)?;
            engine_policies = Some(delivery.dictionaries.identifiers);
        }
        batch.deltas.extend(delivery.deltas);
    }
    let bindings = rows.dictionaries.identifiers;
    if batch.deltas.is_empty() {
        batch.dictionaries.identifiers = bindings;
    } else if engine_policies.is_some() || !bindings.is_empty() {
        let directory = batch.dictionaries.identifiers.as_slice();
        let tables = [Some(directory), engine_policies.as_deref()];
        let tables = tables.into_iter().flatten().filter(|t| !t.is_empty());
        let (identifiers, ranges) =
            encoding.join_frame_identifiers(&tables.collect::<Vec<_>>(), &bindings)?;
        batch.dictionaries.identifiers = identifiers;
        let table = &batch.dictionaries.identifiers;
        let range = |delta: &crate::protocol::SubscriptionDelta| {
            let id = delta.sub_id.to_le_bytes();
            let mut ranges = ranges.iter().cloned();
            let range = ranges.find(|range| table[range.clone()].starts_with(&id));
            range.unwrap_or_default()
        };
        *policies = batch.deltas.iter().map(range).collect();
    }
    if !rows.deltas.is_empty() {
        batch.deltas.append(&mut rows.deltas);
        policies.resize(batch.deltas.len(), 0..0);
    }
    Some(())
}

fn merge_classes(tables: &mut Dictionaries, next: &Dictionaries) -> Option<()> {
    fn merge(left: &mut Vec<u8>, right: &[u8], width: usize) -> Option<()> {
        if left == right {
            return Some(());
        }
        let mut classes = BTreeMap::new();
        for table in [left.as_slice(), right] {
            let mut rest = table.get(4..)?;
            for _ in 0..count(table)? {
                let id = rest.get(..width)?;
                let size = count(rest.get(width..)?)? as usize;
                let (entry, tail) = rest.split_at_checked(width + 4 + size)?;
                if classes
                    .insert(id, entry)
                    .is_some_and(|prior| prior != entry)
                {
                    return None;
                }
                rest = tail;
            }
            if !rest.is_empty() {
                return None;
            }
        }
        let mut labels = u32::try_from(classes.len()).ok()?.to_le_bytes().to_vec();
        for entry in classes.into_values() {
            labels.extend(entry);
        }
        *left = labels;
        Some(())
    }
    merge(&mut tables.labels, &next.labels, 4)?;
    merge(&mut tables.plans, &next.plans, 32)?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_store::binding::RowScope;

    #[test]
    fn prediction_requires_the_reference_to_have_a_released_destination() {
        let target = [9; 32];
        let value = Value::Ref(target);
        let shown = Value::Opaque(b"cf://example".to_vec());
        assert!(released_value(&value, Some(&shown), Some(&target)));
        assert!(!released_value(&value, Some(&shown), Some(&[8; 32])));
        assert!(!released_value(
            &value,
            Some(&Value::Opaque(vec![])),
            Some(&target)
        ));
    }

    #[test]
    fn a_row_is_left_out_with_every_row_that_leads_to_it() {
        let (plan, lock) = compile_links(
            r#"
import {pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = {items: Default<{title: string}[], []>};
export const Page = pattern((s: PatternState<State>) => ({count: s.items.length}));
"#,
        );
        let relation = RelationId(lock.relations.active["entry#Page.items"]);
        let field = FieldId(lock.fields[&relation.0].active["title"]);
        let mut policy = BrowserPolicy::default();
        policy
            .inputs
            .insert(InputId(1), FieldUse { relation, field });
        // Row 4 refers to something that is no row, such as an instance. Rows 5
        // and 6 refer to each other and to row 3, and rows 7 and 8 only to each
        // other.
        let targets: [&[u8]; 8] = [&[2], &[3], &[4], &[9], &[6], &[5, 3], &[8], &[7]];
        let rows: Vec<_> = (1..)
            .zip(targets)
            .map(|(id, targets)| {
                let targets = targets.iter().map(|&id| Some(Value::Ref([id; 32])));
                ConfirmedRow {
                    relation,
                    row: commonfabric_core_store::image::Row {
                        id: [id; 32],
                        fields: [(field.0, Value::Array(targets.collect()))].into(),
                        ..Default::default()
                    },
                }
            })
            .collect();
        for (withheld, expected) in [(0, (1..=8).collect()), (3, vec![4, 7, 8])] {
            let local = local_rows(&plan, &policy, &rows, |entry| entry.row.id[0] != withheld);
            let ids: Vec<_> = local.iter().map(|entry| entry.row.id[0]).collect();
            assert_eq!(ids, expected);
        }
    }

    fn compile_bundle(source: &str) -> commonfabric_core_compiler::CompiledPlan {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let compiled = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(bundle),
            ..
        } = compiled
        else {
            panic!("{compiled:?}")
        };
        *bundle
    }

    fn compile_links(source: &str) -> (ExecutablePlan, commonfabric_core_compiler::PlanLock) {
        let bundle = compile_bundle(source);
        (
            decode_executable(&bundle.plan_bytes).unwrap(),
            bundle.updated_lock,
        )
    }

    #[test]
    fn the_next_demand_read_checks_the_current_budget_interval() -> HostResult<()> {
        use commonfabric_core_exec::{Value as Data, outbox::derived::Site};

        let (plan, lock) = compile_links(
            r#"
import {pattern,generateText,type PatternState} from "@commonfabric/pattern-language";
export const Note=pattern((_s:PatternState<{}>)=>{
    const reply=generateText({prompt:"Note",maxRequests:2});
    return {status:reply.error??(reply.pending?"pending":"idle")};
});
"#,
        );
        let verified = commonfabric_core_verify::verify_plan(&plan)?;
        let identity = SpaceIdentity::new(&[7; 32]);
        let instance = [1; 32];
        let service = commonfabric_core_kernel::Recipient::Service;
        let mut effects = compose::model_registry(service)?;
        effects.set_paid([7; 32]);
        effects.limit_daily(crate::connectors::DailyLimits {
            people: 3,
            unattended: 1,
        });
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("space"))?;
        let creator = PrincipalId([1; 32]);
        store.set_member(
            commonfabric_core_store::members::Subject::Principal(creator),
            Some(commonfabric_core_store::schema::Role::Owner),
        )?;
        let roles = commonfabric_core_exec::roles::SpaceRoles::new(store.members());
        let classes = LabelStore::open(&store)?;
        let rule = *plan.rules.keys().next().unwrap();
        let site = Site::from_plan(&verified, instance, rule, "model")?;
        let view = ViewId(lock.views.active["entry#Note.status"]);
        let mut labels = LabelDictionary::new();
        let mut policy = BrowserPolicy {
            instance,
            ..Default::default()
        };
        let mut world =
            client::materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
        // One person used the call twice in the interval starting at 10 s. Each
        // person has a rate of their own. A request over the rate is kept with
        // the start of the next interval.
        let call = crate::connectors::Counted::Call(instance, site.call_site);
        use commonfabric_core_exec::roles::Payer;
        effects
            .rates()
            .add(call, Payer::Person(creator), (10_000, 11_000), 2);
        let other = PrincipalId([2; 32]);
        const DAILY: &str = "Budget: this space has used the 3 paid requests that people can \
                             cause in a day. More are possible from 00:00 UTC.";
        for (time, payer, status, end, held) in [
            (10, creator, "Budget", Some(10), Some(11_000)),
            (10, other, "pending", None, None),
            (11, creator, "pending", None, None),
            // The space has used its number for the day, so nobody can ask.
            (12, other, DAILY, Some(86_399), Some(86_400_000)),
        ] {
            if time == 12 {
                let day = crate::connectors::Counted::Day { unattended: false };
                let space = Payer::Visitors([3; 32]);
                effects.rates().add(day, space, (12_000, 86_400_000), 3);
            }
            policy.time = time;
            let (session, _) = policy.session(&link_member(1), 0, &labels).unwrap();
            let requests = std::rc::Rc::new(Requests::new(
                &verified,
                &policy,
                &classes,
                &session,
                &effects,
                Some(Askers {
                    roles: roles.clone(),
                    people: vec![creator],
                    payer: crate::connectors::Charge {
                        person: Payer::Person(payer),
                        space: [3; 32],
                        unattended: false,
                    },
                }),
            ));
            assert_eq!(requests.expiry().0, end);
            world.requests = Some(requests.clone());
            let query = plan.views[&view].query;
            let row = Evaluator::new(
                &verified,
                &world,
                &session,
                &identity,
                &Default::default(),
                &Default::default(),
            )
            .query(query, &[], &mut labels, 100000, &mut Default::default())
            .unwrap();
            let field = row.rows[0].fields().unwrap().values().next().unwrap();
            assert_eq!(*field.value, Data::Text(status.into()));
            let missing = requests.take_missing();
            let missing: Vec<_> = missing.iter().map(|m| (m.rule, m.held_until)).collect();
            assert_eq!(missing, [(rule, held)]);
        }
        Ok(())
    }

    struct FixedKey(commonfabric_core_exec::outbox::DerivedRequestKey);

    impl commonfabric_core_exec::requests::Host for FixedKey {
        fn key(
            &self,
            _: RuleId,
            _: &commonfabric_core_exec::outbox::native::Request,
            _: &mut LabelDictionary,
        ) -> Result<commonfabric_core_exec::outbox::DerivedRequestKey, &'static str> {
            Ok(self.0)
        }

        fn absent(
            &self,
            _: commonfabric_core_exec::requests::Asked,
            _: &World,
            _: &LabelDictionary,
        ) -> Result<(), std::borrow::Cow<'static, str>> {
            panic!("the response is stored")
        }

        fn unsettled(&self, _: commonfabric_core_exec::requests::Asked, _: bool) {}
    }

    #[test]
    fn direct_generation_exports_round_trip_through_the_client_image() {
        use commonfabric_core_exec::{
            Datum, Row, RowKey, Value as Data, outbox::DerivedRequestKey,
        };
        let (plan, lock) = compile_links(
            r#"
import {pattern,generateText,type PatternState} from "@commonfabric/pattern-language";
export const Note=pattern((_s:PatternState<{}>)=>{
    const reply=generateText({prompt:"hello"});
    return {suggestion:reply.result,error:reply.error};
});
"#,
        );
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let policy = BrowserPolicy::default();
        let (session, display) = policy.session(&link_member(1), 0, &labels).unwrap();
        let identity = SpaceIdentity::new(&[7; 32]);
        let id = *plan.rules.keys().next().unwrap();
        let key = DerivedRequestKey {
            instance: policy.instance,
            call_site: SiteId([1; 32]),
            digest: [2; 32],
            label_class: 0,
            freshness_bucket: 0,
        };
        for (state, bytes, name, expected) in [
            (1, r#"{"text":"yes"}"#, "suggestion", "yes"),
            (2, "Denied", "error", "Denied"),
            (1, r#"{"text":false}"#, "error", "Decode"),
        ] {
            let mut world =
                client::materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
            let public = labels.public();
            world.rows.insert(
                RowKey {
                    relation: RelationId(id.0),
                    id: Id::from_bytes(key.row_id(&identity)),
                },
                Row {
                    existence: public.clone(),
                    fields: [
                        (FieldId(8), Datum::new(Data::Int(state), public.clone())),
                        (
                            FieldId(10),
                            Datum::new(Data::Bytes(Bytes(bytes.into())), public.clone()),
                        ),
                    ]
                    .into(),
                },
            );
            world.requests = Some(std::rc::Rc::new(FixedKey(key)));
            let bindings = Default::default();
            let authority = Default::default();
            let eval = Evaluator::new(
                &verified, &world, &session, &identity, &bindings, &authority,
            );
            let view = ViewId(lock.views.active[&format!("entry#Note.{name}")]);
            let query = plan.views[&view].query;
            let output = eval
                .query(query, &[], &mut labels, 100000, &mut Default::default())
                .unwrap();
            let packed = views::pack(&eval, &display, view, &output, &mut labels).unwrap();
            let delivered =
                views::restore(&plan, &[((view, 0), packed)].into(), &mut labels).unwrap();
            let row = &delivered[&(query, 0)].as_ref().unwrap().rows[0];
            let field = row.fields().unwrap().values().next().unwrap();
            let Data::Some(inner) = &*field.value else {
                panic!("missing {name}")
            };
            assert_eq!(*inner.value, Data::Text(expected.into()));
        }
    }

    #[test]
    fn generation_status_round_trips_sparse_members_and_private_labels() {
        use commonfabric_core_exec::{Datum, Value as Data, requests::Reply};
        use commonfabric_core_kernel::Atom;
        let (plan, _) = compile_links(
            r#"
import {pattern,generateText,type PatternState} from "@commonfabric/pattern-language";
export const Note=pattern((_s:PatternState<{}>)=>({suggestion:generateText({prompt:"hello"}).result}));
"#,
        );
        let id = *plan.rules.keys().next().unwrap();
        let reply = plan.reply(id).unwrap();
        let ty = FieldType {
            ty: reply,
            optional: false,
            requires_integrity: None,
        };
        let mut labels = LabelDictionary::new();
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(link_member(1).principal)]],
                ..Default::default()
            })
            .unwrap();
        for label in [labels.public(), private] {
            for (pending, member) in [
                (true, None),
                (false, None),
                (false, Some((0, "Denied"))),
                (false, Some((2, "yes"))),
            ] {
                let state = match member {
                    None if pending => Reply::Pending,
                    None => Reply::Idle,
                    Some((0, text)) => Reply::Settled(Err(text.into())),
                    Some((_, text)) => Reply::Settled(Ok(Data::Text(text.into()))),
                };
                let datum = Datum::new(state.record(&plan, reply, &label), label.clone());
                let packed = views::Field::pack(&plan, &ty, &datum, &labels).unwrap();
                let restored = packed.restore(&plan, &ty, &mut labels).unwrap();
                assert_eq!(restored.label, label);
                let Data::Record(fields) = &*restored.value else {
                    panic!()
                };
                assert_eq!(*fields[&1].value, Data::Bool(pending));
                assert_eq!(fields.len(), 1 + usize::from(member.is_some()));
                assert!(fields.values().all(|v| v.label == label));
                if let Some((id, text)) = member {
                    assert_eq!(*fields[&id].value, Data::Text(text.into()));
                }
            }
        }
    }

    #[test]
    fn generation_status_wraps_explicit_optional_members_once() {
        use commonfabric_core_exec::{Datum, Value as Data, requests::Reply};
        let (mut plan, _) = compile_links(
            r#"
import {pattern,generateText,type PatternState} from "@commonfabric/pattern-language";
export const Note=pattern((_s:PatternState<{}>)=>({suggestion:generateText({prompt:"hello"}).result}));
"#,
        );
        let id = *plan.rules.keys().next().unwrap();
        let status = plan.reply(id).unwrap();
        // Exercise the explicit Optional schema as well as the compiler's sparse members.
        let optional = TypeId(plan.types.len() as u32);
        let TypeDef::Record { fields } = &mut plan.types[status.0 as usize] else {
            panic!()
        };
        let value = fields[&2].ty;
        for field in [0, 2] {
            fields.get_mut(&field).unwrap().ty = optional;
        }
        plan.types.push(TypeDef::Optional { value });
        let label = LabelDictionary::new().public();
        let text = Data::Text("yes".into());
        for (result, field, expected) in [
            (Ok(text.clone()), 2, "yes"),
            (Ok(Data::Some(Datum::new(text, label.clone()))), 2, "yes"),
            (Err("Denied".into()), 0, "Denied"),
            (Ok(Data::Bool(false)), 0, "Decode"),
        ] {
            let Data::Record(fields) = Reply::Settled(result).record(&plan, status, &label) else {
                panic!()
            };
            let Data::Some(inner) = &*fields[&field].value else {
                panic!()
            };
            assert_eq!(*inner.value, Data::Text(expected.into()));
        }
    }

    #[test]
    fn session_filters_select_distinct_pages_for_one_principal() {
        use commonfabric_core_store::schema::RelationKey;
        let (plan, lock) = compile_links(
            r#"
import {pattern,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type Item = {rank:number,key:number};
export const Feed=pattern((s:PatternState<{items:Default<Item[],[]>,selected:PerSession<Default<number,1>>}>)=>({
    page:s.items.filter(r=>r.key===s.selected).toSorted((a,b)=>b.rank-a.rank).slice(0,20)
}));
"#,
        );
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let root = ViewId(lock.views.active["entry#Feed.page"]);
        let relation = plan.interface.index_reads[&plan.views[&root].query].relation;
        let named = cursor::view(&plan, root, &[], Some(20), &Default::default()).unwrap();
        let load =
            cursor::loaded(&plan, Some(lock.to_json().unwrap().as_bytes()), named, None).unwrap();
        let window = &load.windows[&relation];
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let fields = &lock.fields[&relation.0].active;
        let instance = [2; 32];
        let mut store = Store::open_in_memory().unwrap();
        store.install_plan(&plan).unwrap();
        let indexes = store.indexes(key).unwrap();
        store
            .write(|w| {
                for n in [1, 2] {
                    let mut row = crate::exec_core::empty([n; 32], instance, 0, &indexes);
                    row.occurrence = Some(u64::from(n).to_be_bytes().to_vec());
                    row.fields
                        .insert(fields["rank"], Value::number(n as f64 * 11.));
                    row.fields.insert(fields["key"], Value::number(n as f64));
                    w.upsert(key, &row)?;
                }
                Ok(())
            })
            .unwrap();
        let mut classes = LabelStore::open(&store).unwrap();
        classes
            .write(&mut store, |tx| tx.intern_class(Label::default()))
            .unwrap();
        let mut labels = LabelDictionary::new();
        let mut policy = BrowserPolicy {
            instance,
            partition: 1,
            ..Default::default()
        };
        let mut inputs = vec![];
        bind_locked_inputs(
            &plan,
            &lock,
            &mut policy,
            &Default::default(),
            &mut inputs,
            &labels.public(),
        )
        .unwrap();
        let selected = &policy.inputs[&InputId(lock.exports.active["input:entry#Feed.selected"])];
        let request = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: instance.to_vec(),
            plan: verified.hash(),
            view: root,
            params: vec![],
            window: commonfabric_core_exec::subs::ViewWindow {
                after: None,
                count: Some(20),
            },
        };
        for n in [1, 2] {
            let member = BrowserSession {
                id: vec![n],
                ..link_member(1)
            };
            let (session, display) = policy.session(&member, 0, &labels).unwrap();
            let viewer = cursor::Viewer {
                store: &classes,
                clearance: &display,
                has_read_grant: false,
                grant: None,
            };
            let control = views::Field {
                wrapped: false,
                reason: None,
                value: Some(Value::number(n as f64)),
                labels: vec![Label::default()],
                references: Default::default(),
            };
            let controls = Controls::from([(selected.clone(), control)]);
            let controls = Arc::new(Mutex::new(controls.into()));
            let prefix = cursor::prefix(&plan, window, &policy, &inputs, &viewer);
            let page = prefix.as_ref().and_then(|prefix| {
                store
                    .read(|s| {
                        cursor::window_rows(
                            s,
                            &viewer,
                            key,
                            window,
                            0,
                            RowScope::space(instance),
                            prefix,
                        )
                    })
                    .unwrap()
            });
            let scan = || store.read(|s| s.scan_relation(key)).unwrap();
            let mut evaluate = |rows: Vec<commonfabric_core_store::binding::Row>| {
                let mut world = client::materialize(
                    &policy,
                    &plan,
                    inputs
                        .clone()
                        .into_iter()
                        .chain(rows.into_iter().map(|row| ConfirmedRow {
                            relation,
                            row: row.into(),
                        })),
                    &mut labels,
                    &Default::default(),
                )
                .unwrap();
                let complete = Default::default();
                apply_controls(
                    &controls,
                    &plan,
                    &policy,
                    &member,
                    &complete,
                    &mut world,
                    &mut labels,
                )
                .unwrap();
                let identity = SpaceIdentity::new(&[7; 32]);
                let bindings = Default::default();
                let authority = Default::default();
                let eval = Evaluator::new(
                    &verified, &world, &session, &identity, &bindings, &authority,
                );
                view_image(&plan, &request, &eval, &display, &mut labels, true, None).unwrap()
            };
            let full = evaluate(scan());
            let narrowed = evaluate(page.unwrap_or_else(scan));
            assert_eq!(narrowed, full);
            let rows = &narrowed[&(root, 0)].rows;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, Id::from_bytes([n; 32]));
        }
    }

    /// Each view selects with several tests. The rows that the index finds have
    /// to draw the same page, with the same labels, as all rows do. The labels
    /// of a list say something about rows that the page does not show.
    #[test]
    fn a_page_of_several_tests_is_the_page_of_all_rows() {
        use commonfabric_core_store::schema::{Index, RelationKey};
        let (plan, lock) = compile_links(
            r#"
import {pattern,type PatternState,type Default} from "@commonfabric/pattern-language";
type Item={room:string,rank:number,open:boolean,tag?:string,kind:"a"|"b"};
export const Feed=pattern((s:PatternState<{items:Default<Item[],[]>,room:Default<string,"x">,on:Default<boolean,true>}>)=>({
    open:s.items.filter(r=>r.room===s.room&&r.open).map(r=>r.rank),
    closed:s.items.filter(r=>!r.open&&r.kind==="a"&&r.room===s.room).map(r=>r.rank),
    untagged:s.items.filter(r=>r.tag===undefined&&r.room===s.room).map(r=>r.rank),
    tagged:s.items.filter(r=>r.tag===s.room).map(r=>r.rank),
    before:s.items.filter(r=>s.on&&r.room===s.room).map(r=>r.rank),
    after:s.items.filter(r=>r.room===s.room&&s.on&&r.open).map(r=>r.rank),
    partial:s.items.filter(r=>r.open).filter(r=>r.room===s.room).map(r=>r.rank),
    twice:s.items.filter(r=>r.room===s.room).filter(r=>r.open).map(r=>r.rank),
    top:s.items.filter(r=>r.room===s.room&&r.open).toSorted((a,b)=>b.rank-a.rank).slice(0,3).map(r=>r.rank),
    topBefore:s.items.filter(r=>s.on&&r.room===s.room).toSorted((a,b)=>b.rank-a.rank).slice(0,3).map(r=>r.rank),
}));
"#,
        );
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let relation = RelationId(lock.relations.active["entry#Feed.items"]);
        let definition = &plan.relations[&relation];
        let fields = &lock.fields[&relation.0].active;
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let instance = [2; 32];
        let member = link_member(1);
        let secret = Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(
                member.principal.clone(),
            )]],
            ..Default::default()
        };
        let mut seed = 7u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) % below
        };
        let mut narrowed = BTreeMap::new();
        for round in 0..24 {
            let mut store = Store::open_in_memory().unwrap();
            store.install_plan(&plan).unwrap();
            let mut classes = LabelStore::open(&store).unwrap();
            let private = classes
                .write(&mut store, |tx| tx.intern_class(secret.clone()))
                .unwrap();
            let indexes = store.indexes(key).unwrap();
            store
                .write(|w| {
                    for n in 0..12u64 {
                        let mut id = [0; 32];
                        id[..8].copy_from_slice(&n.to_be_bytes());
                        let mut row = crate::exec_core::empty(id, instance, 0, &indexes);
                        row.occurrence = Some(n.to_be_bytes().to_vec());
                        let mut text = |of: [&str; 2]| Value::text(&of[next(2) as usize].into());
                        row.fields.insert(fields["room"], text(["x", "y"]));
                        let tag = text(["x", "y"]);
                        row.fields.insert(fields["open"], Value::Bool(next(2) == 0));
                        // Only the last row reaches the private condition.
                        // None passes the final test of the filter.
                        if round == 4 {
                            let room = if n == 11 { "x" } else { "a" };
                            row.fields.insert(fields["room"], Value::text(&room.into()));
                            row.fields.insert(fields["open"], Value::Bool(false));
                        }
                        row.fields
                            .insert(fields["kind"], Value::Enum(next(2) as u32));
                        row.fields
                            .insert(fields["rank"], Value::number(next(5) as f64));
                        if next(2) == 0 {
                            row.fields.insert(fields["tag"], tag);
                        }
                        // Some rounds have only public rows.
                        let mut class = || {
                            if round % 4 != 0 && next(4) == 0 {
                                private
                            } else {
                                0
                            }
                        };
                        row.labels.existence = class();
                        for &field in fields.values() {
                            row.field_labels.insert(field, class());
                        }
                        for (index, visibility) in &mut row.visibility {
                            let columns = match index {
                                Index::Declared(id) => {
                                    match &definition.indexes[&SearchIndexId(*id)] {
                                        IndexDef::Ordered { keys } => keys.as_slice(),
                                        _ => &[],
                                    }
                                }
                                _ => &[],
                            };
                            let read = columns.iter().filter_map(|key| match key.column {
                                OrderColumn::Field { field } => Some(row.field_labels[&field.0]),
                                _ => None,
                            });
                            *visibility = read.fold(row.labels.existence, u32::max);
                        }
                        w.upsert(key, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
            let mut labels = LabelDictionary::new();
            let resolved = [
                (0, labels.public()),
                (private, labels.intern(secret.clone()).unwrap()),
            ];
            let resolved = resolved.into();
            let mut policy = BrowserPolicy {
                instance,
                ..Default::default()
            };
            let mut inputs = vec![];
            bind_locked_inputs(
                &plan,
                &lock,
                &mut policy,
                &Default::default(),
                &mut inputs,
                &labels.public(),
            )
            .unwrap();
            // With no matching room, the open rows still observe the private
            // selection. A closed row alone cannot represent this class.
            if round == 0 {
                let room = &policy.inputs[&InputId(lock.exports.active["input:entry#Feed.room"])];
                let input = inputs
                    .iter_mut()
                    .find(|r| r.relation == room.relation)
                    .unwrap();
                input
                    .row
                    .fields
                    .insert(room.field.0, Value::text(&"missing".into()));
                input.row.field_labels.insert(room.field.0, private);
            }
            let on = &policy.inputs[&InputId(lock.exports.active["input:entry#Feed.on"])];
            let row = inputs.iter_mut().find(|r| r.relation == on.relation);
            let row = &mut row.unwrap().row;
            row.fields.insert(on.field.0, Value::Bool(round % 3 != 0));
            if round == 4 {
                row.field_labels.insert(on.field.0, private);
            }
            let (session, display) = policy.session(&member, 0, &labels).unwrap();
            let viewer = cursor::Viewer {
                store: &classes,
                clearance: &display,
                has_read_grant: false,
                grant: None,
            };
            for (name, &view) in &lock.views.active {
                let root = ViewId(view);
                let projected = cursor::projected_windows(&plan);
                let named = cursor::view(&plan, root, &[], None, &projected).unwrap();
                let lock = lock.to_json().unwrap();
                let load = cursor::loaded(&plan, Some(lock.as_bytes()), named, None).unwrap();
                let window = load.windows.get(&relation).expect(name);
                let prefix = cursor::prefix(&plan, window, &policy, &inputs, &viewer).expect(name);
                let page = store
                    .read(|s| {
                        cursor::window_rows(
                            s,
                            &viewer,
                            key,
                            window,
                            0,
                            RowScope::space(instance),
                            &prefix,
                        )
                    })
                    .unwrap();
                let shared = store
                    .read(|s| cursor::configured_window(s, key, window, 0, &prefix))
                    .unwrap();
                let request = BrowserSubscription {
                    id: 1,
                    space: vec![1; 32],
                    instance: instance.to_vec(),
                    plan: verified.hash(),
                    view: root,
                    params: vec![],
                    window: Default::default(),
                };
                let mut evaluate = |rows: Vec<commonfabric_core_store::binding::Row>| {
                    let rows = rows.into_iter().map(|row| ConfirmedRow {
                        relation,
                        row: row.into(),
                    });
                    let rows = inputs.clone().into_iter().chain(rows);
                    let world =
                        client::materialize(&policy, &plan, rows, &mut labels, &resolved).unwrap();
                    let identity = SpaceIdentity::new(&[7; 32]);
                    let bindings = Default::default();
                    let authority = Default::default();
                    let eval = Evaluator::new(
                        &verified, &world, &session, &identity, &bindings, &authority,
                    );
                    view_image(&plan, &request, &eval, &display, &mut labels, true, None).unwrap()
                };
                let full = evaluate(store.read(|s| s.scan_relation(key)).unwrap());
                if round == 0 && name == "entry#Feed.partial"
                    || round == 4 && name == "entry#Feed.after"
                {
                    assert_eq!(full[&(root, 0)].existence, secret);
                    assert!(page.is_some() && shared.is_some());
                }
                for rows in [page, shared].into_iter().flatten() {
                    let loaded = narrowed.entry(name.clone()).or_insert(usize::MAX);
                    *loaded = rows.len().min(*loaded);
                    assert_eq!(evaluate(rows), full, "{name} in round {round}");
                }
            }
        }
        assert_eq!(narrowed.len(), lock.views.active.len(), "{narrowed:?}");
        assert!(narrowed.values().all(|&rows| rows < 6), "{narrowed:?}");
    }

    #[test]
    fn an_empty_configured_page_observes_the_confidential_filter() {
        check_page(Page::Empty);
    }

    #[test]
    fn a_self_listing_view_has_an_independent_twenty_row_window() {
        check_page(Page::Nested);
    }

    #[test]
    fn an_unwindowed_scan_still_reaches_the_intermediate_storage_limit() {
        check_page(Page::Scan);
    }

    #[derive(Clone, Copy)]
    enum Page {
        Empty,
        Nested,
        Scan,
    }

    fn check_page(case: Page) {
        use commonfabric_core_store::schema::RelationKey;
        let (mut plan, lock) = compile_links(
            r#"
import {pattern,type PatternState,type Default} from "@commonfabric/pattern-language";
type Item = {rank:number,key:number};
export const Feed=pattern((s:PatternState<{items:Default<Item[],[]>,selected:Default<number,1>}>)=>({
    thread:s.items.filter(r=>r.key===s.selected).toSorted((a,b)=>b.rank-a.rank),
    page:s.items.filter(r=>r.key===s.selected).toSorted((a,b)=>b.rank-a.rank).slice(0,20)
}));
"#,
        );
        let page = ViewId(lock.views.active["entry#Feed.page"]);
        let thread = ViewId(lock.views.active["entry#Feed.thread"]);
        let root = if matches!(case, Page::Empty) {
            page
        } else {
            thread
        };
        let query = plan.views[&root].query;
        let relation = plan.interface.index_reads[&query].relation;
        let count = if matches!(case, Page::Nested) { 1 } else { 20 };
        match case {
            Page::Empty => {}
            Page::Scan => {
                // The other query still owns the same physical index.
                plan.interface.index_reads.remove(&query);
            }
            Page::Nested => {
                let mut window = plan.queries[&plan.views[&page].query]
                    .nodes
                    .iter()
                    .find_map(|n| match &n.operator {
                        Operator::Window { spec, .. } => Some(spec.clone()),
                        _ => None,
                    })
                    .unwrap();
                window.anchor = WindowAnchor::Start;
                let item = TemplateId(1);
                plan.views.get_mut(&root).unwrap().template = Some(TemplateId(0));
                for (id, node) in [
                    (
                        TemplateId(0),
                        TemplateNode::List {
                            view: root,
                            item,
                            window,
                            key: plan.queries[&query].identity.clone(),
                        },
                    ),
                    (item, TemplateNode::Fragment { children: vec![] }),
                ] {
                    plan.templates.insert(
                        id,
                        TemplateDef {
                            view: root,
                            root: node,
                            holes: Default::default(),
                        },
                    );
                }
            }
        }
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let request = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: verified.hash(),
            view: root,
            params: vec![],
            window: commonfabric_core_exec::subs::ViewWindow {
                after: None,
                count: Some(count),
            },
        };
        let mut store = Store::open_in_memory().unwrap();
        store.install_plan(&plan).unwrap();
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let indexes = store.indexes(key).unwrap();
        let fields = &lock.fields[&relation.0].active;
        let value = Value::number(if matches!(case, Page::Empty) { 2. } else { 1. });
        let row = |n: u64| {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_be_bytes());
            let mut row = crate::exec_core::empty(id, [2; 32], 0, &indexes);
            row.occurrence = Some(n.to_be_bytes().to_vec());
            row.fields.insert(fields["rank"], Value::number(n as f64));
            row.fields.insert(fields["key"], value.clone());
            row
        };
        // Exceed the 32 MiB budget even at the minimum 256 bytes per scan row.
        let size = if matches!(case, Page::Scan) {
            131_073
        } else {
            20
        };
        for start in (1..=size).step_by(512) {
            store
                .write(|w| {
                    for n in start..=size.min(start + 511) {
                        w.upsert(key, &row(n))?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let member = link_member(1);
        let secret = Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(
                member.principal.clone(),
            )]],
            ..Default::default()
        };
        let mut labels = LabelDictionary::new();
        let classes = [(1, labels.intern(secret.clone()).unwrap())].into();
        let mut policy = BrowserPolicy::default();
        let mut inputs = vec![];
        bind_locked_inputs(
            &plan,
            &lock,
            &mut policy,
            &Default::default(),
            &mut inputs,
            &labels.public(),
        )
        .unwrap();
        let selected =
            policy.inputs[&InputId(lock.exports.active["input:entry#Feed.selected"])].clone();
        inputs
            .iter_mut()
            .find(|r| r.relation == selected.relation)
            .unwrap()
            .row
            .field_labels
            .insert(selected.field.0, 1);
        let named = cursor::view(&plan, root, &[], Some(count), &Default::default()).unwrap();
        let load = cursor::loaded(&plan, None, named, Some(&[])).unwrap();
        let mut evaluate = |narrow: bool| {
            let page = load
                .windows
                .get(&relation)
                .filter(|_| narrow)
                .and_then(|window| {
                    store
                        .read(|s| {
                            cursor::configured_window(s, key, window, 0, &[Some(Value::number(1.))])
                        })
                        .unwrap()
                });
            let rows = page.unwrap_or_else(|| store.read(|s| s.scan_relation(key)).unwrap());
            let world = client::materialize(
                &policy,
                &plan,
                inputs
                    .clone()
                    .into_iter()
                    .chain(rows.into_iter().map(|row| ConfirmedRow {
                        relation,
                        row: row.into(),
                    })),
                &mut labels,
                &classes,
            )
            .unwrap();
            let (viewer, display) = policy.session(&member, 0, &labels).unwrap();
            let identity = SpaceIdentity::new(&[7; 32]);
            let bindings = Default::default();
            let authority = Default::default();
            let eval = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
            view_image(&plan, &request, &eval, &display, &mut labels, true, None)
        };
        let full = evaluate(false);
        let narrowed = evaluate(true);
        match case {
            Page::Scan => {
                let expected = ReadFailure {
                    cause: commonfabric_core_exec::Refusal::Limit,
                    bound: Some((crate::protocol::call::Limit::ValueBytes, 32 * 1024 * 1024)),
                };
                assert_eq!(full.err(), Some(expected));
                assert_eq!(narrowed.err(), Some(expected));
            }
            Page::Empty => {
                for image in [full.unwrap(), narrowed.unwrap()] {
                    assert!(image[&(root, 0)].rows.is_empty());
                    assert_eq!(image[&(root, 0)].existence, secret);
                }
            }
            Page::Nested => {
                for image in [full.unwrap(), narrowed.unwrap()] {
                    assert_eq!(image[&(root, 0)].rows.len(), 1);
                    assert_eq!(image[&(root, 1)].rows.len(), 20);
                }
            }
        }
    }

    fn link_member(n: u8) -> BrowserSession {
        BrowserSession {
            id: vec![n],
            principal: did(&[n; 32]),
        }
    }

    #[test]
    fn a_press_can_compose_an_address_without_sending_it_in_the_view() {
        use commonfabric_core_abi::ViewEncoding;
        let (plan, lock) = compile_links(
            r#"
import {handler,pattern,UI,TITLE,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={name:Default<string,"Room">, saved:Default<string,"">};
const save=handler<{value:string},State>((e,s)=>{s.saved=e.value;});
export const Links=pattern((s:PatternState<State>)=>({
 [TITLE]:s.name,
 [UI]:<div>
 <button onClick={()=>save(s)({value:"https://example.org/"+s.name})}>Save</button>
 <a href={"https://example.org/"+s.name}>Room</a>
 <a href="https://example.org/open">Open</a>
 </div>
}));
"#,
        );
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let member = link_member(1);
        let mut labels = LabelDictionary::new();
        let mut policy = BrowserPolicy::default();
        let mut rows = vec![];
        bind_locked_inputs(
            &plan,
            &lock,
            &mut policy,
            &Default::default(),
            &mut rows,
            &labels.public(),
        )
        .unwrap();
        let world =
            client::materialize(&policy, &plan, rows, &mut labels, &Default::default()).unwrap();
        let (session, display) = policy.session(&member, 0, &labels).unwrap();
        let identity = SpaceIdentity::new(&[7; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let eval = || {
            Evaluator::new(
                &verified, &world, &session, &identity, &bindings, &authority,
            )
        };
        let request = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: verified.hash(),
            view: ViewId(lock.views.active["entry#Links.[UI]"]),
            params: vec![],
            window: Default::default(),
        };
        let mut image =
            view_image(&plan, &request, &eval(), &display, &mut labels, true, None).unwrap();
        views::check_window(eval(), &request, display, &image, &mut labels).unwrap();
        views::release_links(&plan, &member.principal, &mut image, |_| unreachable!());
        // A released and a withheld link share the row with the button.
        // Neither display encoding is a string that its argument can read.
        let delivered = views::restore(&plan, &image, &mut labels).unwrap();
        let view = &plan.views[&request.view];
        let row = &delivered[&(view.query, 0)].as_ref().unwrap().rows[0];
        let template = view.template.unwrap();
        let (_, binding) =
            commonfabric_core_exec::render::event_binding(&plan.templates[&template].root, &mut 0)
                .unwrap();
        let Some(commonfabric_core_ir::plan::EventArgument::Compute { function }) =
            binding.arguments.values().next()
        else {
            panic!("expected an argument computed on press");
        };
        let captured = eval()
            .event_capture(
                *function,
                template,
                Some(row),
                &mut labels,
                &mut Default::default(),
            )
            .unwrap();
        assert_eq!(
            *captured.value,
            commonfabric_core_exec::Value::Text("https://example.org/Room".into())
        );
        policy.inputs.clear();
        let release = Release {
            plan: &verified,
            session: &member,
            policy: &policy,
        };
        for encoding in [ViewEncoding::Base, ViewEncoding::Compact] {
            let bytes = link_bytes(&release, request.clone(), image.clone(), &[], encoding);
            assert!(contains(&bytes, "https://example.org/open"));
            assert!(!contains(&bytes, "https://example.org/Room"));
        }
    }

    #[test]
    fn t_label_42_link_release() {
        for (write, destination) in [
            ("s.bookmark=e.value;", "<a href={s.bookmark}>Bookmark</a>"),
            ("s.copy=e.value;", "<a href={s.copy}>Copy</a>"),
            (
                r#"s.bookmarks.push({url:e.value,label:"Saved"});"#,
                "{s.bookmarks.map(b=><a href={b.url}>{b.label}</a>)}",
            ),
        ] {
            check_link_copy(write, destination, LinkSource::TYPED, LinkOutcome::Direct);
        }
    }

    #[test]
    fn t_label_42_unrelated_conditional_preserves_literal_links() {
        check_link_copy(
            "s.bookmark=e.value;",
            r#"<span>{s.flag ? "Open" : "Closed"}</span><a href={s.bookmark}>Bookmark</a>"#,
            LinkSource::TYPED,
            LinkOutcome::Direct,
        );
    }

    #[test]
    fn t_label_42_a_view_can_choose_between_typed_links() {
        for (write, destination) in [
            (
                "s.bookmark=e.value;",
                r#"<a href={s.flag ? "" : s.bookmark}>Bookmark</a>"#,
            ),
            (
                r#"s.bookmarks.push({url:e.value,label:"Saved"});"#,
                r#"<a href={s.bookmarks.at(0)?.url ?? ""}>First</a>"#,
            ),
        ] {
            check_link_copy(write, destination, LinkSource::TYPED, LinkOutcome::Direct);
        }
    }

    /// The mark belongs to the call and not to the verb: a control of the page
    /// filled in the text, or a caller supplied it.
    #[test]
    fn t_label_42_a_press_on_an_exported_verb_marks_its_text_and_a_call_does_not() {
        let link = "<a href={s.bookmark}>Bookmark</a>";
        for (exported, from_view, outcome) in [
            (true, true, LinkOutcome::Direct),
            (true, false, LinkOutcome::Withheld),
            (false, false, LinkOutcome::Withheld),
        ] {
            let source = LinkSource {
                exported,
                from_view,
                private: false,
            };
            check_link_copy("s.bookmark=e.value;", link, source, outcome);
        }
    }

    #[test]
    fn t_label_42_a_typed_text_keeps_its_mark_until_code_computes_another() {
        let link = "<a href={s.bookmark}>Bookmark</a>";
        for write in [
            "if(s.flag) return; s.bookmark=e.value;",
            r#"const url=e.value.trim(); if(url!=="") s.bookmark=url;"#,
            "s.bookmark=e.value.trimStart().trimEnd();",
            r#"s.bookmark=s.secret==="secret"?e.value:s.composed;"#,
            r#"for(const url of ["https://example.org/first",e.value]) s.bookmark=url;"#,
            "s.bookmark=either(s.flag,s.composed,e.value);",
        ] {
            check_link_copy(write, link, LinkSource::TYPED, LinkOutcome::Direct);
        }
        for write in [
            r#"s.bookmark=e.value+"";"#,
            "s.bookmark=e.value.slice(0);",
            "s.bookmark=e.value.toLowerCase();",
            r#"s.bookmark=e.value.trim()+"";"#,
            "s.bookmark=`${e.value}`;",
            r#"s.bookmark=either(s.flag,s.composed,e.value.replace("a","b"));"#,
        ] {
            check_link_copy(write, link, LinkSource::TYPED, LinkOutcome::Withheld);
        }
    }

    #[test]
    fn t_label_42_an_optional_field_keeps_the_mark_of_a_typed_text() {
        check_link_copy(
            "s.maybe=e.value.trim();",
            "{s.maybe===undefined ? <i>None</i> : <a href={s.maybe}>Bookmark</a>}",
            LinkSource::TYPED,
            LinkOutcome::Direct,
        );
    }

    /// What decided a choice adds its limits to the address (LABEL-116). The
    /// address keeps the mark, and it opens for the one person who may read it.
    #[test]
    fn t_label_42_a_choice_between_typed_addresses_has_the_limits_of_what_chose() {
        let source = LinkSource {
            private: true,
            ..LinkSource::TYPED
        };
        for write in [
            r#"s.bookmark=s.secret==="secret"?e.value:s.composed;"#,
            r#"s.bookmark=(s.secret==="secret"?e.value:s.composed).trim();"#,
        ] {
            let link = "<a href={s.bookmark}>Bookmark</a>";
            check_link_copy(write, link, source, LinkOutcome::Direct);
        }
    }

    /// Recording an edit's author preserves the direct input mark. The mark
    /// alone cannot meet a separate integrity requirement.
    #[test]
    fn t_label_42_typed_text_keeps_its_mark_on_an_authored_field_but_needs_required_evidence() {
        check_link_copy(
            "s.authField=e.value;",
            "<a href={s.authField}>Auth</a>",
            LinkSource::TYPED,
            LinkOutcome::Direct,
        );
        check_link_copy(
            "s.required=e.value;",
            "<a href={s.required}>Required</a>",
            LinkSource::TYPED,
            LinkOutcome::MissingIntegrity,
        );
    }

    #[derive(Clone, Copy)]
    enum LinkOutcome {
        Direct,
        Withheld,
        MissingIntegrity,
    }

    /// How the event reached the handler that stores the address.
    #[derive(Clone, Copy)]
    struct LinkSource {
        exported: bool,
        from_view: bool,
        /// Only the viewer may read `s.secret` and the fields that depend on it.
        private: bool,
    }

    impl LinkSource {
        const TYPED: Self = Self {
            exported: false,
            from_view: true,
            private: false,
        };
    }

    fn check_link_copy(write: &str, destination: &str, by: LinkSource, outcome: LinkOutcome) {
        use commonfabric_core_exec::{Datum, Value as V, runtime::apply_rows};
        use commonfabric_core_kernel::{Atom, ExternalIngest, IntegrityAtom};
        let source = r#"
import {handler,pattern,UI,type PatternState,type Default,type AuthoredByCurrentUser,type WriteAuthorizedBy,type RequiresIntegrity,type CurrentPrincipal} from '@commonfabric/pattern-language';
type State = {
 flag:Default<boolean,false>; secret:Default<string,"secret">; bookmark:string; composed:string; selected:string;
 attested:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof save>>;
 copy:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof save>>;
 authField:AuthoredByCurrentUser<string>;
 required:RequiresIntegrity<string,readonly [{kind:"authored-by";subject:CurrentPrincipal}]>;
 bookmarks:Default<{url:string;label:string}[],[]>; maybe?:string;
};
const either=(first:boolean,a:string,b:string):string=>first?a:b;
const save=handler<{value:string},State>((e,s)=>{
 WRITE
 s.composed="https://x.test/"+s.secret;
 s.selected=s.secret==="secret"?e.value:"https://example.org/other";
 s.attested="https://x.test/"+s.secret;
});
export const Links=pattern((s:PatternState<State>)=>({
 EXPORT
 [UI]:<div>
 <input onInput={save(s)}/>
 <a href="https://example.org/">Site</a>
 <a href="mailto:team@example.org">Email</a>
 <a href="tel:+15550123">Call</a>
 DESTINATION
 <a href={s.composed}>Composed</a>
 <a href={s.selected}>Selected</a>
 <a href={s.attested}>Attested</a>
 </div>
}));
"#
        .replace("WRITE", write)
        .replace("DESTINATION", destination)
        .replace("EXPORT", if by.exported { "save:save(s)," } else { "" });
        let member = link_member(1);
        let source = if by.private {
            let private = format!(
                r#"type Private<T>=Confidential<T,readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:"{}"}}]>;
type State = {{"#,
                member.principal
            );
            source
                .replacen("import {", "import {type Confidential,", 1)
                .replace("type State = {", &private)
                .replace(
                    r#"Default<string,"secret">"#,
                    r#"Private<Default<string,"secret">>"#,
                )
                .replace("bookmark:string", "bookmark:Private<string>")
                .replace("composed:string", "composed:Private<string>")
                .replace("selected:string", "selected:Private<string>")
                .replace(r#" s.attested="https://x.test/"+s.secret;"#, "")
                .replace(" <a href={s.attested}>Attested</a>\n", "")
        } else {
            source
        };
        let (plan, lock) = compile_links(&source);
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let identity = SpaceIdentity::new(&[7; 32]);
        let mut labels = LabelDictionary::new();
        let only = Label {
            confidentiality: vec![vec![Atom::User(member.principal.clone())]],
            ..Label::default()
        };
        let classes = [(1, labels.intern(only.clone()).unwrap())].into();
        let mut policy = BrowserPolicy::default();
        let mut rows = vec![];
        bind_locked_inputs(
            &plan,
            &lock,
            &mut policy,
            &Default::default(),
            &mut rows,
            &labels.public(),
        )
        .unwrap();
        for (&id, def) in &plan.policies {
            policy
                .bindings
                .insert(id, u32::from(!def.confidentiality.clauses.is_empty()));
            if def.integrity != IntegrityExpr::None {
                let floor = integrity_floor(&def.integrity, &member.principal).unwrap();
                policy.floors.insert(id, floor);
            }
        }
        let (session, display) = policy.session(&member, 0, &labels).unwrap();
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let (&handler, definition) = plan.handlers.iter().next().unwrap();
        let request = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: vec![2; 32],
            plan: verified.hash(),
            view: ViewId(lock.views.active["entry#Links.[UI]"]),
            params: vec![],
            window: Default::default(),
        };
        assert!(verified.person_input(handler, FieldId(0)));
        for channel in ["person", "engine", "connector", "model", "forwarded"] {
            let mut world =
                client::materialize(&policy, &plan, rows.clone(), &mut labels, &classes).unwrap();
            let mut eval = Evaluator::new(
                &verified, &world, &session, &identity, &bindings, &authority,
            );
            if channel == "person" {
                eval.origin = commonfabric_core_exec::eval::EventOrigin::Session;
                eval.from_view = by.from_view;
            }
            let source = if matches!(channel, "person" | "engine" | "forwarded") {
                event::authored(PrincipalId([1; 32]))
            } else if channel == "model" {
                Label {
                    integrity: vec![IntegrityAtom::PolicyCertified {
                        policy_id: "model".into(),
                        enforcer: None,
                    }],
                    ..Default::default()
                }
            } else {
                Label {
                    integrity: vec![IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                        channel: channel.into(),
                        audience: member.principal.clone(),
                        received_at: "1".into(),
                        value_digest: "abc".into(),
                    })],
                    ..Default::default()
                }
            };
            let label = labels.intern(source).unwrap();
            let url = format!("https://example.org/{channel}");
            // Spaces around an address do not belong to it.
            let input = Datum::new(V::Text(format!(" {url} ").as_str().into()), label.clone());
            let root = if channel == "forwarded" {
                labels.public()
            } else {
                label
            };
            let mut args = vec![Datum::new(V::Record([(0, input)].into()), root)];
            for &id in definition.state.values() {
                args.push(eval.input(id, &mut labels).unwrap());
            }
            let released = match outcome {
                LinkOutcome::Direct => channel == "person",
                LinkOutcome::Withheld => false,
                LinkOutcome::MissingIntegrity => {
                    use commonfabric_core_exec::runtime::RunFault;
                    let run = eval
                        .trace_handler(handler, args.clone(), 1, &mut labels, 1_000_000)
                        .unwrap();
                    let fault = run.result.unwrap_err().fault;
                    assert!(matches!(fault, RunFault::WriteRefused(_)), "{fault:?}");
                    assert_eq!(
                        eval.handler(handler, args, 1, &mut labels, 1_000_000),
                        Err(commonfabric_core_exec::Refusal::Refused)
                    );
                    return;
                }
            };
            let changes = eval
                .handler(handler, args, 1, &mut labels, 1_000_000)
                .unwrap();
            apply_rows(&mut world, &changes, &1u32.to_le_bytes());
            if by.private {
                let field = FieldId(
                    lock.fields
                        .values()
                        .find_map(|f| f.active.get("bookmark").copied())
                        .unwrap(),
                );
                let stored = world
                    .rows
                    .values()
                    .find_map(|row| row.fields.get(&field))
                    .unwrap();
                let stored = labels.resolve(&stored.label).unwrap();
                assert_eq!(stored.confidentiality(), only.confidentiality);
                assert_eq!(
                    stored
                        .integrity()
                        .iter()
                        .any(commonfabric_core_kernel::links::is_direct_event),
                    released
                );
            }
            let eval = Evaluator::new(
                &verified, &world, &session, &identity, &bindings, &authority,
            );
            let mut image =
                view_image(&plan, &request, &eval, &display, &mut labels, true, None).unwrap();
            views::check_window(eval, &request, display.clone(), &image, &mut labels).unwrap();
            views::release_links(&plan, &member.principal, &mut image, |_| unreachable!());
            let mut actual = vec![];
            for output in image.values() {
                for row in &output.rows {
                    for field in row.fields.values() {
                        if let Some(Value::Opaque(bytes)) = &field.value {
                            actual.push(String::from_utf8(bytes.clone()).unwrap());
                        }
                    }
                }
            }
            actual.sort();
            // Code composed `composed` and `attested`. It chose `selected` between a typed
            // address and its own.
            let selected = channel == "person" && by.from_view;
            let mut expected = vec![
                "https://example.org/".to_owned(),
                "mailto:team@example.org".to_owned(),
                "tel:+15550123".to_owned(),
                if released { url.clone() } else { String::new() },
                if selected { url.clone() } else { String::new() },
                String::new(),
            ];
            if !by.private {
                expected.push(String::new());
            }
            expected.sort();
            assert_eq!(actual, expected, "{channel}");
            let mut projected = policy.clone();
            projected.inputs.clear();
            let table = [(1, only.clone())];
            let bytes = link_bytes(
                &Release {
                    plan: &verified,
                    session: &member,
                    policy: &projected,
                },
                request.clone(),
                image,
                if by.private { &table } else { &[] },
                commonfabric_core_abi::ViewEncoding::Base,
            );
            assert_eq!(contains(&bytes, &url), released || selected, "{channel}");
            assert!(!contains(&bytes, "https://x.test/secret"));
            assert!(contains(&bytes, "mailto:team@example.org"));
            assert!(contains(&bytes, "tel:+15550123"));
        }
    }

    fn link_bytes(
        release: &Release<'_>,
        subscription: BrowserSubscription,
        image: views::Image,
        labels: &[(u32, Label)],
        encoding: commonfabric_core_abi::ViewEncoding,
    ) -> Vec<u8> {
        let first = client::First {
            sequence: 1,
            request_id: 1,
            space_position: 1,
            user_position: Some(1),
            policy: release.policy.clone(),
            session: release.session.clone(),
            subscription,
            rows: vec![],
            plans: vec![client::PlanBytes {
                hash: release.plan.hash(),
                bytes: encode_executable(release.plan.executable()).unwrap(),
            }],
        };
        let checked = release
            .first_views(&first, &[], labels, Some(&[]), image)
            .unwrap();
        encoding.first(&checked, &Label::clone).unwrap()
    }

    fn contains(bytes: &[u8], s: &str) -> bool {
        let text = s
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        bytes.windows(s.len()).any(|w| w == s.as_bytes())
            || bytes.windows(text.len()).any(|w| w == text)
    }

    #[test]
    fn a_first_view_goes_without_changes_that_the_server_cannot_make_or_encode() {
        use commonfabric_core_ir::plan::executable_hash;
        use commonfabric_core_verify::InstalledPlan;
        let (plan, lock) = compile_links(
            r#"
import {pattern,UI,exchangeRule,exchangeRules,THIS_POLICY,type PolicyOf,type Confidential,type PatternState} from '@commonfabric/pattern-language';
export const release=exchangeRule({
 appliesTo:THIS_POLICY,
 pre:{integrity:[{
  type:"https://commonfabric.org/cfc/atom/TransformedBy",
  identity:{kind:"verified",moduleIdentity:THIS_POLICY.moduleIdentity,symbol:"tally"}
 }]},
 post:{dropClause:true}
});
export const rules=exchangeRules([release]);
export const tally=(x:string):string=>x;
type State={secret:Confidential<string,readonly [PolicyOf<typeof rules>]>};
export const Page=pattern((s:PatternState<State>)=>({
 result:tally(s.secret),
 [UI]:<p>Hello</p>
}));
"#,
        );
        let hash = executable_hash(&plan).unwrap();
        let install = || InstalledPlan::from_executable(plan.clone(), hash).unwrap();
        let operations: Vec<_> = plan
            .interface
            .transformations
            .values()
            .map(|operation| operation.binding)
            .collect();
        let mut endorsed = install();
        endorsed.endorse_operations(hash, &operations).unwrap();
        assert!(endorsed.endorses_operations());
        let [endorsed, installed] = [endorsed, install()].map(client::SharedPlan::new);

        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let member = link_member(1);
        let policy = BrowserPolicy {
            policy_space: Some([1; 32]),
            ..Default::default()
        };
        let mut labels = LabelDictionary::new();
        let world =
            client::materialize(&policy, &plan, vec![], &mut labels, &Default::default()).unwrap();
        let identity = SpaceIdentity::new(&[7; 32]);
        let (viewer, display) = policy.session(&member, 0, &labels).unwrap();
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let eval = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let subscription = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: policy.instance.to_vec(),
            plan: hash,
            view: ViewId(lock.views.active["entry#Page.[UI]"]),
            params: vec![],
            window: Default::default(),
        };
        let image = view_image(
            &plan,
            &subscription,
            &eval,
            &display,
            &mut labels,
            true,
            None,
        )
        .unwrap();
        let release = Release {
            plan: &verified,
            session: &member,
            policy: &policy,
        };
        let first = |plans| client::First {
            sequence: 1,
            request_id: 1,
            space_position: 1,
            user_position: Some(1),
            policy: policy.clone(),
            session: member.clone(),
            subscription: subscription.clone(),
            rows: vec![],
            plans,
        };

        // A browser endorses nothing. The server therefore takes such a plan
        // from the message, as the browser does, and not from its own store.
        let bytes = client::PlanBytes {
            hash,
            bytes: encode_executable(&plan).unwrap(),
        };
        let [without, with] = [first(vec![]), first(vec![bytes])];
        for (message, plan, drawn) in [
            (&without, &installed, true),
            (&without, &endorsed, false),
            (&with, &endorsed, true),
        ] {
            let paint = [(hash, plan.clone())];
            let checked = release
                .first_views(message, &[], &[], Some(&paint), image.clone())
                .unwrap();
            assert_eq!(checked.parts().3.is_some(), drawn);
        }

        let mut drawn = release
            .first_views(&with, &[], &[], Some(&[]), image.clone())
            .unwrap();
        let whole = drawn.encode_with(commonfabric_core_abi::encode_first);
        let plain = release.first_views(&with, &[], &[], None, image).unwrap();
        let plain = commonfabric_core_abi::encode_first(&plain).unwrap();
        assert_ne!(whole.as_ref(), Some(&plain));
        // An encoder that has no room for the changes.
        let small = drawn.encode_with(|first| {
            let changes = first.parts().3;
            changes
                .is_none()
                .then(|| commonfabric_core_abi::encode_first(first))?
        });
        assert_eq!(small, Some(plain));
        assert_eq!(drawn.encode_with(|_| None::<Vec<u8>>), None);
    }

    #[test]
    fn a_failed_link_keeps_the_reason_it_has_no_address() {
        let (plan, lock) = compile_links(
            r#"
import {pattern,UI,type PatternState,type Default} from '@commonfabric/pattern-language';
type State={pages:Default<{name:string}[],[]>};
const address=(n:number):string=>{ if(n<0) throw new Error("negative"); return `https://example.org/${n}`; };
export const Links=pattern((s:PatternState<State>)=>({
 [UI]:<div><a href={address(s.pages.length-1)}>Last</a><a href={address(s.pages.length)}>Next</a></div>
}));
"#,
        );
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let policy = BrowserPolicy::default();
        let world =
            client::materialize(&policy, &plan, vec![], &mut labels, &Default::default()).unwrap();
        let identity = SpaceIdentity::new(&[7; 32]);
        let (viewer, display) = policy.session(&link_member(2), 0, &labels).unwrap();
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let eval = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let view = ViewId(lock.views.active["entry#Links.[UI]"]);
        let request = BrowserSubscription {
            id: 1,
            space: vec![1; 32],
            instance: policy.instance.to_vec(),
            plan: verified.hash(),
            view,
            params: vec![],
            window: Default::default(),
        };
        let mut image =
            view_image(&plan, &request, &eval, &display, &mut labels, true, None).unwrap();
        let viewer = &link_member(2).principal;
        views::release_links(&plan, viewer, &mut image, |_| None);
        let mut links: Vec<_> = plan
            .templates
            .values()
            .filter(|t| t.view == view)
            .flat_map(|t| t.holes.values())
            .filter(|h| h.sink == SinkClass::OutsideLink)
            .map(|h| &image[&(view, 0)].rows[0].fields[&h.field.0])
            .map(|field| (field.reason, field.value.is_some()))
            .collect();
        links.sort_by_key(|(reason, _)| reason.is_none());
        assert_eq!(
            links,
            [(Some(UnavailableReason::Error), false), (None, true)]
        );
    }

    #[test]
    fn t_label_42_two_members_receive_only_readable_list_destinations() {
        let (mut plan, lock) = compile_links(&r#"
import {pattern,UI,type PatternState,type Default,type PerUser,type Confidential} from '@commonfabric/pattern-language';
type Private=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State={
  bookmarks:Default<{label:string;url:Confidential<string,Private>}[],[]>;
  personal:PerUser<Default<{url:string}[],[]>>;
  hidden:Confidential<Default<{name:string}[],[]>,Private>;
};
export const Links=pattern((s:PatternState<State>)=>({
 [UI]:<div>
 <a href="bad">Invalid</a>
 {s.bookmarks.map(b=><a href={b.url}>{b.label}</a>)}
 {s.personal.map(b=><a href={b.url}>Personal</a>)}
 <a href={s.hidden.at(0)}>Private list</a>
 <a href={s.bookmarks.at(s.hidden.length-1)}>Public target</a>
 </div>
}));
"#.replace("OWNER", &link_member(1).principal));
        // The program on the device shows a draft before anything is sent, so
        // whoever may read its address gets it.
        for shared in ["https://private.test/shared", "mailto:shared@private.test"] {
            check_list_delivery(&plan, &lock, shared);
        }
        // The same unary projection also admits the simpler Map operator.
        let mut changed = false;
        for query in plan.queries.values_mut() {
            let op = &mut query.nodes[query.output.node.0 as usize].operator;
            if let Operator::Project {
                from,
                function,
                sources,
                arguments,
                first: false,
                filter: false,
            } = op
                && sources.is_empty()
                && arguments.is_empty()
            {
                *op = Operator::Map {
                    from: from.clone(),
                    function: *function,
                    sub_key: None,
                };
                changed = true;
            }
        }
        assert!(changed);
        for shared in ["https://private.test/shared", "mailto:shared@private.test"] {
            check_list_delivery(&plan, &lock, shared);
        }
    }

    fn check_list_delivery(
        plan: &ExecutablePlan,
        lock: &commonfabric_core_compiler::PlanLock,
        address: &str,
    ) {
        use commonfabric_core_exec::{Datum, Row, RowKey, Value as V};
        let verified = commonfabric_core_verify::verify_plan(plan).unwrap();
        let mut labels = LabelDictionary::new();
        let policy = BrowserPolicy::default();
        let mut world =
            client::materialize(&policy, plan, vec![], &mut labels, &Default::default()).unwrap();
        let identity = SpaceIdentity::new(&[7; 32]);
        let key = |scope, count, id| RowKey {
            relation: *plan
                .relations
                .iter()
                .find(|(_, r)| r.scope == scope && r.fields.len() == count)
                .unwrap()
                .0,
            id: Id::from_bytes([id; 32]),
        };
        let shared = key(Scope::PerSpace, 2, 8);
        let target = key(Scope::PerSpace, 1, 9);
        let private = key(Scope::PerUser, 1, 10);
        let direct = labels
            .intern(Label {
                integrity: vec![commonfabric_core_exec::runtime::direct_event(
                    link_member(1).principal,
                )],
                ..Label::default()
            })
            .unwrap();
        let row = |key: &RowKey, values: &[(&str, &str)]| Row {
            existence: labels.public(),
            fields: values
                .iter()
                .map(|(name, value)| {
                    let id = FieldId(lock.fields[&key.relation.0].active[*name]);
                    let label = if value.starts_with("https:") {
                        direct.clone()
                    } else {
                        labels.public()
                    };
                    (id, Datum::new(V::Text((*value).into()), label))
                })
                .collect(),
        };
        const PERSONAL: &str = "https://private.test/personal";
        const ADDRESS: &str = "public-target-address";
        world.rows.insert(
            shared.clone(),
            row(&shared, &[("label", "Public label"), ("url", address)]),
        );
        world
            .rows
            .insert(target.clone(), row(&target, &[("name", "Target")]));
        let mut other = world.clone();
        other
            .rows
            .insert(private.clone(), row(&private, &[("url", PERSONAL)]));
        other
            .partitions
            .insert(private.clone(), 1u32.to_le_bytes().to_vec());
        let mut deliver = |world: &World, n: u8, extra_access: bool| {
            let member = link_member(n);
            let mut policy = BrowserPolicy {
                partition: n.into(),
                instance: [3; 32],
                ..Default::default()
            };
            if extra_access {
                policy
                    .access
                    .facts
                    .push(commonfabric_core_kernel::Atom::User(
                        link_member(1).principal,
                    ));
            }
            let (viewer, display) = policy.session(&member, 0, &labels).unwrap();
            let bindings = BTreeMap::new();
            let authority = BTreeMap::new();
            let eval = Evaluator::new(&verified, world, &viewer, &identity, &bindings, &authority);
            let request = BrowserSubscription {
                id: 1,
                space: vec![1; 32],
                instance: policy.instance.to_vec(),
                plan: verified.hash(),
                view: ViewId(lock.views.active["entry#Links.[UI]"]),
                params: vec![],
                window: Default::default(),
            };
            let mut image =
                view_image(plan, &request, &eval, &display, &mut labels, true, None).unwrap();
            views::check_window(eval, &request, display, &image, &mut labels).unwrap();
            let mut resolved = vec![];
            views::release_links(plan, &member.principal, &mut image, |id| {
                resolved.push(id);
                Some(ADDRESS.to_owned())
            });
            let withheld = |sink: SinkClass| {
                plan.templates
                    .values()
                    .filter(|t| t.view == request.view)
                    .flat_map(|t| t.holes.values())
                    .filter(|h| h.sink == sink)
                    .filter(|h| {
                        image[&(request.view, 0)].rows[0].fields[&h.field.0].value
                            == Some(Value::Opaque(vec![]))
                    })
                    .count()
            };
            assert_eq!(withheld(SinkClass::OutsideLink), 1);
            resolved.sort();
            assert_eq!(
                resolved,
                if n == 1 {
                    vec![*shared.id.as_bytes(), *target.id.as_bytes()]
                } else {
                    vec![]
                }
            );
            link_bytes(
                &Release {
                    plan: &verified,
                    session: &member,
                    policy: &policy,
                },
                request,
                image,
                &[],
                commonfabric_core_abi::ViewEncoding::Base,
            )
        };
        let reader = deliver(&world, 2, false);
        assert_eq!(reader, deliver(&other, 2, false));
        let restricted = deliver(&other, 2, true);
        let owner = deliver(&other, 1, false);
        for value in [address, PERSONAL, ADDRESS] {
            assert!(contains(&owner, value), "{value}");
            assert!(!contains(&reader, value), "{value}");
            assert!(!contains(&restricted, value), "{value}");
        }
        assert!(
            !reader
                .windows(32)
                .any(|w| w == private.id.as_bytes() || w == target.id.as_bytes())
        );
        let text = "Public label"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(reader.windows(text.len()).any(|w| w == text));
        assert!(restricted.windows(text.len()).any(|w| w == text));
    }

    #[test]
    fn read_limits_require_access_to_row_existence_and_fields() {
        use commonfabric_core_exec::{Datum, Row, Value};
        use commonfabric_core_kernel::Atom;
        let policy = BrowserPolicy::default();
        let mut labels = LabelDictionary::new();
        let (_, display) = policy.session(&link_member(1), 0, &labels).unwrap();
        let hidden = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(link_member(2).principal)]],
                ..Default::default()
            })
            .unwrap();
        let public = labels.public();
        let nested = |label| {
            let item = Datum::new(Value::Int(1), label);
            Datum::new(Value::Array(vec![item]), public.clone())
        };
        let failure = ReadFailure {
            cause: commonfabric_core_exec::Refusal::Limit,
            bound: Some((crate::protocol::call::Limit::Elements, 4096)),
        };
        for (existence, field, visible) in [
            (
                public.clone(),
                Datum::new(Value::Int(1), public.clone()),
                true,
            ),
            (
                public.clone(),
                Datum::new(Value::Int(1), hidden.clone()),
                false,
            ),
            (public.clone(), nested(public.clone()), true),
            (public.clone(), nested(hidden.clone()), false),
            (hidden, Datum::new(Value::Int(1), public.clone()), false),
        ] {
            let mut world = World::default();
            world.rows.insert(
                client::session_key([2; 32], RelationId(7), 3),
                Row {
                    existence,
                    fields: [(FieldId(0), field)].into(),
                },
            );
            assert_eq!(failure.visible(&world, &display, &mut labels), visible);
        }
    }

    #[test]
    fn review_restores_labeled_defaults_and_missing_session_fields() {
        use commonfabric_core_exec::{Datum, Row, Value};
        let policy = BrowserPolicy {
            instance: [2; 32],
            partition: 3,
            ..Default::default()
        };
        let relation = RelationId(7);
        let key = client::session_key(policy.instance, relation, policy.partition);
        let mut labels = LabelDictionary::new();
        let label = labels
            .intern(event::authored(PrincipalId([4; 32])))
            .unwrap();
        let prior = Datum::new(Value::Int(1), label);
        let shown = Datum::new(Value::Int(2), labels.public());
        let mut world = World::default();
        world.rows.insert(
            key.clone(),
            Row {
                existence: labels.public(),
                fields: [(FieldId(0), shown.clone()), (FieldId(1), shown)].into(),
            },
        );
        let packed = views::Field {
            wrapped: false,
            reason: None,
            value: None,
            labels: vec![],
            references: Default::default(),
        };
        let saved = [(FieldId(0), Some(prior.clone())), (FieldId(1), None)];
        let saved = saved.into_iter().map(|(field, value)| {
            let buried = vec![];
            let replaced = client::Replaced {
                field,
                value,
                buried,
            };
            (FieldUse { relation, field }, (packed.clone(), replaced))
        });
        restore_controls(saved.collect(), &policy, &mut world).unwrap();
        assert_eq!(world.rows[&key].fields, [(FieldId(0), prior)].into());
    }

    #[test]
    fn frame_merges_provider_plans_and_rejects_conflicting_bytes() {
        let plans = |keys: &[u8]| {
            let mut bytes = (keys.len() as u32).to_le_bytes().to_vec();
            for key in keys {
                bytes.extend([*key; 32]);
                bytes.extend(1u32.to_le_bytes());
                bytes.push(*key);
            }
            Dictionaries {
                plans: bytes,
                labels: vec![0; 4],
                identifiers: vec![0; 4],
            }
        };
        let mut frame = plans(&[1, 3]);
        append_delta(&mut frame, plans(&[1, 2])).unwrap();
        assert_eq!(frame.plans, plans(&[1, 2, 3]).plans);
        let mut conflict = plans(&[2]);
        *conflict.plans.last_mut().unwrap() = 4;
        assert!(append_delta(&mut frame, conflict).is_none());
    }

    #[test]
    fn a_call_that_commits_late_keeps_what_was_written_after_it() {
        use commonfabric_core_ir::plan::{FieldId, RelationId};
        let written = |fields: &[u32], n: u64| -> Controls {
            let value = views::Field {
                wrapped: false,
                reason: None,
                value: Some(commonfabric_core_store::schema::Value::Number(n)),
                labels: vec![],
                references: Default::default(),
            };
            let fields = fields.iter().map(|&field| FieldUse {
                relation: RelationId(1),
                field: FieldId(field),
            });
            fields.map(|field| (field, value.clone())).collect()
        };
        let mut page = Mounted::default();
        page.waiting.add(1, written(&[0, 1, 2], 1));
        page.waiting.add(2, written(&[1, 2], 2));
        page.waiting.add(3, written(&[2], 3));
        page.write(written(&[0], 9), None);

        // The answers to the calls can arrive in another order.
        for (call, left) in [(2, &[1, 2][..]), (1, &[]), (3, &[2])] {
            let values = page.waiting.take(call).unwrap();
            assert_eq!(values, written(left, call), "{call}");
            page.write(values, Some(call));
        }
        let mut last = written(&[0], 9);
        last.extend(written(&[1], 2));
        last.extend(written(&[2], 3));
        assert_eq!(page.controls, last);
        assert!(page.waiting.take(3).is_none());
    }

    #[test]
    fn branch_frame_keeps_both_policies_and_deduplicates_shared_labels() {
        fn tables(sub: u32, labels: &[u32]) -> Dictionaries {
            Dictionaries {
                plans: vec![0; 4],
                identifiers: [1, sub].into_iter().flat_map(u32::to_le_bytes).collect(),
                labels: std::iter::once(labels.len() as u32)
                    .chain(labels.iter().flat_map(|&id| [id, 4, id]))
                    .flat_map(u32::to_le_bytes)
                    .collect(),
            }
        }
        let mut frame = Dictionaries::default();
        append_delta(&mut frame, tables(7, &[1, 3])).unwrap();
        append_delta(&mut frame, tables(8, &[1, 2])).unwrap();
        assert_eq!(frame.labels, tables(7, &[1, 2, 3]).labels);
        assert_eq!(
            frame.identifiers,
            [2, 7, 8]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        // A delta that brings only values of the session has no policy.
        let none = Dictionaries {
            identifiers: vec![],
            ..tables(9, &[])
        };
        let both = frame.clone();
        append_delta(&mut frame, none.clone()).unwrap();
        assert_eq!(frame, both);
        let mut frame = none;
        append_delta(&mut frame, tables(8, &[1, 2])).unwrap();
        assert_eq!(frame, tables(8, &[1, 2]));
    }

    #[test]
    fn a_delta_without_a_policy_leaves_the_others_their_own() {
        use crate::{
            protocol::{FrameMessage, SubscriptionDelta},
            queue::FrameDelivery,
        };
        let delta = |sub_id| SubscriptionDelta {
            sub_id,
            request_id: None,
            positions: Default::default(),
            delta: vec![],
        };
        let empty = || Dictionaries {
            plans: vec![0; 4],
            identifiers: vec![],
            labels: vec![0; 4],
        };
        // One policy with empty access, bindings, floors and inputs.
        let mut policy: Vec<_> = [1u32, 5].into_iter().flat_map(u32::to_le_bytes).collect();
        policy.extend([0; 28]);
        policy.extend(12u32.to_le_bytes());
        policy.extend([0; 24]);
        let row = FrameDelivery {
            dictionaries: Dictionaries {
                identifiers: vec![0; 73],
                ..empty()
            },
            deltas: vec![delta(0)],
        };
        let engine = FrameDelivery {
            dictionaries: Dictionaries {
                identifiers: policy,
                ..empty()
            },
            deltas: vec![delta(5)],
        };
        let mut batch = FrameMessage {
            seq: 1,
            dictionaries: empty(),
            deltas: vec![delta(7)],
            outcomes: vec![],
            replies: vec![],
        };
        let mut policies = Vec::from_iter([Default::default()]);
        combine_deliveries(
            Default::default(),
            &mut batch,
            Some(engine),
            row,
            &mut policies,
        )
        .unwrap();
        let [none, own, rows] = &policies[..] else {
            panic!("{policies:?}")
        };
        assert!(none.is_empty() && rows.is_empty());
        let table = &batch.dictionaries.identifiers;
        assert!(table[own.clone()].starts_with(&5u32.to_le_bytes()));
    }
}
