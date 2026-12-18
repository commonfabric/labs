//! Materializes a checked window for one authenticated recipient.

use super::{Live, Peer, Projection};
use crate::{
    auth::did,
    describe::Delivery,
    directory::views::{Demand, InstancePlan},
    protocol::{
        Dictionaries, Positions, ReadOptions, ServerMessage, SubscribeMessage, ViewWindow, call,
    },
};
use commonfabric_core_exec::{
    client::{
        self, BrowserSession,
        release::{CheckedFrame, Recipient, Release},
        views,
    },
    eval::Evaluator,
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{PlanHash, PlanTable, ViewId},
};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::directory) enum Released {
    Ready(Vec<u8>),
    Pending(Pending),
}

type CheckedWindow = (super::ui::Browser, Recipient, Dictionaries, Vec<u8>);
pub(in crate::directory) struct Pending(std::sync::mpsc::Receiver<Option<CheckedWindow>>);

impl Pending {
    pub fn finish(self, read: &mut Read, tables: &mut Dictionaries) -> Option<Vec<u8>> {
        let (browser, recipient, dictionaries, bytes) = self.0.recv().ok()??;
        read.unchanged = browser.unchanged;
        read.browser = Some(browser);
        read.recipient = recipient;
        *tables = dictionaries;
        Some(bytes)
    }
}

pub(crate) struct Read {
    pub(in crate::directory) provisional_rev: u64,
    pub(in crate::directory) overlay: Option<super::super::routing::Provisional>,
    pub(in crate::directory) lease: crate::exec_core::WindowLease,
    // Hold the worker's verification cache entry for this subscription.
    _plan: std::sync::Arc<commonfabric_core_ir::plan::ExecutablePlan>,
    session_independent: bool,
    destinations: std::cell::RefCell<super::ui::Destinations>,
    grouped: commonfabric_core_exec::eval::indexed::groups::Demand,
    initial: Option<Box<InstancePlan>>,
    delivery: Option<Delivery>,
    pub(super) browser: Option<super::ui::Browser>,
    instance: [u8; 32],
    pub(super) hash: commonfabric_core_ir::plan::PlanHash,
    pub(super) slot: ViewId,
    recipient: Recipient,
    pub(in crate::directory) presence: Option<crate::presence::dispatch::Rooms>,
    pub positions: Positions,
    pub(in crate::directory) unchanged: bool,
    pub(in crate::directory) deferred: bool,
    pub(in crate::directory) upstream: BTreeSet<[u8; 32]>,
    pub(in crate::directory) mounted_membership: bool,
    pub(in crate::directory) dependencies: std::collections::BTreeSet<[u8; 32]>,
    /// The bound the last refused release reached, where this session may
    /// be told it.
    pub(in crate::directory) limit: Option<(call::Limit, u64)>,
}

type DeliveredRow<'a> = (Id, &'a PlanTable<u32, Option<views::Field>>);

/// Selects output rows in a full mount delivery, excluding support rows.
fn delivered_row(edit: &views::Edit) -> Option<DeliveredRow<'_>> {
    match edit {
        views::Edit::Update {
            support: None,
            id,
            fields,
            ..
        } => Some((*id, fields)),
        _ => None,
    }
}

fn singleton(mount: &views::Mount) -> Option<DeliveredRow<'_>> {
    let mut rows = mount
        .changes
        .get(&(mount.view, 0))?
        .iter()
        .filter_map(delivered_row);
    let row = rows.next()?;
    rows.next().is_none().then_some(row)
}

/// Singleton children and region arms inherit the nearest list key. The
/// renderer uses zero when the chain ends at the subscription's singleton.
fn occurrence<'a>(
    mut mount: &'a views::Mount,
    mounts: &'a [views::Mount],
    root: Option<Id>,
) -> Option<Id> {
    while mount.parent != 0 {
        let parent = mounts.get(mount.parent as usize - 1)?;
        if singleton(parent)?.0 != mount.row {
            return Some(mount.row);
        }
        mount = parent;
    }
    Some(if root == Some(mount.row) {
        Id::from_bytes([0; 32])
    } else {
        mount.row
    })
}

impl Read {
    pub(in crate::directory) fn change_trigger(&self) -> bool {
        self._plan.views.get(&self.slot).is_some_and(|v| {
            self._plan.rules.iter().any(|(&id, r)| {
                matches!(r.trigger, commonfabric_core_ir::plan::RuleTrigger::Change)
                    && (r.query == v.query || self._plan.queries[&v.query].issues(&self._plan, id))
            })
        })
    }

    /// The browser can echo controls used by a nested view it received
    /// under this exact mount, including conditional list controllers.
    pub(super) fn controllers(
        &self,
        sub: u32,
        instance: [u8; 32],
        installed: &InstancePlan,
    ) -> Option<commonfabric_core_ir::plan::PlanKeys<ViewId>> {
        self.browser.as_ref()?;
        if self.instance != instance || self.hash != installed.hash {
            return None;
        }
        let image = self.recipient.views(sub)?;
        Some(views::controllers(
            &installed.plan,
            self.slot,
            image.keys().map(|key| key.0),
        ))
    }

    /// Returns only an actual delivered column of the named subscription.
    pub(in crate::directory) fn file(
        &self,
        sub: u32,
        at: &crate::directory::files::Location,
    ) -> Option<&commonfabric_core_store::schema::BlobRef> {
        if self.instance != at.instance
            || self
                .delivery
                .as_ref()
                .is_some_and(|d| !d.includes(at.view, at.column))
        {
            return None;
        }
        delivered_file(&self.recipient, sub, at, self.slot, self.delivery.is_some())
    }
}

