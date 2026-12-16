//! Browser projections over the checked branch image. Only singleton inputs
//! and their references travel as local rows. Collection windows are evaluated
//! at the branch position and released through the browser's sink checks.

use super::*;
use crate::{
    directory::views::Demand,
    exec_core::install,
    protocol::{Dictionaries, ServerMessage, SubscribeMessage},
};
use commonfabric_core_exec::{
    client::{
        BrowserSubscription, RowEdit,
        release::{CheckedFrame, Recipient, Release},
        views,
    },
    eval::{Evaluator, constant_datum},
    space_instance::PrincipalId,
};
use commonfabric_core_kernel::{FactoredLabel, IntegrityPattern, Label};
use commonfabric_core_store::schema::Value;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, Weak},
};

pub(in crate::directory) struct Ui {
    pub(super) inputs: Option<Vec<[u32; 3]>>,
    pub(super) edits: std::cell::RefCell<Controls>,
}

impl Ui {
    pub(super) fn load(store: &Store, plan: &ExecutablePlan, instance: [u8; 32]) -> Option<Self> {
        let lineage = plan.header.lineage;
        let configured = install::configured(store, lineage)
            .ok()?
            .is_some_and(|root| root.id.as_bytes() == &instance);
        let inputs = if configured {
            Some(install::bindings(store, plan).ok()?.inputs)
        } else {
            None
        };
        Some(Self {
            inputs,
            edits: Default::default(),
        })
    }

    pub(super) fn supplied(&self, store: &Store, actor: PrincipalId) -> Option<u32> {
        let label = FactoredLabel::try_from(event::authored(actor)).ok()?;
        LabelStore::open(store).ok()?.find_class(&label)
    }

    pub(super) fn configured(&self) -> bool {
        self.inputs.is_some()
    }

    /// Resolves principal-dependent classes from the live catalog. A branch
    /// cannot install new authority to satisfy a missing binding.
    pub(super) fn bind(
        &self,
        plan: &ExecutablePlan,
        policy: &mut BrowserPolicy,
        store: &LabelStore,
        actor: PrincipalId,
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
        let name = did(&actor.0);
        for (&id, definition) in &plan.policies {
            let label = crate::exec_core::audience(definition, &name, &BTreeMap::new()).ok()?;
            let class = store.find_class(&FactoredLabel::try_from(label).ok()?)?;
            policy.bindings.insert(id, class);
            if definition.integrity != IntegrityExpr::None {
                let mut floor = vec![];
                integrity(&definition.integrity, &name, &mut floor)?;
                policy.floors.insert(id, floor);
            }
        }
        Some(())
    }
}

pub(super) fn integrity(
    expr: &IntegrityExpr,
    principal: &str,
    floor: &mut Vec<IntegrityPattern>,
) -> Option<()> {
    match expr {
        IntegrityExpr::All { terms } if !terms.is_empty() => {
            for term in terms {
                integrity(term, principal, floor)?;
            }
        }
        IntegrityExpr::Any { terms } if terms.len() == 1 => integrity(&terms[0], principal, floor)?,
        IntegrityExpr::Atom { atom } if atom.guards.is_empty() && atom.evidence.is_empty() => {
            let [parameter] = atom.parameters.as_slice() else {
                return None;
            };
            if let AtomParameter::Text { value } = parameter
                && atom.kind == commonfabric_core_compiler::POLICY_CERTIFIED
            {
                let id = String::from_utf16(&value.to_utf16()).ok()?;
                if id.is_empty() {
                    return None;
                }
                floor.push(IntegrityPattern::PolicyCertified {
                    policy_id: Some(id),
                    enforcer: None,
                });
                return Some(());
            }
            let subject = match parameter {
                AtomParameter::Context {
                    value: ContextValue::Principal,
                } => principal.to_owned(),
                AtomParameter::Principal { value } => String::from_utf16(&value.to_utf16()).ok()?,
                _ => return None,
            };
            floor.push(match atom.kind {
                atom_kind::REPRESENTS_PRINCIPAL => {
                    IntegrityPattern::RepresentsPrincipal { subject }
                }
                atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                    sender: Some(subject),
                    message_id: None,
                },
                _ => return None,
            });
        }
        _ => return None,
    }
    Some(())
}

