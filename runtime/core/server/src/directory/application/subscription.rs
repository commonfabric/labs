//! Materializes a checked window for one authenticated recipient.

use super::{Live, Peer, Projection, ProviderExpiry};
use crate::exec_core::cursor::check_loads;
use crate::{
    auth::did,
    directory::views::{Demand, InstancePlan},
    exec_core::{
        demand::Abilities,
        holds::Holds,
        window::{Rendered, Window},
    },
    plans::verified::PlanAsset,
    protocol::{Dictionaries, Positions, ReadOptions, SubscribeMessage, ViewWindow, call},
};
use commonfabric_core_exec::{
    client::{
        self, BrowserSession,
        release::{Recipient, Release},
        views,
    },
    eval::{Evaluator, postings::Classes},
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{PlanHash, PlanTable, ViewId},
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{Snapshot, Store},
    image::Positions as ImagePositions,
    labels::LabelStore,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(in crate::directory) enum Released {
    Ready(Vec<u8>),
    Pending(Pending),
}

type CheckedWindow = (super::bindings::Browser, Recipient, Dictionaries, Vec<u8>);
pub(in crate::directory) struct Pending(std::sync::mpsc::Receiver<Option<CheckedWindow>>);

impl Pending {
    pub fn finish(self, read: &mut Subscription, tables: &mut Dictionaries) -> Option<Vec<u8>> {
        let (browser, recipient, dictionaries, bytes) = self.0.recv().ok()??;
        read.unchanged = browser.unchanged;
        read.browser = Some(browser);
        read.window.recipient = recipient;
        *tables = dictionaries;
        Some(bytes)
    }
}

pub(crate) struct Subscription {
    pub(in crate::directory) missing_requests: Vec<super::Missing>,
    pub(in crate::directory) provisional_rev: u64,
    pub(in crate::directory) overlay: Option<super::super::routing::Provisional>,
    pub(in crate::directory) window: Window,
    pub(super) destinations: std::cell::RefCell<super::bindings::Destinations>,
    initial: Option<Box<InstancePlan>>,
    pub(super) browser: Option<super::bindings::Browser>,
    instance: [u8; 32],
    /// The rows that go to the page beside its finished views, from the first
    /// delivery on.
    holds: Option<Holds>,
    pub(in crate::directory) hash: commonfabric_core_ir::plan::PlanHash,
    pub(in crate::directory) presence: Option<crate::presence::dispatch::Rooms>,
    pub positions: Positions,
    pub(in crate::directory) unchanged: bool,
    pub(in crate::directory) deferred: bool,
    pub(in crate::directory) upstream: BTreeSet<[u8; 32]>,
    pub(in crate::directory) mounted_membership: bool,
    /// The end of the period that the last release's inputs hold for.
    pub(in crate::directory) expiry: ProviderExpiry,
    pub(in crate::directory) dependencies: std::collections::BTreeSet<[u8; 32]>,
    /// The bound the last refused release reached, where this session may
    /// be told it.
    pub(in crate::directory) limit: Option<(call::Limit, u64)>,
    /// The space that the last refused release needed and could not read.
    pub(in crate::directory) unread: std::cell::Cell<Option<[u8; 32]>>,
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

impl Subscription {
    pub(in crate::directory) fn change_trigger(&self) -> bool {
        self.window
            .plan
            .views
            .get(&self.window.slot)
            .is_some_and(|v| {
                self.window.plan.rules.iter().any(|(&id, r)| {
                    matches!(r.trigger, commonfabric_core_ir::plan::RuleTrigger::Change)
                        && (r.query == v.query
                            || self.window.plan.queries[&v.query].issues(&self.window.plan, id))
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
        let image = self.window.recipient.views(sub).into_iter();
        let finished = image.flat_map(|image| image.keys().map(|key| key.0));
        let computed = self.holds.iter().flat_map(Holds::views);
        let mut views =
            views::controllers(&installed.plan, self.window.slot, finished.chain(computed));
        views.insert(self.window.slot);
        Some(views)
    }

    /// Finds the file that a request asks for in what the named subscription was
    /// sent, as [`delivered_file`] says.
    pub(in crate::directory) fn file(
        &self,
        sub: u32,
        at: &crate::directory::files::Location,
    ) -> Option<&commonfabric_core_store::schema::BlobRef> {
        if self.instance != at.instance
            || self
                .window
                .delivery
                .as_ref()
                .is_some_and(|d| !d.includes(at.view, at.column))
        {
            return None;
        }
        delivered_file(
            &self.window.recipient,
            sub,
            at,
            self.window.slot,
            self.window.delivery.is_some(),
        )
    }
}

/// Finds the file that a request asks for in what a page was sent last
/// (EFFECT-59): in the finished view that shows it or, if the request names the
/// file, in the values from which the page computes its views.
pub(crate) fn delivered_file<'a>(
    recipient: &'a Recipient,
    sub: u32,
    at: &crate::directory::files::Location,
    slot: ViewId,
    alias: bool,
) -> Option<&'a commonfabric_core_store::schema::BlobRef> {
    let placed = placed_file(recipient, sub, at, slot, alias);
    let Some(named) = &at.file else {
        return placed;
    };
    let rows = recipient.confirmed_rows(sub);
    let rows = rows.flat_map(|entry| entry.row.fields.values());
    let policy = recipient.policy(sub).into_iter();
    let looked_up = policy.flat_map(|policy| policy.looked_up.values().flatten());
    let looked_up = looked_up.filter_map(|found| found.value.value.as_ref());
    let sent = commonfabric_core_store::schema::Value::files(rows.chain(looked_up));
    placed
        .into_iter()
        .chain(sent)
        .find(|file| named.names(file))
}

/// Finds the file at a place in a finished view.
fn placed_file<'a>(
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
    // A place names a delivered column, both here and on the fresh release at
    // fetch time. Support rows have no such place.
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
        .flat_map(|mount| mount.changes.iter())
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

impl Subscription {
    pub fn new(
        engine: &crate::exec_core::SpaceEngine,
        peer: &Peer,
        plan: InstancePlan,
        request: &mut SubscribeMessage,
        options: &ReadOptions,
    ) -> Option<Self> {
        let browser = if peer.engine
            && !options.rows
            && crate::http::presentation(&plan.plan, ViewId(request.view))
            && plan
                .plan
                .views
                .get(&ViewId(request.view))?
                .template
                .is_some()
        {
            if options.projection.is_some()
                || !peer.verified.unrestricted()
                || peer.session.acts_for
            {
                return None;
            }
            Some(super::bindings::Browser::new(request, options.once))
        } else {
            None
        };
        let instance = request.instance.as_slice().try_into().ok()?;
        let window = engine.open_window(
            BrowserSession {
                principal: did(&peer.session.principal.0),
                id: peer.id.to_vec(),
            },
            plan.hash,
            plan.plan.clone(),
            request,
            options,
            browser.is_some(),
            plan.branch.is_some(),
        )?;
        Some(Self {
            window,
            provisional_rev: 0,
            overlay: None,
            missing_requests: vec![],
            instance,
            holds: None,
            hash: plan.hash,
            destinations: Default::default(),
            presence: (browser.is_some()
                && !options.once
                && peer.presence.get().is_some()
                && plan.branch.is_none()
                && plan.plan.queries.values().any(|q| q.reads_presence()))
            .then(Default::default),
            initial: Some(Box::new(plan)),
            browser,
            positions: Positions::default(),
            unchanged: false,
            deferred: false,
            upstream: Default::default(),
            mounted_membership: false,
            expiry: Default::default(),
            dependencies: Default::default(),
            limit: None,
            unread: Default::default(),
        })
    }

    /// Chooses the views that the browser can compute. A page without them gets
    /// every view finished.
    fn choose_holds(
        &self,
        live: &Live,
        peer: &Peer,
        installed: &InstancePlan,
        request: &client::BrowserSubscription,
        policy: &client::BrowserPolicy,
    ) -> Holds {
        let assets = live.application.assets(live.core.store(), installed.hash);
        let holds = assets.and_then(|a| {
            let draws = super::bindings::server_draws(installed, &a, peer.verified.parts);
            Holds::of_directory(&a, request, policy, abilities(peer), draws)
        });
        holds
            .inspect_err(|error| {
                let what = "The views that the browser computes cannot be chosen";
                let id = Id::from_bytes(self.instance);
                live.application
                    .report_once(id, installed.hash, what, error);
            })
            .unwrap_or_default()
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
        self.readable(live, peer, branch)
            .filter(|p| p.hash == self.hash)
    }

    fn readable(&self, live: &Live, peer: &Peer, branch: Option<u64>) -> Option<InstancePlan> {
        if !peer.read_access(live)?.can_read() {
            return None;
        }
        live.instance_plan(peer, self.instance, branch)
    }

    /// Whether the browser can subscribe again after this view has ended, because
    /// the instance runs another plan and the viewer still reads it.
    pub(in crate::directory) fn replaced(
        &self,
        live: &Live,
        peer: &Peer,
        branch: Option<u64>,
    ) -> bool {
        self.is_browser()
            && self
                .readable(live, peer, branch)
                .is_some_and(|p| p.hash != self.hash)
    }

    // Keep the previous delivery until the directory holds all source turns.
    fn defer(
        &mut self,
        live: &Live,
        delta: bool,
        dependencies: &std::collections::BTreeSet<[u8; 32]>,
    ) -> bool {
        self.deferred = delta && !dependencies.is_disjoint(&live.notes.busy_sources.borrow());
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
            view: self.window.slot,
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
        if self.browser.is_some() || self.window.delivery.is_none() || !self.dependencies.is_empty()
        {
            return None;
        }
        let installed = self.current(live, peer, None)?;
        let plan = &installed.plan;
        let mut execution = live.execution();
        execution.capture = Some(super::Capture::Preview);
        let skip =
            plan.queries[&plan.views[&self.window.slot].query].row_set_mode == RowSetMode::Skip;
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
            checked: installed.checked()?,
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
        let _display = live.notes.display(peer);
        let _read = super::compose::ViewRead::new(&live.notes);
        self.limit = None;
        self.unread.take();
        self.missing_requests.clear();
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
        } else if self.window.delivery.is_none() {
            self.serves(live, &installed, crate::lifecycle::now() as i64)?;
        }
        let plan = &installed.plan;
        let store = live.core.store();
        if self.browser.is_some() {
            installed.ui = Some(super::Ui::load(store, plan, installed.hash, self.instance)?);
        } else if installed.branch.is_none()
            && let Some(ui) =
                super::Ui::installed(store, plan, installed.hash, self.instance).ok()?
        {
            installed.ui = Some(ui);
        }
        let assets = if !plan.sub_plans.is_empty() {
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
            checked = installed.checked()?;
            checked.verified()
        };
        let request = self.subscription(live, demand, sub)?;
        let skip = self.browser.is_some()
            || plan.queries[&plan.views[&self.window.slot].query].row_set_mode
                == commonfabric_core_ir::plan::RowSetMode::Skip;
        let names = if installed.branch.is_some() {
            None
        } else {
            self.window.sources(&request, installed.plan.windows())
        };
        // The full-load oracle scans all relations but confirms the same
        // authored windows and retains only handles from their shown rows.
        let windows = names
            .iter()
            .flat_map(super::cursor::Named::window_relations)
            .collect();
        let partial: BTreeSet<_> = names
            .iter()
            .flat_map(super::cursor::Named::partial_relations)
            .collect();
        let computes = self.browser.is_some() && installed.branch.is_none();
        // The policy under which the values of an event can go to the tab with
        // its outcome, before the rows. A new window waits for its rows.
        let results = fanout.is_some() && self.browser.as_ref().is_some_and(|b| b.has_results());
        // The full-load oracle and any fallback each build their own dictionary.
        let publication = Cell::new(fanout.as_ref().and_then(|f| f.publication.clone()));
        let current = std::cell::RefCell::new(None);
        let compute = |named| {
            let mut failure = None;
            let mut dependencies = BTreeSet::new();
            let failed = &live.notes.failed_reads;
            let outer = failed.replace(Some(BTreeSet::new()));
            let holds = RefCell::new(self.holds.clone());
            let wanted = |policy: &client::BrowserPolicy| {
                let mut holds = holds.borrow_mut();
                let choose = || self.choose_holds(live, peer, &installed, &request, policy);
                let whole = holds.get_or_insert_with(choose).relations();
                whole.filter(|id| !partial.contains(id)).collect()
            };
            // A lookup in a Home names the person, whose number is also that of the
            // space. The root of the space answers it.
            let answer = |dependencies: &mut BTreeSet<[u8; 32]>| {
                if dependencies.contains(&live.core.space_id()) {
                    match live.reader.borrow_mut().read(|s| s.root_instance()) {
                        Ok(root) => dependencies.extend(root.map(|root| *root.id.as_bytes())),
                        Err(error) => crate::auth::log_error("Cannot read a Home's root", error),
                    }
                }
            };
            let mut scan = None;
            let mut evaluate = |named, scan: &mut Option<super::TextRead>| {
                #[cfg(feature = "measure")]
                if delta {
                    crate::directory::measurement::record(
                        crate::directory::measurement::Observation::Refresh(live.core.space_id()),
                    );
                }
                let mut projection = live.projection_of(
                    peer,
                    self.instance,
                    &installed,
                    skip,
                    named,
                    &windows,
                    computes.then_some(&wanted),
                    Some(super::Capture::Window(publication.take())),
                    peer.limit(live).as_ref(),
                    true,
                    None,
                    None,
                )?;
                if scan.is_some() {
                    projection.search = scan.take();
                }
                if results {
                    *current.borrow_mut() = Some(projection.policy.clone());
                }
                dependencies = std::mem::take(&mut projection.dependencies);
                answer(&mut dependencies);
                if delta && !dependencies.is_disjoint(&live.notes.busy_sources.borrow()) {
                    return None;
                }
                self.project(
                    live,
                    peer,
                    &installed,
                    &verified,
                    assets.as_deref(),
                    &request,
                    projection,
                    &mut dependencies,
                    &mut failure,
                    scan,
                    delta,
                    holds.borrow().clone(),
                )
            };
            let mut rendered = evaluate(named, &mut scan);
            if scan.is_some() {
                // A posting list cannot represent this query. Load all
                // contributors under the same snapshot and policy.
                rendered = evaluate(None, &mut scan);
            }
            dependencies.extend(failed.replace(outer).into_iter().flatten());
            answer(&mut dependencies);
            (rendered, failure, dependencies)
        };
        // All deltas at one publication observe expiry at the same instant.
        let time = fanout
            .as_ref()
            .map_or_else(|| crate::lifecycle::now() / 1000, |f| f.time);
        let evaluate = || {
            let compare = || {
                // A tab can close during a refresh. A later read of an
                // instance then lacks the session of the first read.
                let comparable =
                    |asked: &BTreeSet<_>| live.notes.comparable(asked) && peer.registered();
                if !check_loads() || names.is_none() {
                    return self.window.evaluate(plan, names, compute, comparable);
                }
                let sources = super::compose::CheckedSources::new(&live.notes);
                self.window.evaluate(
                    plan,
                    names,
                    |named| {
                        let result = compute(named.clone());
                        if named.is_some() && sources.republished() {
                            return compute(named);
                        }
                        result
                    },
                    comparable,
                )
            };
            commonfabric_core_store::binding::Reader::with_snapshot(&live.reader, time, compare)
                .ok()
        };
        let (rendered, failure, dependencies) = if let Some(cache) = fanout
            && !check_loads()
            && let Some(key) = Group::new(
                peer,
                demand,
                &installed,
                &request,
                self.browser.is_some(),
                self.window.session_independent,
                self.holds.as_ref(),
            ) {
            if let Some((image, deps)) = cache.images.get(&key) {
                (Some(image.clone()), None, deps.clone())
            } else {
                let result = evaluate()?;
                // An image that lacks a source is not kept, because its next
                // viewer would not learn that something is missing. The
                // dependencies do not name each such source: another space
                // does not say what an instance that failed there has read.
                if let Some(image) = &result.0
                    && live.notes.busy_sources.borrow().is_empty()
                {
                    cache.images.insert(key, (image.clone(), result.2.clone()));
                }
                result
            }
        } else {
            evaluate()?
        };
        let session = BrowserSession {
            principal: did(&peer.session.principal.0),
            id: peer.id.to_vec(),
        };
        if self.defer(live, delta, &dependencies) {
            let policy = current.take()?;
            let release = Release {
                plan: &verified,
                session: &session,
                policy: &policy,
            };
            let bytes = self.browser.as_ref()?.release_results(
                sub,
                peer,
                tables,
                &mut self.window.recipient,
                release,
                self.positions,
            )?;
            self.unchanged = false;
            return Some(Released::Ready(bytes));
        }
        self.limit = failure.and_then(|(error, visible)| {
            if visible && error.cause == commonfabric_core_exec::Refusal::Limit {
                error.bound
            } else {
                None
            }
        });
        let mut rendered = rendered?;
        self.holds = rendered.holds.take();
        if demand.branch.is_none() {
            crate::exec_core::window::retain_requests(
                plan,
                rendered.image.keys().map(|&(view, _)| view),
                &mut rendered.missing_requests,
            );
            self.missing_requests = std::mem::take(&mut rendered.missing_requests);
        }
        self.mounted_membership = rendered.mounted_membership;
        // A provider may have no subscribers of its own. Keep its upstream
        // cuts on this demand so a leaf commit reaches the final reader.
        self.upstream.clear();
        for (&(recipient, handle, ..), provider) in live.notes.foreign.borrow().iter() {
            if recipient == peer.id && dependencies.contains(handle.as_bytes()) {
                self.upstream.extend(provider.upstream());
            }
        }
        use crate::exec_core::Target;
        let mut targets = BTreeSet::new();
        if !dependencies.is_disjoint(&live.notes.remote_dependencies.borrow()) {
            targets.extend(dependencies.iter().copied().map(Target::Handle));
        }
        for wish in installed
            .plan
            .wishes()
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
        // Rows of a configured instance can have the person who wrote them as
        // their owner, so each change to the relations counts for its page.
        let configured = installed.ui.as_ref().is_some_and(super::Ui::configured);
        let instances = (!configured).then(|| {
            let read = dependencies.iter().copied();
            read.chain([self.instance]).collect()
        });
        live.with_space_engine(|engine| {
            self.window.observe(
                engine,
                &rendered.pins,
                targets,
                instances,
                peer.session.principal,
            );
            Ok(())
        })
        .ok()?;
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
            let checked = installed.checked()?;
            let mut browser = self.browser.take()?;
            let mut recipient =
                std::mem::replace(&mut self.window.recipient, Recipient::new(session.clone()));
            self.positions = rendered.positions;
            self.expiry = rendered.expiry;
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
                &mut self.window.recipient,
                &installed,
                assets.as_deref(),
                release,
                request,
                &rendered,
                delta,
            )?;
            self.positions = rendered.positions;
            self.expiry = rendered.expiry;
            self.dependencies = dependencies;
            self.unchanged = browser.unchanged;
            if let Some(rooms) = &mut self.presence {
                use commonfabric_core_protocol::presence::{Channel, Owner, Room};

                // Only the checked recipient can authorize a room. A refusal
                // replaces all grants for this subscription with an empty set.
                rooms.clear();
                if let Some(cap) = peer.direct_read(live).filter(|role| role.can_read())
                    && let Ok(grants) = self.window.recipient.presence_grants(sub, &verified, cap)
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
        let expiry = rendered.expiry;
        let (bytes, positions, unchanged) = live
            .with_space_engine(|engine| {
                Ok(self.window.release_rows(
                    engine,
                    peer,
                    &verified,
                    session,
                    request,
                    demand.request,
                    demand.window.count,
                    rendered,
                    tables,
                    delta,
                ))
            })
            .ok()??;
        self.dependencies = dependencies;
        self.positions = positions;
        self.expiry = expiry;
        self.unchanged = unchanged;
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
}

pub(super) struct PreviewRows {
    entries: Vec<client::ConfirmedRow>,
    /// The relations of which `entries` has every row that the reader can have.
    complete: BTreeSet<super::RelationId>,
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
        complete: &BTreeSet<super::RelationId>,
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
            complete: complete.clone(),
            reservation,
        })
    }
}

pub(in crate::directory) struct Preview {
    membership_position: u64,
    reader: Option<commonfabric_core_store::events::PrincipalId>,
    checked: std::sync::Arc<PlanAsset>,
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
        let (caller, display) = policy.session(&self.session, 0, &labels).ok()?;
        let missing = client::MissingTarget::Gone {
            loaded: &|r| self.rows.complete.contains(&r),
            reader: caller.clearance(),
        };
        let mut world =
            client::materialize_with(&policy, plan, rows, &mut labels, &classes, missing).ok()?;
        super::inputs::attach(plan, &policy, &mut world)?;
        crate::exec_core::composition::Frame::prepare(plan, &mut world, &mut labels).ok()?;
        world.wishes.reset(live.core.space_id());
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
        let template = plan.views[&read.window.slot].template.is_some();
        let mut image = super::bindings::view_image(
            plan,
            &request,
            &eval,
            &display,
            &mut labels,
            template,
            None,
        )
        .ok()?;
        // A new internal destination needs a fresh authority lookup.
        let mut needs_address = false;
        views::release_links(
            plan,
            &crate::auth::did(&peer.session.principal.0),
            &mut image,
            |_| {
                needs_address = true;
                None
            },
        );
        if needs_address || (!peer.verified.list_reason && views::has_reason(&image)) {
            return None;
        }
        // Speculative setters require per-space state and no policy bindings.
        policy.inputs.clear();
        let release = Release {
            plan: &verified,
            session: &self.session,
            policy: &policy,
        };
        let (mut bytes, _, unchanged) = read.window.checked_delta(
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
        let mut delivery = read.window.delivery.clone()?;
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

/// The classes of the rows that a page of hits comes from, which are not
/// loaded. It keeps each label that the search asked for.
struct StoredClasses<'a> {
    store: &'a LabelStore,
    found: RefCell<BTreeMap<u32, TimedLabel>>,
}

impl Classes for StoredClasses<'_> {
    fn label(&self, class: u32, labels: &mut LabelDictionary) -> Option<TimedLabel> {
        let mut found = self.found.borrow_mut();
        if let Some(label) = found.get(&class) {
            return Some(label.clone());
        }
        let shape = super::cursor::resolved_class(self.store, class)?;
        let label = labels.intern(super::bindings::portable(shape)?).ok()?;
        found.insert(class, label.clone());
        Some(label)
    }
}

impl Projection {
    /// Loads winning rows before the evaluator walks the mounted templates.
    /// Nested lists use their own authored bounds and no client cursor.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_search(
        &mut self,
        live: &Live,
        request: &mut client::BrowserSubscription,
        installed: &InstancePlan,
        verified: &super::VerifiedPlan,
        reference: bool,
        failure: &mut Option<(super::bindings::ReadFailure, bool)>,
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
                        !self.borrowed.contains_key(&site.relation)
                            && super::cursor::local_fields(&installed.plan, site.relation)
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
                .map(|site| super::TextRead { query, site })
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
        let classes = StoredClasses {
            store: &self.classes,
            found: Default::default(),
        };
        let result = live
            .reader
            .borrow_mut()
            .read(|snapshot| {
                let source = Postings {
                    snapshot,
                    sites: &sites,
                    expired: &Default::default(),
                    classes: &classes,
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
                *failure = Some((super::bindings::ReadFailure { cause, bound: None }, false));
            })
            .ok()?;
        let Some(mut result) = result else {
            let mut site = sites[&query].clone();
            site.scan_only = true;
            *scan = Some(super::TextRead { query, site });
            return None;
        };
        let mut resolved = classes.found.into_inner();
        let mut selected: Vec<_> = result
            .rows
            .drain(..)
            .map(|row| client::ConfirmedRow {
                relation,
                row: row.into(),
            })
            .collect();
        live.reader
            .borrow_mut()
            .read(|s| super::layout::fit_earlier_plan(&installed.plan, s, &mut selected))
            .ok()?;
        for client::ConfirmedRow { row, .. } in &selected {
            for &id in row
                .field_labels
                .values()
                .chain([&row.labels.existence, &row.labels.derived])
            {
                if let std::collections::btree_map::Entry::Vacant(slot) = resolved.entry(id) {
                    let label = super::bindings::portable(super::cursor::resolved_class(
                        &self.classes,
                        id,
                    )?)?;
                    slot.insert(labels.intern(label).ok()?);
                }
            }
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

/// One space writer supplies the committed dictionary and image positions for
/// a publication. Each recipient still computes its own clearance and policy.
#[derive(Clone, Default)]
pub(super) struct Publication(Rc<Cell<Option<Inputs>>>);

type Imports = (PlanHash, std::sync::Arc<crate::http::PlanAssets>);

struct Inputs {
    version: Option<(u64, i64)>,
    imports: Option<Imports>,
    epoch: u64,
    classes: LabelStore,
    head: ImagePositions,
}

pub(super) struct PublicationRead {
    version: Option<(u64, i64)>,
    imports: Option<Imports>,
    publication: Publication,
    epoch: u64,
    head: ImagePositions,
}

impl PublicationRead {
    pub(super) fn load(
        snapshot: &Snapshot<'_>,
        store: &Store,
        publication: Option<&Publication>,
    ) -> Option<(LabelStore, ImagePositions, Option<Self>)> {
        let stable = publication.zip(snapshot.stable_epoch());
        let version = snapshot.reader_version();
        let (classes, head, imports) = if let Some((publication, epoch)) = stable
            && let Some(inputs) = publication.0.take()
            && inputs.epoch == epoch
            && inputs.version == version
        {
            (inputs.classes, inputs.head, inputs.imports)
        } else {
            (
                LabelStore::load_with_writer(snapshot, store).ok()?,
                snapshot.image_positions().ok()?,
                None,
            )
        };
        let read = stable.map(|(publication, epoch)| Self {
            version,
            imports,
            publication: publication.clone(),
            epoch,
            head: head.clone(),
        });
        Some((classes, head, read))
    }

    /// Reuse only the verified imports of the same root under this
    /// publication's writer. Each recipient resolves its lock and handles.
    pub(super) fn imports(
        &mut self,
        live: &Live,
        hash: PlanHash,
    ) -> Option<std::sync::Arc<crate::http::PlanAssets>> {
        let store = live.core.store();
        if self.version.is_none() || store.plan_cache_epoch().1 != self.epoch {
            return live.application.assets(store, hash).ok();
        }
        if let Some((root, assets)) = &self.imports
            && *root == hash
        {
            return Some(assets.clone());
        }
        let assets = live.application.assets(store, hash).ok()?;
        self.imports = Some((hash, assets.clone()));
        Some(assets)
    }

    pub(super) fn finish(self, classes: LabelStore) {
        self.publication.0.set(Some(Inputs {
            version: self.version,
            imports: self.imports,
            epoch: self.epoch,
            classes,
            head: self.head,
        }));
    }
}

/// Exists for one publication under one space writer. Role, clearance,
/// catalog and input bindings are fixed for a direct principal in this turn.
pub(in crate::directory) struct Fanout {
    pub(in crate::directory) time: u64,
    publication: Option<Publication>,
    images: BTreeMap<Group, (Rendered, BTreeSet<[u8; 32]>)>,
    plans: BTreeMap<PlanHash, PublicationPlan>,
}

type PublicationPlan = (std::sync::Arc<PlanAsset>, Option<Vec<u8>>);

impl Fanout {
    pub(in crate::directory) fn new(subscribers: usize) -> Self {
        Self {
            time: crate::lifecycle::now() / 1000,
            publication: (subscribers > 1).then(Publication::default),
            images: Default::default(),
            plans: Default::default(),
        }
    }

    // Only the code and lock of an installation are common to the publication.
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

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    session: Option<[u8; 32]>,
    authority: String,
    principal: [u8; 32],
    redaction: [u8; 32],
    instance: [u8; 32],
    hash: PlanHash,
    browser: bool,
    /// Whether the page can show the reason in the place of a list.
    list_reason: bool,
    abilities: Abilities,
    /// The views that the browser can compute, after the first delivery.
    computed: Option<Vec<ViewId>>,
    view: ViewId,
    parameters: Vec<u8>,
    cursor: Vec<u8>,
    count: u32,
}

/// What the browser of a session can do.
fn abilities(peer: &Peer) -> Abilities {
    Abilities {
        parts: peer.verified.parts,
        computed_views: peer.verified.computed_views,
        computed_links: peer.verified.computed_links,
        looked_up_values: peer.verified.looked_up_values,
        computed_files: peer.verified.computed_files,
        removed_rows: peer.verified.removed_rows,
    }
}

impl Group {
    fn new(
        peer: &Peer,
        demand: &Demand,
        installed: &InstancePlan,
        request: &client::BrowserSubscription,
        browser: bool,
        independent: bool,
        holds: Option<&Holds>,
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
            list_reason: peer.verified.list_reason,
            abilities: abilities(peer),
            computed: holds.map(|holds| holds.views().collect()),
            view: request.view,
            parameters: demand.parameters.clone(),
            cursor: demand.window.cursor.clone(),
            count: demand.window.count,
        })
    }
}

#[test]
fn a_publication_reads_the_dictionary_once_until_the_next_write() {
    use commonfabric_core_kernel::{Atom, Label};

    let mut store = Store::open_in_memory().unwrap();
    let mut writer = LabelStore::open(&store).unwrap();
    let private = |name: &str| Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        integrity: vec![],
    };
    let first = writer
        .write(&mut store, |tx| tx.intern_class(private("first")))
        .unwrap();
    let mut reader = store.reader().unwrap();
    let publication = Publication::default();
    reader.read(|_| Ok(())).unwrap();
    reader.take_work();
    reader.read(|_| Ok(())).unwrap();
    let empty = reader.take_work().rows_read;
    let mut read = |store: &Store, id| {
        let (labels, _, next) = reader
            .read(
                |snapshot| Ok(PublicationRead::load(snapshot, store, Some(&publication)).unwrap()),
            )
            .unwrap();
        assert!(labels.class_shape(id).is_some());
        next.unwrap().finish(labels);
        reader.take_work().rows_read
    };
    assert!(read(&store, first) > empty);
    assert_eq!(read(&store, first), empty);

    // This write has no sequencer entry. The log position alone would leave
    // the next recipient with a dictionary that lacks the new class.
    let second = writer
        .write(&mut store, |tx| tx.intern_class(private("second")))
        .unwrap();
    assert!(read(&store, second) > empty);
    assert_eq!(read(&store, second), empty);
}

#[test]
fn a_publication_reloads_imports_after_a_write_on_another_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store");
    let store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    let publication = Publication::default();
    let mut read = || {
        let (classes, _, read) = reader
            .read(|snapshot| {
                Ok(PublicationRead::load(snapshot, &store, Some(&publication)).unwrap())
            })
            .unwrap();
        let mut read = read.unwrap();
        let reuse = read.imports.is_some();
        read.imports = Some((PlanHash([1; 32]), Default::default()));
        read.finish(classes);
        reuse
    };
    assert!(!read());
    assert!(read());
    rusqlite::Connection::open(path)
        .unwrap()
        .execute("INSERT INTO meta(k, v) VALUES ('marker', X'01')", [])
        .unwrap();
    assert!(!read());
}