pub(crate) fn delivered_file<'a>(
    recipient: &'a Recipient,
    sub: u32,
    at: &crate::directory::files::Location,
    slot: ViewId,
    alias: bool,
) -> Option<&'a commonfabric_core_store::schema::BlobRef> {
    let image = recipient.views(sub)?;
    let root = image.iter().find_map(|((id, _), output)| {
        if id.0 != at.view && !(alias && slot == *id) {
            return None;
        }
        let row = output.rows.iter().find(|r| {
            r.id.as_bytes() == &at.row
                || (at.row == [0; 32] && output.rows.len() == 1 && slot == *id)
        })?;
        row.fields.get(&at.column)
    });
    // EFFECT-59 checks only delivered columns, both here and on the
    // fresh release at fetch time. Support rows cannot supply a file.
    let mounts = recipient.mounts(sub);
    let owner = image
        .get(&(slot, 0))
        .and_then(|output| match output.rows.as_slice() {
            [row] => Some(row.id),
            _ => None,
        });
    let children = mounts.iter().filter_map(|mount| {
        if mount.view.0 != at.view || occurrence(mount, mounts, owner)?.as_bytes() != &at.row {
            return None;
        }
        singleton(mount)?.1.get(&at.column)?.as_ref()
    });
    let items = mounts
        .iter()
        .flat_map(|mount| &mount.changes)
        .filter(|((view, window), _)| view.0 == at.view && *window != 0)
        .flat_map(|(_, edits)| edits)
        .filter_map(delivered_row)
        .filter(|(id, _)| id.as_bytes() == &at.row)
        .filter_map(|(_, fields)| fields.get(&at.column)?.as_ref());
    let mut fields = root.into_iter().chain(children).chain(items);
    let field = fields.next()?;
    if fields.any(|other| other.value != field.value) {
        return None;
    }
    let mut value = field.value.as_ref()?;
    use commonfabric_core_store::schema::Value;
    for index in &at.path {
        value = match value {
            Value::Record(record) => record.get(index)?,
            Value::Array(items) => items.get(*index as usize)?.as_ref()?,
            Value::Union(tag, Some(item)) if tag == index => item,
            _ => return None,
        };
    }
    if let Value::Blob(file) = value {
        Some(file.as_ref())
    } else {
        None
    }
}

impl Read {
    pub fn new(
        peer: &Peer,
        plan: InstancePlan,
        request: &mut SubscribeMessage,
        options: &ReadOptions,
    ) -> Option<Self> {
        let browser = if peer.engine
            && crate::http::root_view(&plan.plan) == Some(ViewId(request.view))
            && plan
                .plan
                .views
                .get(&ViewId(request.view))?
                .template
                .is_some()
        {
            if options.once
                || options.projection.is_some()
                || !peer.verified.unrestricted()
                || peer.session.acts_for
            {
                return None;
            }
            Some(super::ui::Browser::new(request))
        } else {
            None
        };
        let delivery = if browser.is_some() {
            None
        } else {
            Delivery::new(plan.hash, &plan.plan, request, options)
        };
        // A compiler-generated demand view has no interface export. Only
        // the verified request tuple is eligible for this subscription.
        let instance = request.instance.as_slice().try_into().ok()?;
        let slot = ViewId(request.view);
        if browser.is_none()
            && delivery.is_none()
            && (options.once
                || options.projection.is_some()
                || plan.branch.is_some()
                || crate::describe::view(&plan.plan, request.view).is_some())
        {
            return None;
        }
        Some(Self {
            provisional_rev: 0,
            overlay: None,
            lease: Default::default(),
            instance,
            hash: plan.hash,
            _plan: plan.plan.clone(),
            destinations: Default::default(),
            session_independent: super::reads::session_independent(&plan.plan),
            grouped: Default::default(),
            slot,
            presence: (browser.is_some()
                && peer.presence.get().is_some()
                && plan.branch.is_none()
                && plan.plan.queries.values().any(|q| q.reads_presence()))
            .then(Default::default),
            initial: Some(Box::new(plan)),
            browser,
            delivery,
            recipient: Recipient::new(BrowserSession {
                principal: did(&peer.session.principal.0),
                id: peer.id.to_vec(),
            }),
            positions: Positions::default(),
            unchanged: false,
            deferred: false,
            upstream: Default::default(),
            mounted_membership: false,
            dependencies: Default::default(),
            limit: None,
        })
    }

    pub(in crate::directory) fn is_browser(&self) -> bool {
        self.browser.is_some()
    }

    pub(in crate::directory) fn paint(&mut self) -> Option<Vec<u8>> {
        self.browser.as_mut()?.paint.take()
    }

    pub fn instance(&self) -> [u8; 32] {
        self.instance
    }

    pub fn current(&self, live: &Live, peer: &Peer, branch: Option<u64>) -> Option<InstancePlan> {
        if !peer.read_access(live)?.can_read() {
            return None;
        }
        live.instance_plan(peer, self.instance, branch)
            .filter(|p| p.hash == self.hash)
    }

    // Keep the previous delivery until the directory holds all source turns.
    fn defer(
        &mut self,
        live: &Live,
        delta: bool,
        dependencies: &std::collections::BTreeSet<[u8; 32]>,
    ) -> bool {
        self.deferred = delta && !dependencies.is_disjoint(&live.application.busy_sources.borrow());
        if self.deferred {
            self.dependencies.extend(dependencies);
        }
        self.deferred
    }

    fn subscription(
        &self,
        live: &Live,
        demand: &Demand,
        sub: u32,
    ) -> Option<client::BrowserSubscription> {
        let ViewWindow { cursor, count } = &demand.window;
        if *count > 65536 {
            return None;
        }
        Some(client::BrowserSubscription {
            id: sub,
            space: live.core.space_id().to_vec(),
            instance: self.instance.to_vec(),
            plan: self.hash,
            view: self.slot,
            params: commonfabric_core_abi::view_parameters(&demand.parameters)?,
            window: commonfabric_core_exec::subs::ViewWindow {
                after: if cursor.is_empty() {
                    None
                } else {
                    Some(Id::from_bytes(cursor.as_slice().try_into().ok()?))
                },
                count: Some(*count),
            },
        })
    }