pub(super) fn portable(shape: &FactoredLabel) -> Option<Label> {
    shape.exchange_units().is_empty().then(|| Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    })
}

pub(super) fn local_rows(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    rows: &[ConfirmedRow],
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
    let mut local = vec![];
    while let Some(id) = pending.pop_first() {
        if let Some(row) = available.remove(&id) {
            for value in row.row.fields.values() {
                references(value, &mut pending);
            }
            let mut row = row.clone();
            row.row.visibility.clear();
            local.push(row);
        }
    }
    local
}

type Key = ([u8; 32], u64, [u8; 32], PlanHash);
pub(super) type Controls = BTreeMap<FieldUse, views::Field>;
type State = Arc<Mutex<Controls>>;

pub(super) fn is_directory(installed: &InstancePlan) -> bool {
    installed.branch.is_none() && !installed.ui.as_ref().is_some_and(Ui::configured)
}

/// EFFECT-59 requires a checked child window for file fetches. Configured
/// roots can compose locally only when no linked template renders a file.
fn project_windows(
    installed: &InstancePlan,
    assets: Option<&crate::http::PlanAssets>,
) -> Option<bool> {
    if is_directory(installed) {
        return Some(true);
    }
    let Some(assets) = assets else {
        return Some(false);
    };
    for hash in assets.delivery_hashes([installed.hash]).ok()? {
        if hash == installed.hash {
            continue;
        }
        let child = assets.entries.get(&hash)?.installed.verified();
        if child
            .templates
            .values()
            .flat_map(|t| t.holes.values())
            .any(|hole| {
                matches!(
                    hole.sink,
                    SinkClass::BlobSource
                        | SinkClass::InsideLink
                        | SinkClass::OutsideLink
                        | SinkClass::Title
                )
            })
        {
            return Some(true);
        }
    }
    Some(false)
}

/// Validates an absolute web destination without fetching it.
fn web_url(url: &str) -> bool {
    let Ok(uri) = url.parse::<axum::http::Uri>() else {
        return false;
    };
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri
            .authority()
            .is_some_and(|a| !a.host().is_empty() && !a.as_str().contains('@'))
        && !url.contains('\\')
}

impl Live {
    // RULING-PENDING(LABEL-109) Resolve as the recipient, including the
    // target's existence label and deployment authority, before release.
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
            remote = self.source(target.space)?;
            (&*remote, *target.instance.as_bytes())
        } else {
            (self, id)
        };
        let role = peer.access(live).filter(|r| r.can_read())?;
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

    pub(super) fn release_links(
        &self,
        peer: &Peer,
        plan: &ExecutablePlan,
        image: &mut views::Image,
        dependencies: &mut BTreeSet<[u8; 32]>,
    ) {
        views::release_links(
            plan,
            image,
            |id| self.link_address(peer, id, dependencies),
            web_url,
        );
    }
}

pub(super) fn collection(
    live: &Live,
    installed: &InstancePlan,
    labels: &LabelDictionary,
) -> Option<Option<crate::exec_core::composition::Collection>> {
    if !is_directory(installed) {
        return Some(None);
    }
    let Some(input) = inputs::member_input(&installed.plan) else {
        return Some(None);
    };
    let program = compose::Program::load(live, installed)?;
    Some(Some(
        crate::exec_core::composition::Collection::new(
            &program.declaration(),
            input,
            labels.public(),
        )
        .ok()?,
    ))
}

type Defaults = BTreeMap<FieldUse, (views::Field, Option<commonfabric_core_exec::Datum>)>;

