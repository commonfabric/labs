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
    plan::{PlanTable, ViewId},
};
use std::collections::BTreeMap;

pub(crate) struct Read {
    grouped: commonfabric_core_exec::eval::indexed::groups::Demand,
    initial: Option<Box<InstancePlan>>,
    delivery: Option<Delivery>,
    pub(super) browser: Option<super::ui::Browser>,
    instance: [u8; 32],
    hash: commonfabric_core_ir::plan::PlanHash,
    pub(super) slot: ViewId,
    recipient: Recipient,
    pub positions: Positions,
    pub(in crate::directory) unchanged: bool,
    pub(in crate::directory) deferred: bool,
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
        let image = self.recipient.views(sub)?;
        let root = image.iter().find_map(|((id, _), output)| {
            if id.0 != at.view && !(self.delivery.is_some() && self.slot == *id) {
                return None;
            }
            let row = output.rows.iter().find(|r| {
                r.id.as_bytes() == &at.row
                    || (at.row == [0; 32] && output.rows.len() == 1 && self.slot == *id)
            })?;
            row.fields.get(&at.column)
        });
        // EFFECT-59 checks only delivered columns, both here and on the
        // fresh release at fetch time. Support rows cannot supply a file.
        let mounts = self.recipient.mounts(sub);
        let owner = image
            .get(&(self.slot, 0))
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
            instance,
            hash: plan.hash,
            grouped: Default::default(),
            initial: Some(Box::new(plan)),
            slot,
            browser,
            delivery,
            recipient: Recipient::new(BrowserSession {
                principal: did(&peer.session.principal.0),
                id: peer.id.to_vec(),
            }),
            positions: Positions::default(),
            unchanged: false,
            deferred: false,
            dependencies: Default::default(),
            limit: None,
        })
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

    pub fn release(
        &mut self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        tables: &mut Dictionaries,
        delta: bool,
    ) -> Option<Vec<u8>> {
        self.limit = None;
        self.deferred = false;
        // The first release shares the subscription's authenticated turn.
        // Every subsequent release reopens the branch under live authority.
        let mut installed = match self.initial.take() {
            Some(plan) => *plan,
            None => self.current(live, peer, demand.branch)?,
        };
        if self.browser.is_some() {
            installed.ui = Some(super::Ui::load(
                live.core.store(),
                &installed.plan,
                self.instance,
            )?);
            self.browser.as_mut()?.attach(
                live,
                peer,
                demand.branch.unwrap_or(0),
                self.instance,
                self.hash,
            );
            let projection = live.projection(peer, self.instance, &installed, true)?;
            if self.defer(live, delta, &projection.dependencies) {
                return None;
            }
            let positions = projection.positions;
            let mut dependencies = projection.dependencies.clone();
            let bytes = self.browser.as_mut()?.release(
                live,
                peer,
                demand,
                sub,
                tables,
                &mut self.recipient,
                &installed,
                projection,
                &mut dependencies,
                delta,
            );
            if bytes.is_none() {
                self.defer(live, delta, &dependencies);
                return None;
            }
            self.positions = positions;
            self.dependencies = dependencies;
            return bytes;
        }
        if self.delivery.is_none() {
            self.sponsor(live, &installed, crate::lifecycle::now() as i64)?;
        }
        // A linked view needs the verified imports of this exact installation.
        let assets;
        let verified = if installed.branch.is_none() && !installed.plan.sub_plans.is_empty() {
            assets = crate::http::PlanAssets::from_store(live.core.store(), installed.hash).ok()?;
            assets.root(installed.hash)?.installed.verified()
        } else {
            commonfabric_core_verify::verify_plan(&installed.plan).ok()?
        };
        if installed.branch.is_none()
            && live
                .core
                .store()
                .installation(installed.plan.header.lineage)
                .ok()?
                .is_some()
        {
            installed.ui = Some(super::Ui::load(
                live.core.store(),
                &installed.plan,
                self.instance,
            )?);
        }
        let skip = installed.plan.queries[&installed.plan.views[&self.slot].query].row_set_mode
            == commonfabric_core_ir::plan::RowSetMode::Skip;
        let compute = |named| {
            let mut failure = None;
            let mut deferred = None;
            let mut scan = None;
            let mut evaluate = |named, scan: &mut Option<super::TextRead>| {
                let mut projection =
                    live.projection_of(peer, self.instance, &installed, skip, named)?;
                if scan.is_some() {
                    projection.search = scan.take();
                }
                if delta
                    && !projection
                        .dependencies
                        .is_disjoint(&live.application.busy_sources.borrow())
                {
                    deferred = Some(projection.dependencies);
                    return None;
                }
                self.compute(
                    live,
                    peer,
                    demand,
                    sub,
                    &installed,
                    &verified,
                    projection,
                    delta,
                    &mut failure,
                    scan,
                )
            };
            let mut computed = evaluate(named, &mut scan);
            if scan.is_some() {
                // A posting list cannot represent this query. Load all
                // contributors under the same snapshot and policy.
                computed = evaluate(None, &mut scan);
            }
            (computed, failure, deferred)
        };
        let params = commonfabric_core_abi::view_parameters(&demand.parameters)?;
        let mut names = super::reads::view(
            &installed.plan,
            self.slot,
            &params,
            demand
                .window
                .cursor
                .is_empty()
                .then_some(demand.window.count),
        );
        if let Some(named) = &mut names {
            named.demand(&self.grouped);
        }
        let pin = check_loads() || names.as_ref().is_some_and(|n| n.indexed());
        let compare = || {
            let (computed, failure, deferred) = compute(names);
            if check_loads() {
                let (whole, other, other_deferred) = compute(None);
                assert_eq!(
                    deferred.is_some(),
                    other_deferred.is_some(),
                    "CF_CHECK_LOADS: view {:?} defer",
                    self.slot
                );
                assert_eq!(
                    computed.as_ref().map(Computed::sent),
                    whole.as_ref().map(Computed::sent),
                    "CF_CHECK_LOADS: view {:?} frame",
                    self.slot
                );
                assert_eq!(
                    failure.map(|(error, _)| error),
                    other.map(|(error, _)| error),
                    "CF_CHECK_LOADS: view {:?} refusal",
                    self.slot
                );
                // Only the full projection can contain unrelated withheld rows.
                if let (Some((error, visible)), Some((_, all_visible))) = (failure, other) {
                    assert!(
                        visible == all_visible
                            || (error.bound.is_some() && visible && !all_visible),
                        "CF_CHECK_LOADS: view {:?} disclosure",
                        self.slot
                    );
                }
            }
            (computed, failure, deferred)
        };
        let (computed, failure, deferred) = if pin {
            commonfabric_core_store::binding::Reader::with_snapshot(
                &live.reader,
                crate::lifecycle::now() / 1000,
                compare,
            )
            .ok()?
        } else {
            compare()
        };
        if let Some(dependencies) = deferred {
            self.defer(live, delta, &dependencies);
            return None;
        }
        self.limit = failure.and_then(|(error, visible)| {
            if visible && error.cause == commonfabric_core_exec::Refusal::Limit {
                error.bound
            } else {
                None
            }
        });
        let Computed {
            mut bytes,
            next,
            mut positions,
            dependencies,
            unchanged,
        } = computed?;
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
        Some(bytes)
    }

    /// Evaluates the view over one projection and checks what the recipient
    /// may be sent. The underlying cause and permission to disclose
    /// its detail are independent.
    #[allow(clippy::too_many_arguments)]
    fn compute(
        &self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        installed: &InstancePlan,
        verified: &commonfabric_core_verify::VerifiedPlan<'_>,
        projection: Projection,
        delta: bool,
        failure: &mut Option<(super::ui::ReadFailure, bool)>,
        scan: &mut Option<super::TextRead>,
    ) -> Option<Computed> {
        let Projection {
            mut policy,
            session,
            mut world,
            search,
            mut labels,
            positions,
            mut dependencies,
            classes,
            ..
        } = projection;
        let (caller, display) = policy.session(&session, 0, &labels).ok()?;
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let params = commonfabric_core_abi::view_parameters(&demand.parameters)?;
        let view = self.slot;
        let ViewWindow { cursor, count } = &demand.window;
        if *count > 65536 {
            return None;
        }
        let window = commonfabric_core_exec::subs::ViewWindow {
            after: if cursor.is_empty() {
                None
            } else {
                Some(Id::from_bytes(cursor.as_slice().try_into().ok()?))
            },
            count: Some(*count),
        };
        let mut page = window.clone();
        let mut prepared = None;
        // A whole-relation check can exceed the VM array bound. Use the
        // independent scan scorer there, with the persisted entry numbers.
        let query = installed.plan.views[&view].query;
        let reference = check_loads()
            && search.is_none()
            && world.rows.len() > 1_000
            && installed.branch.is_none()
            && commonfabric_core_exec::eval::postings::Site::windowed(
                &installed.plan,
                &installed.plan.queries[&query],
            )
            .is_some();
        let search = if reference {
            live.reader
                .borrow_mut()
                .read(|s| {
                    super::ExecSpaceCore::directory_site(s, &installed.plan, installed.hash, query)
                })
                .ok()?
                .map(|site| super::TextRead {
                    site,
                    classes: Default::default(),
                })
        } else {
            search
        };
        if let Some(search) = search {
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
                &world,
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
                            owner: &self.instance,
                            after: page.after,
                            count: *count as usize,
                            reference,
                        },
                        &mut labels,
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
                            super::ui::portable(super::reads::resolved_class(&classes, id)?)?;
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
                &mut world,
                &policy,
                &installed.plan,
                selected,
                &resolved,
                &labels.public(),
                &Default::default(),
            )
            .ok()?;
            if result.cursor_applied {
                page.after = None;
            }
            prepared = Some(result);
        }
        let mut eval = Evaluator::new(
            verified,
            &world,
            &caller,
            &live.application.identity,
            &query_bindings,
            &authority,
        );
        eval.prepared_search = prepared.as_ref();
        let subscription = client::BrowserSubscription {
            id: sub,
            space: live.core.space_id().to_vec(),
            instance: self.instance.to_vec(),
            plan: installed.hash,
            view,
            params,
            window: page,
        };
        let template = installed.plan.views[&view].template.is_some();

        let mut image = match super::ui::view_image(
            &installed.plan,
            &subscription,
            &eval,
            &display,
            &mut labels,
            template,
        ) {
            Ok(image) => image,
            Err(reached) => {
                // The session learns the bound only where it may be shown
                // every row the evaluation was given.
                let visible = reached.bound.is_some()
                    && world.rows.iter().all(|(_, row)| {
                        row.fields
                            .values()
                            .map(|field| &field.label)
                            .chain([&row.existence])
                            .all(|label| labels.can_access_id(&display, label) == Ok(true))
                    });
                *failure = Some((reached, visible));
                return None;
            }
        };
        live.release_links(peer, &installed.plan, &mut image, &mut dependencies);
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
                return None;
            }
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
        let release = Release {
            plan: verified,
            session: &session,
            policy: &policy,
        };
        let (bytes, next, unchanged) = if delta {
            let edits = views::diff(self.recipient.views(sub)?, &image);
            let unchanged = edits.values().all(|changes| changes.is_empty());
            let frame = client::Frame {
                sequence: 1,
                plans: vec![],
                settlements: vec![],
                deltas: vec![client::ConfirmedDelta {
                    subscription: sub,
                    request_id: Some(demand.request),
                    window: Some(window),
                    policy: Some(policy.clone()),
                    space_position: positions.space,
                    user_position: positions.user,
                    edits: vec![],
                }],
            };
            let checked = CheckedFrame::check_views(
                &frame,
                &classes,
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
            (f.deltas.pop()?.delta, checked.into_recipient(), unchanged)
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
        Some(Computed {
            bytes,
            next,
            positions,
            dependencies,
            unchanged,
        })
    }
}

/// What one release computed from a projection.
struct Computed {
    /// The rows or the delta as the recipient decodes them, with their
    /// labels.
    bytes: Vec<u8>,
    next: Recipient,
    positions: Positions,
    dependencies: std::collections::BTreeSet<[u8; 32]>,
    unchanged: bool,
}

impl Computed {
    /// The parts a client or a later release can observe.
    fn sent(&self) -> (&[u8], Positions, &std::collections::BTreeSet<[u8; 32]>) {
        (&self.bytes, self.positions, &self.dependencies)
    }
}

/// Whether `CF_CHECK_LOADS` asks each read to be computed a second time
/// from every relation and compared.
pub(super) fn check_loads() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CF_CHECK_LOADS").is_some())
}