    /// Captures the complete local input to the view. An indexed page can
    /// omit rows that enter the window after a setter changes its ordering.
    pub(in crate::directory) fn preview(&self, live: &Live, peer: &Peer) -> Option<Preview> {
        use commonfabric_core_ir::plan::RowSetMode;
        if self.browser.is_some() || self.delivery.is_none() || !self.dependencies.is_empty() {
            return None;
        }
        let installed = self.current(live, peer, None)?;
        let plan = &installed.plan;
        let mut execution = live.execution();
        execution.capture = Some(super::Capture::Preview);
        let skip = plan.queries[&plan.views[&self.slot].query].row_set_mode == RowSetMode::Skip;
        let mut base = execution.project_for(
            peer.session.principal,
            Some(peer),
            self.instance,
            &installed,
            skip,
        )?;
        if !base.dependencies.is_empty()
            || !base.seeks.is_empty()
            || !base.borrowed.is_empty()
            || !base.external_fields.is_empty()
        {
            return None;
        }
        let mut rows = base.preview_rows.take()?;
        let classes = base.portable_classes(&rows.entries)?;
        let label_bytes = 128 * classes.len() + rmp_serde::to_vec(&classes).ok()?.len();
        rows.reservation.merge(
            rows.reservation
                .semaphore()
                .clone()
                .try_acquire_many_owned(label_bytes.try_into().ok()?)
                .ok()?,
        );
        Some(Preview {
            membership_position: live.core.membership_position(),
            reader: peer.reader(live),
            checked: live.application.checked(&installed)?,
            classes,
            rows,
            policy: base.policy,
            session: base.session,
            positions: base.positions,
        })
    }