/// CLIENT-90 binds a review to the same session-scoped controls used to
/// project the mounted template, including conditionally visible actions.
pub(super) fn apply_controls(
    controls: &State,
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    world: &mut World,
    labels: &mut LabelDictionary,
) -> Option<Defaults> {
    let mut saved = BTreeMap::new();
    for (field, packed) in controls.lock().ok()?.iter() {
        let key = client::session_key(policy.instance, field.relation, policy.partition);
        let ty = &plan.relations[&field.relation].fields[&field.field].ty;
        let value = packed.restore(plan, ty, labels).ok()?;
        let default = world.rows.get_mut(&key)?.fields.insert(field.field, value);
        saved.insert(field.clone(), (packed.clone(), default));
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
    for (field, (_, default)) in saved {
        let key = client::session_key(policy.instance, field.relation, policy.partition);
        let fields = &mut world.rows.get_mut(&key)?.fields;
        if let Some(value) = default {
            fields.insert(field.field, value);
        } else {
            fields.remove(&field.field);
        }
    }
    Some(())
}

/// A live subscription owns the only strong reference to its controls.
#[derive(Default)]
pub(super) struct Mounts(BTreeMap<Key, Weak<Mutex<Controls>>>);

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

pub(super) struct Browser {
    pub(super) paint: Option<Vec<u8>>,
    include_changes: bool,
    held: Vec<[u8; 32]>,
    providers: BTreeMap<[u8; 32], State>,
    controls: State,
    rows: BTreeMap<[u8; 32], RelationId>,
    window: Option<commonfabric_core_exec::subs::ViewWindow>,
}

impl Browser {
    pub(super) fn new(request: &SubscribeMessage) -> Self {
        Self {
            paint: None,
            providers: Default::default(),
            include_changes: request.include_changes,
            held: request.held_plan_hashes.clone(),
            controls: Default::default(),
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn release(
        &mut self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        tables: &mut Dictionaries,
        recipient: &mut Recipient,
        installed: &InstancePlan,
        mut projection: Projection,
        dependencies: &mut BTreeSet<[u8; 32]>,
        delta: bool,
    ) -> Option<Vec<u8>> {
        let plan = installed.plan.as_ref();
        let mut windows = windows::Windows::default();
        let assets = if installed.branch.is_none() && !plan.sub_plans.is_empty() {
            Some(
                live.application
                    .assets(live.core.store(), installed.hash)
                    .ok()?,
            )
        } else {
            None
        };
        let verified = if let Some(assets) = &assets {
            assets.root(installed.hash)?.installed.verified()
        } else {
            commonfabric_core_verify::verify_plan(plan).ok()?
        };
        let policy = &projection.policy;
        let session = &projection.session;
        let positions = projection.positions;
        let window = commonfabric_core_exec::subs::ViewWindow {
            after: if demand.window.cursor.is_empty() {
                None
            } else {
                Some(Id::from_bytes(
                    demand.window.cursor.as_slice().try_into().ok()?,
                ))
            },
            count: Some(demand.window.count),
        };
        if demand.window.count > 65536 {
            return None;
        }
        let request = BrowserSubscription {
            id: sub,
            space: live.core.space_id().to_vec(),
            instance: policy.instance.to_vec(),
            plan: installed.hash,
            view: ViewId(demand.view),
            params: commonfabric_core_abi::view_parameters(&demand.parameters)?,
            window: window.clone(),
        };
        let labels = &mut projection.labels;
        let world = &mut projection.world;
        let saved = apply_controls(&self.controls, plan, policy, world, labels)?;
        let (caller, display) = policy.session(session, 0, labels).ok()?;
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let mut eval = Evaluator::new(
            &verified,
            world,
            &caller,
            &live.application.identity,
            &bindings,
            &authority,
        );
        let project = project_windows(installed, assets.as_deref())?;
        let members = collection(live, installed, labels)?;
        if let Some(members) = &members {
            eval.query_bindings = Some(members);
        }
        let mut image = view_image(plan, &request, &eval, &display, labels, project).ok()?;
        windows.origins = projection.origins;
        if project {
            let collected =
                windows.collect(live, peer, &eval, &request, &display, &image, labels, 0, 0);
            dependencies.append(&mut windows.dependencies);
            if delta && !dependencies.is_disjoint(&live.application.busy_sources.borrow()) {
                return None;
            }
            collected?;
        }
        let check = if project {
            views::check_window
        } else {
            views::check
        };
        check(eval, &request, display, &image, labels).ok()?;
        live.release_links(peer, plan, &mut image, dependencies);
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
                        && let Some((control, Some(default))) = saved.get(field)
                    {
                        crate::exec_core::restore_editor(output, hole.field, control, default);
                    }
                }
            }
        }
        let mut policy = policy.clone();
        if project
            && plan
                .templates
                .values()
                .any(|t| !client::projected::sites(&t.root).is_empty())
        {
            policy.mounts = Some(windows.mounts);
        }
        let rows = if installed.branch.is_some() {
            projection.local
        } else {
            // The checked view already contains the selected fields. Shipping
            // entire singleton rows would require access to unrelated columns.
            policy
                .inputs
                .retain(|_, field| plan.relations[&field.relation].scope == Scope::PerSession);
            vec![]
        };
        let policy = &policy;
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
        let release = Release {
            plan: &verified,
            session,
            policy,
        };
        let current = rows
            .iter()
            .map(|r| (r.row.id, r.relation))
            .collect::<BTreeMap<_, _>>();
        let mut extra = vec![];
        for (hash, bytes) in windows.plans {
            if !self.held.contains(&hash.0) {
                extra.push(client::PlanBytes { hash, bytes });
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
            let frame = client::Frame {
                sequence: 1,
                plans: extra,
                settlements: vec![],
                deltas: vec![client::ConfirmedDelta {
                    subscription: sub,
                    request_id: changed.then_some(demand.request),
                    window: changed.then(|| window.clone()),
                    policy: Some(policy.clone()),
                    space_position: positions.space,
                    user_position: positions.user,
                    edits,
                }],
            };
            let changes = views::diff(recipient.views(sub)?, &image);
            let checked = CheckedFrame::check_views(
                &frame,
                &classes,
                recipient,
                &[(sub, release)].into(),
                [(sub, changes)].into(),
            )
            .ok()?;
            let ServerMessage::Frame(mut frame) = ServerMessage::decode(
                &commonfabric_core_abi::encode_frame_for(&checked, &|label| {
                    peer.verified.redact(label.clone())
                })?,
            )
            .ok()?
            else {
                return None;
            };
            append_delta(tables, frame.dictionaries)?;
            *recipient = checked.into_recipient();
            frame.deltas.pop()?.delta
        } else {
            let mut plans = vec![];
            let mut seen = BTreeSet::new();
            let mut pending = vec![(installed.hash, plan)];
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
                if installed.branch.is_none() && !plan.sub_plans.is_empty() {
                    for link in code.sub_plans.values() {
                        if let SubPlanTarget::Plan { hash } = link.target {
                            pending.push((
                                hash,
                                assets
                                    .as_ref()?
                                    .entries
                                    .get(&hash)?
                                    .installed
                                    .verified()
                                    .executable(),
                            ));
                        }
                    }
                }
            }
            for entry in extra {
                if seen.insert(entry.hash) {
                    plans.push(entry);
                }
            }
            let first = client::First {
                sequence: 1,
                request_id: demand.request,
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
            let checked =
                if self.include_changes && installed.branch.is_none() && self.held.is_empty() {
                    release
                        .first_views(&first, &[], &classes, true, image.clone())
                        .or_else(|_| release.first_views(&first, &[], &classes, false, image))
                } else {
                    release.first_views(&first, &[], &classes, false, image)
                }
                .ok()?;
            let ServerMessage::First(first) = ServerMessage::decode(
                &commonfabric_core_abi::encode_first_for(&checked, &|label| {
                    peer.verified.redact(label.clone())
                })?,
            )
            .ok()?
            else {
                return None;
            };
            recipient.admit(&checked).ok()?;
            self.paint = first.changes;
            *tables = first.dictionaries;
            first.rows
        };
        // Session rows are derived locally from the released binding table.
        // The socket must recognize their keys when the browser echoes a draft.
        if !delta {
            let mut ids = peer.ids.lock().ok()?;
            for field in policy.inputs.values() {
                if plan.relations[&field.relation].scope == Scope::PerSession {
                    let key =
                        client::session_key(policy.instance, field.relation, policy.partition);
                    ids.sent(live.core.space_id(), *key.id.as_bytes());
                }
            }
        }
        self.held.extend(delivered);
        self.providers
            .retain(|key, _| windows.providers.contains_key(key));
        for (key, hash) in windows.providers {
            let mut mounts = live.application.mounts.borrow_mut();
            let state = mounts.get(peer, 0, key, hash).unwrap_or_default();
            mounts
                .0
                .insert((peer.id, 0, key, hash), Arc::downgrade(&state));
            self.providers.insert(key, state);
        }
        self.rows = current;
        self.window = Some(window);
        Some(bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReadFailure {
    pub cause: commonfabric_core_exec::Refusal,
    pub bound: Option<(crate::protocol::call::Limit, u64)>,
}

/// Check every window selected by the template, even when a row client
/// requests only the outer view. Delivery filters the result to that slot.
///
/// A refused evaluation gives the bound it reached, where it reached one.
/// Which bound that is depends on everything the evaluation read (LABEL-34),
/// so the caller decides whether its recipient may learn it.
pub(super) fn view_image(
    plan: &ExecutablePlan,
    request: &BrowserSubscription,
    eval: &Evaluator,
    display: &commonfabric_core_kernel::Clearance,
    labels: &mut LabelDictionary,
    directory: bool,
) -> Result<views::Image, ReadFailure> {
    let params = request
        .params
        .iter()
        .map(|p| constant_datum(p, &labels.public()))
        .collect::<Vec<_>>();
    let mut counters = commonfabric_core_exec::eval::EvalCounters::default();
    let mut image = views::Image::new();
    let walked = views::walk(plan, request, |id, nested| {
        let query = plan.views[&id].query;
        let args = if nested.is_none()
            || plan.queries[&query]
                .parameters
                .iter()
                .any(|p| p.source == ParameterSource::Caller)
        {
            params.as_slice()
        } else {
            &[]
        };
        let mut output = eval.read_display(id, args, labels, 16_777_216, &mut counters)?;
        let slot = if let Some(w) = nested {
            output =
                eval.template_window(query, w, args, &output, labels, 16_777_216, &mut counters)?;
            views::window_id(plan, w)?
        } else {
            if let Some(after) = request.window.after {
                let at = output
                    .rows
                    .iter()
                    .position(|r| r.id == after)
                    .ok_or(commonfabric_core_exec::Refusal::Missing)?;
                output.rows.drain(..=at);
            }
            if let Some(count) = request.window.count {
                output.rows.truncate(count as usize);
            }
            0
        };
        image.insert(
            (id, slot),
            if directory {
                views::pack_window(eval, display, id, &output, labels)?
            } else {
                views::pack(eval, display, id, &output, labels)?
            },
        );
        Ok(output.rows)
    });
    match walked {
        Ok(_) => Ok(image),
        Err(cause) => Err(ReadFailure {
            cause,
            bound: counters.limit,
        }),
    }
}

/// The directory publishes every changed subscription in one frame. Each
/// checked root contributes one policy and may reuse the same label classes.
/// New provider plans can enter several mounted windows in the same frame.
fn append_delta(tables: &mut Dictionaries, next: Dictionaries) -> Option<()> {
    if tables.identifiers.is_empty() {
        *tables = next;
        return Some(());
    }
    fn count(bytes: &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(*bytes.first_chunk()?))
    }
    let policies = count(&tables.identifiers)?.checked_add(count(&next.identifiers)?)?;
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
    tables.identifiers[..4].copy_from_slice(&policies.to_le_bytes());
    tables.identifiers.extend(&next.identifiers[4..]);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_label_42_link_release() {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use commonfabric_core_exec::{
            Datum, Reference, RowKey, Value as V,
            eval::{OutputRow, QueryOutput},
            runtime::QueryOrder,
        };
        use commonfabric_core_kernel::{Atom, ExternalIngest, IntegrityAtom};
        const SOURCE: &str = r#"
import {pattern,UI,TITLE,type PatternState,type Default} from '@commonfabric/pattern-language';
type State={rooms:Default<{title:string}[],[]>;bookmark:string};
export default pattern((s:PatternState<State>)=>({
 [TITLE]:s.bookmark,[UI]:<div><a href="https://example.org/">Site</a><a href={s.bookmark}>Bookmark</a>
 {s.rooms.map(room=><a href={room}>Room</a>)}</div>
}));
"#;
        let compiled = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), SOURCE.into())].into(),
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
        let plan = decode_executable(&bundle.plan_bytes).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let world = World::default();
        let identity = SpaceIdentity::new(&[7; 32]);
        let mut labels = LabelDictionary::new();
        let (session, display) = BrowserPolicy::default()
            .session(
                &BrowserSession {
                    id: vec![1],
                    principal: "bob".into(),
                },
                0,
                &labels,
            )
            .unwrap();
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let holes = |kind| {
            plan.templates
                .values()
                .flat_map(|t| {
                    t.holes
                        .values()
                        .filter(|h| h.sink == kind)
                        .map(|h| (t.view, h.field))
                })
                .collect::<Vec<_>>()
        };
        let outside = holes(SinkClass::OutsideLink);
        let inside = holes(SinkClass::InsideLink)[0];
        let secret = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let mut project = |(view, key): (ViewId, FieldId), value, label: Label| {
            let readable = label.confidentiality.is_empty();
            let datum = Datum::new(value, labels.intern(label).unwrap());
            let row = OutputRow {
                id: Id::from_bytes([1; 32]),
                record: Datum::new(V::Record([(key.0, datum)].into()), labels.public()),
                order: std::rc::Rc::new(QueryOrder::Ordinal(0)),
            };
            let output = QueryOutput {
                rows: vec![row],
                existence: labels.public(),
                cursors: Default::default(),
            };
            let packed =
                views::pack_window(&evaluator, &display, view, &output, &mut labels).unwrap();
            let mut image = views::Image::from([((view, 0), packed)]);
            views::release_links(
                &plan,
                &mut image,
                |_| {
                    assert!(readable, "a hidden reference must never reach resolution");
                    None
                },
                web_url,
            );
            image[&(view, 0)].rows[0].fields[&key.0].clone()
        };
        let url = |s: &str| V::Text(Text::from(s));
        let bookmark = outside[1];
        let hidden = project(bookmark, url("https://private.test/"), secret.clone());
        assert_eq!(
            hidden,
            project(bookmark, url("https://other.test/"), secret.clone())
        );
        assert_eq!(hidden, project(bookmark, url("bad"), Label::default()));
        let ty = plan
            .templates
            .values()
            .flat_map(|t| t.holes.values())
            .find(|h| h.sink == SinkClass::InsideLink)
            .unwrap()
            .ty;
        let TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        } = plan.types[ty.0 as usize]
        else {
            panic!()
        };
        let relation = *plan
            .relations
            .iter()
            .find(|(_, r)| r.row_type == row_type)
            .unwrap()
            .0;
        let row = V::Reference(Reference::Row(RowKey {
            relation,
            id: Id::from_bytes([9; 32]),
        }));
        let title = holes(SinkClass::Title)[0];
        assert_eq!(hidden, project(title, url("private"), secret.clone()));
        assert_eq!(hidden, project(inside, row.clone(), secret));
        assert_eq!(hidden, project(inside, row, Label::default()));
        assert_eq!(hidden.value, Some(Value::Opaque(vec![])));
        let site = "https://example.org/";
        let released = |review: u8| Some(Value::Opaque(format!("{review}{site}").into_bytes()));
        assert_eq!(
            project(outside[0], url(site), Label::default()).value,
            released(0)
        );
        let person = event::authored(PrincipalId([4; 32]));
        assert_eq!(
            project(bookmark, url(site), person.clone()).value,
            released(0)
        );
        let composed = commonfabric_core_kernel::join_labels(&person, &Label::default());
        assert_eq!(project(bookmark, url(site), composed).value, released(1));
        for channel in ["connector", "model"] {
            let source = IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                channel: channel.into(),
                audience: "bob".into(),
                received_at: "1".into(),
                value_digest: "abc".into(),
            });
            let label = Label {
                integrity: vec![source],
                ..Default::default()
            };
            assert_eq!(project(bookmark, url(site), label).value, released(1));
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
            value: None,
            labels: vec![],
            references: Default::default(),
        };
        let saved = [
            (
                FieldUse {
                    relation,
                    field: FieldId(0),
                },
                (packed.clone(), Some(prior.clone())),
            ),
            (
                FieldUse {
                    relation,
                    field: FieldId(1),
                },
                (packed, None),
            ),
        ]
        .into();
        restore_controls(saved, &policy, &mut world).unwrap();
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
    }
}