    pub fn release(
        &mut self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        tables: &mut Dictionaries,
        delta: bool,
    ) -> Option<Vec<u8>> {
        match self.release_with(live, peer, demand, sub, tables, delta, None, None)? {
            Released::Ready(bytes) => Some(bytes),
            Released::Pending(job) => job.finish(self, tables),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::directory) fn release_with(
        &mut self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        tables: &mut Dictionaries,
        delta: bool,
        mut fanout: Option<&mut Fanout>,
        background: Option<&std::sync::Arc<Peer>>,
    ) -> Option<Released> {
        self.limit = None;
        self.deferred = false;
        // Each peer reopens the installation under its own live authority,
        // even when another subscription has already evaluated the view.
        let mut installed = match self.initial.take() {
            Some(plan) => *plan,
            None if demand.branch.is_none() && fanout.is_some() => fanout
                .as_deref_mut()?
                .installation(live, peer, self.instance, self.hash)?,
            None => self.current(live, peer, demand.branch)?,
        };
        if let Some(browser) = &mut self.browser {
            browser.attach(
                live,
                peer,
                demand.branch.unwrap_or(0),
                self.instance,
                self.hash,
            );
        } else if self.delivery.is_none() {
            self.sponsor(live, &installed, crate::lifecycle::now() as i64)?;
        }
        let plan = &installed.plan;
        if self.browser.is_some()
            || installed.branch.is_none()
                && live
                    .core
                    .store()
                    .installation(plan.header.lineage)
                    .ok()?
                    .is_some()
        {
            installed.ui = Some(super::Ui::load(live.core.store(), plan, self.instance)?);
        }
        let assets = if installed.branch.is_none() && !plan.sub_plans.is_empty() {
            Some(
                live.application
                    .assets(live.core.store(), installed.hash)
                    .ok()?,
            )
        } else {
            None
        };
        let checked;
        let verified = if let Some(assets) = &assets {
            assets.root(installed.hash)?.installed.verified()
        } else {
            checked = live.application.checked(&installed)?;
            checked.verified()
        };
        let request = self.subscription(live, demand, sub)?;
        let ViewWindow { cursor, count } = &demand.window;
        let skip = self.browser.is_some()
            || plan.queries[&plan.views[&self.slot].query].row_set_mode
                == commonfabric_core_ir::plan::RowSetMode::Skip;
        let mut names = if installed.branch.is_some() {
            None
        } else {
            let cached = live.application.executable.borrow();
            let windows = cached.get(&self.hash).map(|code| &code.windows);
            super::reads::view(
                plan,
                self.slot,
                &request.params,
                cursor.is_empty().then_some(*count),
                windows.unwrap_or(&BTreeMap::new()),
            )
        };
        if let Some(named) = &mut names {
            named.demand(&self.grouped);
        }
        // The full-load oracle scans all relations but confirms the same
        // authored windows and retains only handles from their shown rows.
        let windows = names
            .iter()
            .flat_map(super::reads::Named::window_relations)
            .collect();
        let compute = |named| {
            let mut failure = None;
            let mut dependencies = BTreeSet::new();
            let mut scan = None;
            let mut evaluate = |named, scan: &mut Option<super::TextRead>| {
                #[cfg(feature = "measure")]
                if delta {
                    crate::directory::measurement::record(
                        crate::directory::measurement::Observation::Refresh(live.core.space_id()),
                    );
                }
                let mut projection =
                    live.projection_of(peer, self.instance, &installed, skip, named, &windows)?;
                if scan.is_some() {
                    projection.search = scan.take();
                }
                dependencies = std::mem::take(&mut projection.dependencies);
                if delta && !dependencies.is_disjoint(&live.application.busy_sources.borrow()) {
                    return None;
                }
                if let Some(browser) = &self.browser {
                    browser.compute(
                        live,
                        peer,
                        &installed,
                        &verified,
                        assets.as_deref(),
                        &request,
                        projection,
                        &self.destinations,
                        &mut dependencies,
                        &mut failure,
                        scan,
                        delta,
                    )
                } else {
                    self.compute(
                        live,
                        peer,
                        &request,
                        &installed,
                        &verified,
                        projection,
                        &mut dependencies,
                        &mut failure,
                        scan,
                    )
                }
            };
            let mut rendered = evaluate(named, &mut scan);
            if scan.is_some() {
                // A posting list cannot represent this query. Load all
                // contributors under the same snapshot and policy.
                rendered = evaluate(None, &mut scan);
            }
            (rendered, failure, dependencies)
        };
        // All deltas at one publication observe expiry at the same instant.
        let time = fanout
            .as_ref()
            .map_or_else(|| crate::lifecycle::now() / 1000, |f| f.time);
        let fan_out = fanout.is_some();
        let evaluate = || {
            let pin = fan_out || check_loads() || names.as_ref().is_some_and(|n| n.indexed());
            let compare = || {
                let narrowed = names.is_some();
                let search = names.as_ref().is_some_and(|n| n.searching());
                let reference = names
                    .as_ref()
                    .filter(|_| check_loads())
                    .and_then(|n| n.window_reference(plan));
                let result = compute(names);
                // A search in a conditional arm might never run. If eager
                // preparation fails, let the selected template decide.
                if search && result.0.is_none() {
                    return compute(None);
                }
                // A bound is disclosable only if all rows of the complete image
                // are visible, including rows outside the request.
                let disclose = narrowed
                    && result
                        .1
                        .is_some_and(|(error, visible)| visible && error.bound.is_some());
                if narrowed && (check_loads() || disclose) {
                    let full = compute(None);
                    if check_loads() {
                        // A full scan can exhaust the evaluator budget even
                        // when the declared page fits (VIEW-14). Keep those
                        // index operations for comparison only. Disclosure
                        // depends on the visibility of the full scan.
                        let checked = if let Some(reference) = reference
                            && full.1.is_some_and(|(error, _)| {
                                matches!(
                                    error.bound,
                                    Some((
                                        call::Limit::ValueBytes
                                            | call::Limit::Fuel
                                            | call::Limit::Elements,
                                        _
                                    ))
                                )
                            }) {
                            Some(compute(Some(reference)))
                        } else {
                            None
                        };
                        let checked = checked.as_ref().unwrap_or(&full);
                        assert_eq!(
                            result.1.map(|f| f.0),
                            checked.1.map(|f| f.0),
                            "CF_CHECK_LOADS: refusal {:?}",
                            self.slot
                        );
                        assert_eq!(
                            result.2, checked.2,
                            "CF_CHECK_LOADS: dependencies {:?}",
                            self.slot
                        );
                        assert_eq!(
                            result.0.is_some(),
                            checked.0.is_some(),
                            "CF_CHECK_LOADS: admission {:?}",
                            self.slot
                        );
                        if let (Some(a), Some(b)) = (&result.0, &checked.0) {
                            assert_eq!(a.image, b.image, "CF_CHECK_LOADS: image {:?}", self.slot);
                            assert!(
                                a.policy == b.policy,
                                "CF_CHECK_LOADS: policy {:?}",
                                self.slot
                            );
                            assert!(
                                a.rows
                                    .iter()
                                    .map(|e| (e.relation, &e.row))
                                    .eq(b.rows.iter().map(|e| (e.relation, &e.row))),
                                "CF_CHECK_LOADS: confirmed rows {:?}",
                                self.slot
                            );
                            assert_eq!(
                                a.pins, b.pins,
                                "CF_CHECK_LOADS: handle pins {:?}",
                                self.slot
                            );
                            assert_eq!(a.positions, b.positions);
                            assert_eq!(a.classes, b.classes);
                            assert_eq!(a.plans, b.plans);
                            assert_eq!(a.providers, b.providers);
                        }
                    }
                    if disclose {
                        return full;
                    }
                }
                result
            };
            if pin {
                commonfabric_core_store::binding::Reader::with_snapshot(&live.reader, time, compare)
                    .ok()
            } else {
                Some(compare())
            }
        };
        let (rendered, failure, dependencies) = if let Some(cache) = fanout
            && !check_loads()
            && let Some(key) = Group::new(
                peer,
                demand,
                &installed,
                &request,
                self.browser.is_some(),
                self.session_independent,
            ) {
            if let Some((image, deps)) = cache.images.get(&key) {
                (Some(image.clone()), None, deps.clone())
            } else {
                let result = evaluate()?;
                if let Some(image) = &result.0 {
                    cache.images.insert(key, (image.clone(), result.2.clone()));
                }
                result
            }
        } else {
            evaluate()?
        };
        if self.defer(live, delta, &dependencies) {
            return None;
        }
        self.limit = failure.and_then(|(error, visible)| {
            if visible && error.cause == commonfabric_core_exec::Refusal::Limit {
                error.bound
            } else {
                None
            }
        });
        let rendered = rendered?;
        self.mounted_membership = rendered.mounted_membership;
        // A provider may have no subscribers of its own. Keep its upstream
        // cuts on this demand so a leaf commit reaches the final reader.
        self.upstream.clear();
        for (&(recipient, space, instance, ..), provider) in
            live.application.foreign.borrow().iter()
        {
            let handle =
                commonfabric_core_store::instances::ExternalInstance { space, instance }.handle();
            if recipient == peer.id && dependencies.contains(handle.as_bytes()) {
                self.upstream.extend(provider.upstream());
            }
        }
        use crate::exec_core::Target;
        let mut targets = BTreeSet::new();
        if !dependencies.is_disjoint(&live.application.remote_dependencies.borrow()) {
            targets.extend(dependencies.iter().copied().map(Target::Handle));
        }
        for wish in plan
            .inputs
            .values()
            .filter_map(|input| input.wish.as_ref())
            .filter(|wish| wish.source == commonfabric_core_ir::plan::WishSource::Home)
        {
            for source in [Some(peer.session.principal), peer.verified.read_home()]
                .into_iter()
                .flatten()
            {
                if dependencies.contains(&source.0) {
                    targets.insert(Target::Wish {
                        space: source.0,
                        instance: None,
                        name: wish.name.clone(),
                    });
                }
            }
        }
        live.with_space_engine(|engine| {
            self.lease.update(engine, &rendered.pins, targets);
            Ok(())
        })
        .ok()?;
        let session = BrowserSession {
            principal: did(&peer.session.principal.0),
            id: peer.id.to_vec(),
        };
        // Once all reads and mount decisions have finished, the recipient
        // check and encoding need no access to the store or other peers.
        if let Some(peer) = background
            && delta
            && self.browser.is_some()
            && assets.is_none()
            // Room grants must be ready when the directory publishes the frame.
            && self.presence.is_none()
            && installed.branch.is_none()
            && rendered.providers.is_empty()
            && let Some(directory) = live.application.directory.upgrade()
        {
            let checked = live.application.checked(&installed)?;
            let mut browser = self.browser.take()?;
            let mut recipient =
                std::mem::replace(&mut self.recipient, Recipient::new(session.clone()));
            self.positions = rendered.positions;
            self.dependencies = dependencies;
            let peer = peer.clone();
            let request_id = demand.request;
            let job = directory.worlds.project(move || {
                let mut tables = Dictionaries::default();
                let verified = checked.verified();
                let release = Release {
                    plan: &verified,
                    session: &session,
                    policy: &rendered.policy,
                };
                let bytes = browser.release(
                    None,
                    &peer,
                    request_id,
                    &mut tables,
                    &mut recipient,
                    &installed,
                    None,
                    release,
                    request,
                    &rendered,
                    true,
                )?;
                Some((browser, recipient, tables, bytes))
            })?;
            return Some(Released::Pending(Pending(job)));
        }
        if let Some(browser) = &mut self.browser {
            let release = Release {
                plan: &verified,
                session: &session,
                policy: &rendered.policy,
            };
            let bytes = browser.release(
                Some(live),
                peer,
                demand.request,
                tables,
                &mut self.recipient,
                &installed,
                assets.as_deref(),
                release,
                request,
                &rendered,
                delta,
            )?;
            self.positions = rendered.positions;
            self.dependencies = dependencies;
            self.unchanged = browser.unchanged;
            if let Some(rooms) = &mut self.presence {
                use commonfabric_core_protocol::presence::{Channel, Owner, Room};

                // Only the checked recipient can authorize a room. A refusal
                // replaces all grants for this subscription with an empty set.
                rooms.clear();
                if let Some(cap) = peer.access(live).filter(|role| role.can_read())
                    && let Ok(grants) = self.recipient.presence_grants(sub, &verified, cap)
                {
                    for (field, grant) in grants {
                        if verified.relations[&field.relation].presence() {
                            let room = Room {
                                space: live.core.space_id(),
                                owner: Owner::Instance(self.instance),
                                field: field.field.0,
                                channel: Channel::Field,
                            };
                            rooms.insert(room, (self.hash, grant));
                        }
                    }
                }
            }
            return Some(Released::Ready(bytes));
        }
        let Rendered {
            policy,
            classes,
            image,
            mut positions,
            ..
        } = rendered;
        let release = Release {
            plan: &verified,
            session: &session,
            policy: &policy,
        };
        let window = request.window.clone();
        let subscription = request;
        let (mut bytes, next, unchanged) = if delta {
            self.checked_delta(
                peer,
                sub,
                demand.request,
                window,
                positions,
                release,
                &classes,
                &image,
            )?
        } else {
            let first = client::First {
                sequence: 1,
                request_id: demand.request,
                policy: policy.clone(),
                session: session.clone(),
                subscription,
                space_position: positions.space,
                user_position: positions.user,
                rows: vec![],
                plans: vec![],
            };
            let checked = release
                .first_views(&first, &[], &classes, false, image)
                .ok()?;
            let ServerMessage::First(f) = ServerMessage::decode(
                &commonfabric_core_abi::encode_first_for(&checked, &|label| {
                    peer.verified.redact(label.clone())
                })?,
            )
            .ok()?
            else {
                return None;
            };
            let mut next = Recipient::new(session.clone());
            next.admit(&checked).ok()?;
            (f.rows, next, false)
        };
        if delta {
            self.unchanged = unchanged;
        }
        let view = self.slot;
        let count = &demand.window.count;
        if let Some(delivery) = &mut self.delivery {
            if delta {
                delivery.count = *count;
            }
            delivery.release(sub, &mut positions, &mut bytes, delta, tables)?;
        } else {
            let (projected, more) = commonfabric_core_abi::describe::project_rows(
                &bytes,
                delta,
                view.0,
                &[0, 1, 2].into(),
                *count,
            )?;
            bytes = projected;
            positions.user = None;
            tables.identifiers.extend(sub.to_le_bytes());
            tables.identifiers.extend(self.instance);
            tables.identifiers.extend(self.hash.0);
            tables.identifiers.extend(view.0.to_le_bytes());
            tables.identifiers.push(more.into());
        }
        self.dependencies = dependencies;
        self.positions = positions;
        self.recipient = next;
        self.recipient
            .share_views(sub, &mut live.application.last_view.borrow_mut());
        #[cfg(feature = "measure")]
        if let Ok(Some(meter)) =
            live.with_space_engine(|core| {
                Ok(crate::queue::SpaceCore::pattern_image(core)
                    .map(|image| image.accounting().meter()))
            })
        {
            use crate::directory::measurement::{Observation, record};
            record(Observation::Arena(live.core.space_id(), meter));
        }
        Some(Released::Ready(bytes))
    }

    #[allow(clippy::too_many_arguments)]
    fn checked_delta(
        &self,
        peer: &Peer,
        sub: u32,
        request: u32,
        window: commonfabric_core_exec::subs::ViewWindow,
        positions: Positions,
        release: Release<'_>,
        classes: &[(u32, commonfabric_core_kernel::Label)],
        image: &views::Image,
    ) -> Option<(Vec<u8>, Recipient, bool)> {
        let edits = views::diff(self.recipient.views(sub)?, image);
        let unchanged = edits.values().all(|changes| changes.is_empty());
        let frame = client::Frame {
            sequence: 1,
            plans: vec![],
            settlements: vec![],
            deltas: vec![client::ConfirmedDelta {
                subscription: sub,
                request_id: Some(request),
                window: Some(window),
                policy: Some(release.policy.clone()),
                space_position: positions.space,
                user_position: positions.user,
                edits: vec![],
            }],
        };
        let checked = CheckedFrame::check_views(
            &frame,
            classes,
            &self.recipient,
            &[(sub, release)].into(),
            [(sub, edits)].into(),
        )
        .ok()?;
        let ServerMessage::Frame(mut f) = ServerMessage::decode(
            &commonfabric_core_abi::encode_frame_for(&checked, &|label| {
                peer.verified.redact(label.clone())
            })?,
        )
        .ok()?
        else {
            return None;
        };
        Some((f.deltas.pop()?.delta, checked.into_recipient(), unchanged))
    }

    /// Evaluates the view over one projection and checks what the recipient
    /// may be sent. The underlying cause and permission to disclose
    /// its detail are independent.
    #[allow(clippy::too_many_arguments)]
    fn compute(
        &self,
        live: &Live,
        peer: &Peer,
        subscription: &client::BrowserSubscription,
        installed: &InstancePlan,
        verified: &commonfabric_core_verify::VerifiedPlan<'_>,
        projection: Projection,
        dependencies: &mut BTreeSet<[u8; 32]>,
        failure: &mut Option<(super::ui::ReadFailure, bool)>,
        scan: &mut Option<super::TextRead>,
    ) -> Option<Rendered> {
        let mut projection = projection;
        let mut subscription = subscription.clone();
        let native = super::native::arguments(
            live,
            peer,
            &subscription,
            installed,
            &mut projection,
            dependencies,
        )?;
        let prepared = projection.prepare_search(
            live,
            peer,
            &mut subscription,
            installed,
            verified,
            true,
            failure,
            scan,
        )?;
        let Projection {
            pins,
            mut policy,
            session,
            world,
            mounted,
            mut labels,
            positions,
            classes,
            ..
        } = projection;
        let (caller, display) = policy.session(&session, 0, &labels).ok()?;
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let view = self.slot;
        let mut eval = Evaluator::new(
            verified,
            &world,
            &caller,
            &live.application.identity,
            &query_bindings,
            &authority,
        );
        eval.prepared_search = prepared.as_ref();
        let template = installed.plan.views[&view].template.is_some();

        let mut image = match if let Some(args) = native {
            super::ui::with_arguments(
                verified.executable(),
                &subscription,
                &eval,
                &display,
                &mut labels,
                template,
                super::ui::Arguments {
                    params: &args,
                    floor: Some(&args.first()?.label),
                },
            )
        } else {
            mounted.image(live, &subscription, &eval, &display, &mut labels, template)?
        } {
            Ok(image) => image,
            Err(reached) => {
                let visible = reached.visible(&world, &display, &mut labels);
                *failure = Some((reached, visible));
                return None;
            }
        };
        self.destinations.borrow_mut().release(
            live,
            peer,
            installed,
            &policy,
            &mut image,
            dependencies,
        )?;
        if !admits_image(peer, &image) {
            return None;
        }
        // Check direct editor copies against session defaults, as on a
        // browser mount. A row client receives no durable singleton state.
        policy.inputs.retain(|_, field| {
            template
                && installed.plan.relations[&field.relation].scope
                    == commonfabric_core_ir::plan::Scope::PerSession
        });
        let classes = policy
            .bindings
            .values()
            .copied()
            .filter(|id| *id != 0)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|id| Some((id, super::ui::portable(classes.class_shape(id)?)?)))
            .collect::<Option<Vec<_>>>()?;
        Some(Rendered {
            pins: visible_pins(pins, &image),
            image,
            policy,
            classes,
            positions,
            rows: vec![],
            plans: Default::default(),
            mounted_membership: false,
            providers: Default::default(),
        })
    }
}

fn admits_image(peer: &Peer, image: &views::Image) -> bool {
    for packed in image.values() {
        if !peer.verified.admits_label(&packed.existence)
            || packed.rows.iter().chain(packed.support.values()).any(|r| {
                !peer.verified.admits_label(&r.label)
                    || r.fields
                        .values()
                        .flat_map(|f| &f.labels)
                        .any(|l| !peer.verified.admits_label(l))
            })
        {
            return false;
        }
    }
    true
}

pub(super) struct PreviewRows {
    entries: Vec<client::ConfirmedRow>,
    reservation: tokio::sync::OwnedSemaphorePermit,
}

pub(super) fn payload_bytes(value: &commonfabric_core_store::schema::Value) -> usize {
    use commonfabric_core_store::schema::Value;
    match value {
        Value::Text(v) | Value::Bytes(v) | Value::Opaque(v) => v.capacity(),
        Value::Vector(v) => v.capacity() * size_of::<u32>(),
        Value::Blob(b) => 256 + b.media_type.capacity(),
        Value::Array(v) => {
            v.capacity() * size_of::<Option<Value>>()
                + v.iter().flatten().map(payload_bytes).sum::<usize>()
        }
        Value::Record(v) => 128 * v.len() + v.values().map(payload_bytes).sum::<usize>(),
        Value::Union(_, Some(v)) => size_of::<Value>() + payload_bytes(v),
        _ => 0,
    }
}

impl PreviewRows {
    // Charge a minimum for each snapshot and each row so even empty rows
    // compete for the directory budget. Variable fields include nested values
    // and absent array slots, which still occupy space in a decoded row.
    pub(super) fn capture(
        rows: &[client::ConfirmedRow],
        policy: &client::BrowserPolicy,
        budget: &std::sync::Arc<tokio::sync::Semaphore>,
    ) -> Option<Self> {
        let live = rows
            .iter()
            .filter(|r| r.row.expiry.is_none_or(|end| end >= policy.time as i64));
        let mut bytes = 4096
            + std::mem::size_of_val(policy.space_members.as_slice())
            + 128 * policy.inputs.len();
        for entry in live.clone() {
            let r = &entry.row;
            bytes += 1024
                + 128
                    * (r.fields.len()
                        + r.field_labels.len()
                        + r.reference_labels.len()
                        + r.visibility.len())
                + r.occurrence.as_ref().map_or(0, Vec::capacity)
                + r.fields.values().map(payload_bytes).sum::<usize>();
        }
        let reservation = budget
            .clone()
            .try_acquire_many_owned(bytes.try_into().ok()?)
            .ok()?;
        Some(Self {
            entries: live.cloned().collect(),
            reservation,
        })
    }
}

pub(in crate::directory) struct Preview {
    membership_position: u64,
    reader: Option<commonfabric_core_store::events::PrincipalId>,
    checked: std::sync::Arc<commonfabric_core_verify::InstalledPlan>,
    classes: BTreeMap<u32, commonfabric_core_kernel::Label>,
    rows: PreviewRows,
    policy: client::BrowserPolicy,
    session: BrowserSession,
    positions: Positions,
}

impl Preview {
    #[cfg(test)]
    pub(in crate::directory) fn contains_row(&self, id: [u8; 32]) -> bool {
        self.rows.entries.iter().any(|r| r.row.id == id)
    }

    /// Evaluates the surviving replacements against the durable recipient.
    /// Only a confirmed frame may advance that recipient.
    pub(in crate::directory) fn render(
        &self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        setters: &[&super::Setter],
        time: u64,
    ) -> Option<Vec<u8>> {
        // A direct Reader can keep the same role after the principal
        // supplying additional clearance leaves the space.
        if self.membership_position != live.core.membership_position()
            || self.reader != peer.reader(live)
        {
            return None;
        }
        let read = demand.application.as_ref()?;
        let request = read.subscription(live, demand, sub)?;
        let verified = self.checked.verified();
        let plan = verified.executable();
        let mut policy = self.policy.clone();
        policy.time = time;
        let mut labels = commonfabric_core_kernel::LabelDictionary::new();
        labels.advance_positions(policy.position).ok()?;
        let classes = self
            .classes
            .iter()
            .map(|(&id, shape)| Some((id, labels.intern(shape.clone()).ok()?)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let mut rows = self.rows.entries.clone();
        for setter in setters {
            setter.apply(&mut rows)?;
        }
        let mut world = client::materialize(&policy, plan, rows, &mut labels, &classes).ok()?;
        world.issue_instance = Some(Id::from_bytes(read.instance));
        super::inputs::attach(plan, &policy, &mut world)?;
        crate::exec_core::composition::Frame::prepare(plan, &mut world, &mut labels).ok()?;
        world.wishes.reset(live.core.space_id());
        let (caller, display) = policy.session(&self.session, 0, &labels).ok()?;
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let eval = Evaluator::new(
            &verified,
            &world,
            &caller,
            &live.application.identity,
            &bindings,
            &authority,
        );
        let template = plan.views[&read.slot].template.is_some();
        let mut image =
            super::ui::view_image(plan, &request, &eval, &display, &mut labels, template, None)
                .ok()?;
        // A new internal destination needs a fresh authority lookup.
        let mut needs_address = false;
        views::release_links(
            plan,
            views::LinkAudience::new(live.core.store().members()),
            &mut image,
            |_| {
                needs_address = true;
                None
            },
            super::outside_url,
        );
        if needs_address || !admits_image(peer, &image) {
            return None;
        }
        // Speculative setters require per-space state and no policy bindings.
        policy.inputs.clear();
        let release = Release {
            plan: &verified,
            session: &self.session,
            policy: &policy,
        };
        let (mut bytes, _, unchanged) = read.checked_delta(
            peer,
            sub,
            demand.request,
            request.window,
            self.positions,
            release,
            &[],
            &image,
        )?;
        let mut positions = self.positions;
        let mut delivery = read.delivery.clone()?;
        delivery.count = demand.window.count;
        delivery.release(
            sub,
            &mut positions,
            &mut bytes,
            true,
            &mut Dictionaries::default(),
        )?;
        (positions == read.positions && !unchanged).then_some(bytes)
    }
}

pub(super) fn visible_pins(
    mut pins: crate::exec_core::WindowTargets,
    image: &views::Image,
) -> crate::exec_core::WindowTargets {
    if !pins.is_empty() {
        let shown: BTreeSet<_> = image
            .values()
            .flat_map(|output| output.rows.iter().map(|r| *r.id.as_bytes()))
            .collect();
        pins.retain(|(_, id), _| shown.contains(id));
    }
    pins
}

impl Projection {
    /// Loads winning rows before the evaluator walks the mounted templates.
    /// Nested lists use their own authored bounds and no client cursor.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_search(
        &mut self,
        live: &Live,
        peer: &Peer,
        request: &mut client::BrowserSubscription,
        installed: &InstancePlan,
        verified: &super::VerifiedPlan,
        reference: bool,
        failure: &mut Option<(super::ui::ReadFailure, bool)>,
        scan: &mut Option<super::TextRead>,
    ) -> Option<Option<commonfabric_core_exec::eval::postings::Prepared>> {
        let search = self.search.take();
        let mut page = request.window.clone();
        let plan = &installed.plan;
        let root = plan.views[&request.view].query;
        let query = search.as_ref().map_or(root, |s| s.query);
        let world = &self.world;
        let labels = &mut self.labels;
        let policy = &self.policy;
        // A whole-relation check can exceed the VM array bound. Use the
        // independent scan scorer there, with the persisted entry numbers.
        let reference = reference
            && check_loads()
            && search.is_none()
            && world.rows.len() > 1_000
            && installed.branch.is_none()
            && !self.mounted.sites.contains_key(&query)
            && (commonfabric_core_exec::eval::postings::Site::windowed(
                &installed.plan,
                &installed.plan.queries[&query],
            )
            .is_some()
                || (!self.configured
                    && commonfabric_core_exec::eval::postings::Site::new(
                        &installed.plan,
                        &installed.plan.queries[&query],
                        0,
                    )
                    .is_some_and(|site| {
                        !self.borrowed.contains(&site.relation)
                            && super::reads::local_fields(&installed.plan, site.relation)
                            && !self
                                .external_fields
                                .iter()
                                .any(|f| f.relation == site.relation)
                    })));
        let search = if reference {
            live.reader
                .borrow_mut()
                .read(|s| {
                    super::ExecSpaceCore::directory_site(s, &installed.plan, installed.hash, query)
                })
                .ok()?
                .map(|site| super::TextRead {
                    query,
                    site,
                    classes: Default::default(),
                })
        } else {
            search
        };
        let Some(search) = search else {
            return Some(None);
        };
        let (caller, _) = policy.session(&self.session, 0, labels).ok()?;
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let params = if query == root {
            request.params.as_slice()
        } else {
            page = Default::default();
            &[]
        };
        use commonfabric_core_exec::eval::{
            constant_datum,
            postings::{Page, Postings},
        };
        let relation = search.site.relation;
        let sites = [(query, search.site)].into();
        let args = params
            .iter()
            .map(|v| constant_datum(v, &labels.public()))
            .collect::<Vec<_>>();
        let eval = Evaluator::new(
            verified,
            world,
            &caller,
            &live.application.identity,
            &query_bindings,
            &authority,
        );
        let result = live
            .reader
            .borrow_mut()
            .read(|snapshot| {
                let source = Postings {
                    snapshot,
                    sites: &sites,
                    expired: &Default::default(),
                    classes: &search.classes,
                };
                Ok(eval.prepare_search(
                    &source,
                    query,
                    &args,
                    Page {
                        owner: &policy.instance,
                        after: page.after,
                        count: page.count.unwrap_or(u32::MAX) as usize,
                        reference,
                    },
                    labels,
                ))
            })
            .ok()?
            .map_err(|cause| {
                *failure = Some((super::ui::ReadFailure { cause, bound: None }, false));
            })
            .ok()?;
        let Some(mut result) = result else {
            let mut site = sites[&query].clone();
            site.scan_only = true;
            *scan = Some(super::TextRead {
                query,
                site,
                classes: Default::default(),
            });
            return None;
        };
        let mut resolved = search.classes;
        let mut selected = Vec::new();
        for row in result.rows.drain(..) {
            for &id in row
                .field_labels
                .values()
                .chain([&row.labels.existence, &row.labels.derived])
            {
                if let std::collections::btree_map::Entry::Vacant(slot) = resolved.entry(id) {
                    let label =
                        super::ui::portable(super::reads::resolved_class(&self.classes, id)?)?;
                    if !peer.verified.admits_label(&label) {
                        return None;
                    }
                    slot.insert(labels.intern(label).ok()?);
                }
            }
            selected.push(client::ConfirmedRow {
                relation,
                row: row.into(),
            });
        }
        client::update_rows(
            &mut self.world,
            policy,
            &installed.plan,
            selected,
            &resolved,
            &labels.public(),
            &Default::default(),
        )
        .ok()?;
        if result.cursor_applied {
            request.window.after = None;
        }
        Some(Some(result))
    }
}

/// A checked image before recipient-specific diffing, ID allocation and redaction.
#[derive(Clone)]
pub(super) struct Rendered {
    pub mounted_membership: bool,
    pub pins: crate::exec_core::WindowTargets,
    pub policy: client::BrowserPolicy,
    pub positions: Positions,
    pub image: views::Image,
    pub classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    pub rows: Vec<client::ConfirmedRow>,
    pub plans: BTreeMap<PlanHash, Vec<u8>>,
    pub providers: BTreeMap<[u8; 32], PlanHash>,
}

/// Exists for one publication under one space writer. Role, clearance,
/// catalog and input bindings are fixed for a direct principal in this turn.
pub(in crate::directory) struct Fanout {
    time: u64,
    images: BTreeMap<Group, (Rendered, BTreeSet<[u8; 32]>)>,
    plans: BTreeMap<PlanHash, PublicationPlan>,
}

type PublicationPlan = (
    std::sync::Arc<commonfabric_core_ir::plan::ExecutablePlan>,
    Option<Vec<u8>>,
);

impl Fanout {
    // Only immutable code and its lock are common to this publication.
    // Each recipient still resolves the live instance and its existence label.
    fn installation(
        &mut self,
        live: &Live,
        peer: &Peer,
        instance: [u8; 32],
        hash: PlanHash,
    ) -> Option<InstancePlan> {
        if !peer.read_access(live)?.can_read() {
            return None;
        }
        let Some((plan, lock)) = self.plans.get(&hash) else {
            let current = live.instance_plan(peer, instance, None)?;
            if current.hash != hash {
                return None;
            }
            self.plans
                .insert(hash, (current.plan.clone(), current.lock.clone()));
            return Some(current);
        };
        let (row, existence) = live.visible_instance(peer, Id::from_bytes(instance), None)?;
        if row.plan != hash {
            return None;
        }
        (plan.header.lineage == row.lineage).then(|| InstancePlan {
            existence,
            ui: None,
            hash,
            plan: plan.clone(),
            lock: lock.clone(),
            branch: None,
        })
    }
}

impl Default for Fanout {
    fn default() -> Self {
        Self {
            time: crate::lifecycle::now() / 1000,
            images: Default::default(),
            plans: Default::default(),
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    session: Option<[u8; 32]>,
    authority: String,
    principal: [u8; 32],
    redaction: [u8; 32],
    instance: [u8; 32],
    hash: PlanHash,
    browser: bool,
    view: ViewId,
    parameters: Vec<u8>,
    cursor: Vec<u8>,
    count: u32,
}

impl Group {
    fn new(
        peer: &Peer,
        demand: &Demand,
        installed: &InstancePlan,
        request: &client::BrowserSubscription,
        browser: bool,
        independent: bool,
    ) -> Option<Self> {
        use commonfabric_core_kernel::{Atom, Label};
        if demand.branch.is_some()
            || peer.session.acts_for
            || !peer.verified.unrestricted()
            || peer.verified.has_read_grant()
        {
            return None;
        }
        // Compare an opaque commitment under the viewer's actual redactor.
        // The marker cannot name a DID. Each release still redacts its own labels.
        let label = peer.verified.redact(Label {
            confidentiality: vec![vec![Atom::User(String::new())]],
            ..Default::default()
        });
        let Atom::Redacted { digest } = label.confidentiality[0][0] else {
            return None;
        };
        Some(Self {
            session: (!independent).then_some(peer.id),
            authority: peer.authority.to_string(),
            principal: peer.session.principal.0,
            redaction: digest,
            instance: request.instance.as_slice().try_into().ok()?,
            hash: installed.hash,
            browser,
            view: request.view,
            parameters: demand.parameters.clone(),
            cursor: demand.window.cursor.clone(),
            count: demand.window.count,
        })
    }
}

/// Whether `CF_CHECK_LOADS` asks each read to be computed a second time
/// from every relation and compared.
pub(super) fn check_loads() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CF_CHECK_LOADS").is_some())
}
