//! Per-recipient engine windows. The transport retains the demand across
//! publications, including its verified plan, group cursors and checked image.
//! All releases use the current viewer and the current space publication.

use super::{
    ExecSpaceCore,
    cursor::{self, check_loads},
    lookups::Lookup,
};
use crate::{
    describe::Delivery,
    directory::{Peer, application::ProviderExpiry},
    plans::verified::PlanAsset,
    protocol::{Dictionaries, Positions, ReadOptions, ServerMessage, SubscribeMessage, call},
};
use commonfabric_core_exec::{
    World,
    client::{
        self, BrowserSession, BrowserSubscription,
        release::{CheckedFrame, Recipient, Release},
        views,
    },
    eval::{Evaluator, constant_datum},
};
use commonfabric_core_ir::plan::{
    ExecutablePlan, ParameterSource, PlanHash, QueryId, RelationId, RuleId, SubPlanTarget,
    TemplateNode, ViewId, ViewInput,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::events::PrincipalId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

type Evaluation = (
    Option<Rendered>,
    Option<(ReadFailure, bool)>,
    BTreeSet<[u8; 32]>,
);

pub(crate) struct Window {
    pub lease: super::WindowLease,
    /// The last change to a relation of the plan, in any instance, that was
    /// compared with the page.
    revision: std::cell::Cell<u64>,
    /// The instances whose rows the page shows, and the last change to them.
    /// `None` stands for all instances.
    shown: Option<(BTreeSet<[u8; 32]>, u64)>,
    pub plan: Arc<PlanAsset>,
    pub session_independent: bool,
    pub delivery: Option<Delivery>,
    pub recipient: Recipient,
    pub slot: ViewId,
    // Parameters are immutable on a subscription. A change of range
    // replaces only the physical read plan and its grouped seek state.
    pub token: Arc<()>,
    range: Option<(Option<u32>, Option<cursor::Named>)>,
}

impl ExecSpaceCore {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_window(
        &self,
        session: BrowserSession,
        hash: PlanHash,
        plan: Arc<PlanAsset>,
        request: &mut SubscribeMessage,
        options: &ReadOptions,
        browser: bool,
        branch: bool,
    ) -> Option<Window> {
        let delivery = if browser {
            None
        } else {
            Delivery::new(hash, &plan, request, options)
        };
        // A compiler-generated demand has no interface export. Its
        // subscription must still pass the verified request tuple check.
        if !browser
            && delivery.is_none()
            && (options.once
                || options.projection.is_some()
                || branch
                || crate::describe::view(&plan, request.view).is_some())
        {
            return None;
        }
        let mut lease = super::WindowLease::default();
        lease.reattach(self);
        Some(Window {
            lease,
            revision: Default::default(),
            shown: None,
            slot: ViewId(request.view),
            session_independent: cursor::session_independent(&plan),
            plan,
            delivery,
            recipient: Recipient::new(session),
            token: Default::default(),
            range: None,
        })
    }
}

/// How the rows of a page's relations have changed.
pub(crate) enum Change {
    None,
    /// Only rows that the page does not have changed.
    Elsewhere,
    Shown,
}

impl Window {
    // A member send can write a different lineage in the same commit.
    // The envelope names only the caller, so consult the sequenced keys too.
    fn revision(&self, engine: &ExecSpaceCore) -> u64 {
        self.plan
            .relations
            .keys()
            .filter_map(|&id| engine.bindings.revisions.get(&super::key(&self.plan, id)))
            .copied()
            .max()
            .unwrap_or_default()
    }

    /// The last change to the rows that `person` can have in `instances`.
    fn revision_in(
        &self,
        engine: &ExecSpaceCore,
        instances: &BTreeSet<[u8; 32]>,
        person: PrincipalId,
    ) -> u64 {
        let revisions = &engine.bindings.revisions;
        let relations = self.plan.relations.iter().filter_map(|(&id, relation)| {
            let key = super::key(&self.plan, id);
            if super::calls::caller(&self.plan, id).is_some() {
                return revisions.get(&key).copied();
            }
            instances
                .iter()
                .map(|&instance| {
                    let owner =
                        crate::directory::application::owner(instance, person.0, relation.scope);
                    revisions.of(key, owner)
                })
                .max()
        });
        relations.max().unwrap_or_default()
    }

    /// What has changed since the page was computed, or since the last call.
    pub(crate) fn change(&self, engine: &ExecSpaceCore, person: PrincipalId) -> Change {
        let revision = self.revision(engine);
        if self.revision.get() == revision {
            return Change::None;
        }
        match &self.shown {
            Some((instances, last)) if *last == self.revision_in(engine, instances, person) => {
                self.revision.set(revision);
                Change::Elsewhere
            }
            _ => Change::Shown,
        }
    }

    pub(crate) fn observe(
        &mut self,
        engine: &ExecSpaceCore,
        pins: &super::WindowTargets,
        targets: BTreeSet<super::Target>,
        instances: Option<BTreeSet<[u8; 32]>>,
        person: PrincipalId,
    ) {
        self.lease.update(engine, pins, targets);
        self.revision.set(self.revision(engine));
        self.shown = instances.map(|instances| {
            let last = self.revision_in(engine, &instances, person);
            (instances, last)
        });
    }
    pub(crate) fn sources(
        &mut self,
        request: &BrowserSubscription,
        projected: &BTreeMap<QueryId, commonfabric_core_exec::eval::indexed::SortedWindow>,
    ) -> Option<cursor::Named> {
        let count = request
            .window
            .after
            .is_none()
            .then_some(request.window.count)
            .flatten();
        if let Some((old, sources)) = &self.range
            && *old == count
        {
            return sources.clone();
        }
        let mut next = cursor::view(&self.plan, self.slot, &request.params, count, projected);
        if let Some(sources) = &mut next {
            sources.demand(&Default::default());
        }
        self.range = Some((count, next.clone()));
        next
    }

    pub(crate) fn evaluate(
        &self,
        plan: &ExecutablePlan,
        names: Option<cursor::Named>,
        compute: impl Fn(Option<cursor::Named>) -> Evaluation,
        comparable: impl Fn(&BTreeSet<[u8; 32]>) -> bool,
    ) -> Evaluation {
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
                .as_ref()
                .is_some_and(|(error, visible)| *visible && error.bound.is_some());
        let compare = || check_loads() && comparable(&result.2);
        if narrowed && (compare() || disclose) {
            let full = compute(None);
            if check_loads() {
                // A full scan can exhaust the evaluator budget even
                // when the declared page fits (VIEW-14). Keep those
                // index operations for comparison only. Disclosure
                // depends on the visibility of the full scan.
                let checked = if let Some(reference) = reference
                    && compare()
                    && full.1.as_ref().is_some_and(|(error, _)| {
                        matches!(
                            error.bound,
                            Some((
                                call::Limit::ValueBytes | call::Limit::Fuel | call::Limit::Elements,
                                _
                            ))
                        )
                    }) {
                    Some(compute(Some(reference)))
                } else {
                    None
                };
                // An interrupted scan can have gaps. The caller discards
                // both evaluations when the reader leaves.
                if commonfabric_core_store::binding::is_unwanted() {
                    return result;
                }
                if !compare() {
                    return if disclose { full } else { result };
                }
                let checked = checked.as_ref().unwrap_or(&full);
                assert_eq!(
                    result.1.as_ref().map(|f| f.0.comparison()),
                    checked.1.as_ref().map(|f| f.0.comparison()),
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
                    assert_eq!(a.missing_requests, b.missing_requests);
                }
            }
            if disclose {
                return full;
            }
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn release_rows(
        &mut self,
        engine: &ExecSpaceCore,
        peer: &Peer,
        verified: &commonfabric_core_verify::VerifiedPlan<'_>,
        session: BrowserSession,
        request: BrowserSubscription,
        request_id: u32,
        count: u32,
        rendered: Rendered,
        tables: &mut Dictionaries,
        delta: bool,
    ) -> Option<(Vec<u8>, Positions, bool)> {
        let pages = &engine.bindings.pages;
        let instance: [u8; 32] = request.instance.as_slice().try_into().ok()?;
        let sub = request.id;
        let hash = request.plan;
        let Rendered {
            policy,
            classes,
            image,
            mut positions,
            ..
        } = rendered;
        let release = Release {
            plan: verified,
            session: &session,
            policy: &policy,
        };
        let window = request.window.clone();
        let subscription = request;
        let (mut bytes, next, unchanged) = if delta {
            self.checked_delta(
                peer, sub, request_id, window, positions, release, &classes, &image,
            )?
        } else {
            let first = client::First {
                sequence: 1,
                request_id,
                policy: policy.clone(),
                session: session.clone(),
                subscription,
                space_position: positions.space,
                user_position: positions.user,
                rows: vec![],
                plans: vec![],
            };
            let checked = release
                .first_views(&first, &[], &classes, None, image)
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

        let view = self.slot;

        if let Some(delivery) = &mut self.delivery {
            if delta {
                delivery.count = count;
            }
            delivery.release(sub, &mut positions, &mut bytes, delta, tables)?;
        } else {
            let (projected, more) = commonfabric_core_abi::describe::project_rows(
                &bytes,
                delta,
                view.0,
                &[0, 1, 2].into(),
                count,
            )?;
            bytes = projected;
            positions.user = None;
            tables.identifiers.extend(sub.to_le_bytes());
            tables.identifiers.extend(instance);
            tables.identifiers.extend(hash.0);
            tables.identifiers.extend(view.0.to_le_bytes());
            tables.identifiers.push(more.into());
        }
        self.recipient = next;
        self.recipient.share_views(
            sub,
            &mut pages.last_view.lock().expect("shared recipient views"),
        );
        Some((bytes, positions, unchanged))
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn checked_delta(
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
                session: vec![],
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
}
/// A checked image before recipient-specific diffing, ID allocation and redaction.
#[derive(Clone)]
pub(crate) struct Rendered {
    pub missing_requests: Vec<crate::directory::application::Missing>,
    /// The last whole second for which every input is current.
    pub expiry: ProviderExpiry,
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReadFailure {
    pub cause: commonfabric_core_exec::Refusal,
    pub bound: Option<(crate::protocol::call::Limit, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
enum ReadCause<'a> {
    Denied(commonfabric_core_kernel::Check),
    Other(&'a commonfabric_core_exec::Refusal),
}

impl ReadFailure {
    // The index and the full scan each assign their own label IDs. The
    // window keeps the failed check and the bound, and shows no label.
    fn comparison(&self) -> (ReadCause<'_>, Option<(call::Limit, u64)>) {
        let cause = match &self.cause {
            commonfabric_core_exec::Refusal::Denied(denied) => ReadCause::Denied(denied.check()),
            other => ReadCause::Other(other),
        };
        (cause, self.bound)
    }

    // Which bound was reached depends on every row given to the evaluation.
    pub(crate) fn visible(
        &self,
        world: &World,
        display: &commonfabric_core_kernel::Clearance,
        labels: &mut LabelDictionary,
    ) -> bool {
        self.cause == commonfabric_core_exec::Refusal::Limit
            && self.bound.is_some()
            && world.visible(display, labels)
    }
}

/// Check every window selected by the template, even when a row client
/// requests only the outer view. Delivery filters the result to that slot.
///
/// A refused evaluation gives the bound it reached, where it reached one.
/// Which bound that is depends on everything the evaluation read (LABEL-34),
/// so the caller decides whether its recipient may learn it.
pub(crate) fn view_image(
    plan: &ExecutablePlan,
    request: &BrowserSubscription,
    eval: &Evaluator,
    display: &commonfabric_core_kernel::Clearance,
    labels: &mut LabelDictionary,
    directory: bool,
    selected: Option<&BTreeSet<ViewId>>,
) -> Result<views::Image, ReadFailure> {
    let params = request
        .params
        .iter()
        .map(|p| constant_datum(p, &labels.public()))
        .collect::<Vec<_>>();
    let mut counters = commonfabric_core_exec::eval::EvalCounters::default();
    let calls = Default::default();
    let eval = &eval.with_repeated_calls(eval.repeated_calls.unwrap_or(&calls));
    let mut image = views::Image::new();
    let walked = views::walk(plan, request, |id, nested| {
        if let Some(window) = nested
            && selected.is_some_and(|set| !set.contains(&id))
        {
            image.insert(
                (id, views::window_id(plan, window)?),
                views::Output::default(),
            );
            return Ok(Ok(vec![]));
        }
        let (output, packed) = project_view(
            eval,
            request,
            display,
            id,
            nested,
            &params,
            labels,
            &mut counters,
            None,
            true,
            directory,
            commonfabric_core_exec::Refusal::Missing,
        )?;
        let slot = nested
            .map(|w| views::window_id(plan, w))
            .transpose()?
            .unwrap_or_default();
        image.insert((id, slot), packed);
        Ok(output.map(|output| output.rows))
    });
    match walked {
        Ok(_) => Ok(image),
        Err(cause) => Err(ReadFailure {
            cause,
            bound: counters.limit,
        }),
    }
}

/// The wire contract and the physical demand are independent. A template
/// with a bounded local list can use a cursor without a resident collection.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum DeliveryKind {
    Rows,
    Indexed,
    Demand,
    Directory,
    Session,
}

fn reads_response(plan: &ExecutablePlan, view: ViewId, rule: RuleId) -> bool {
    plan.response_field(rule).is_some()
        && plan.views.get(&view).is_some_and(|slot| {
            slot.inputs.contains(&ViewInput::Relation {
                relation: RelationId(rule.0),
            })
        })
}

pub(super) fn response_relations(
    plan: &ExecutablePlan,
    view: ViewId,
) -> impl Iterator<Item = RelationId> {
    plan.rules
        .keys()
        .filter(move |&&id| reads_response(plan, view, id))
        .map(|id| RelationId(id.0))
}

pub(super) fn needs_responses(plan: &ExecutablePlan, view: ViewId) -> bool {
    response_relations(plan, view).next().is_some()
}

/// The template walk visits only lists selected by the active region arms.
/// A binding in a hidden arm can need hydration but must not start a request.
pub(crate) fn retain_requests(
    plan: &ExecutablePlan,
    visited: impl Iterator<Item = ViewId> + Clone,
    missing: &mut Vec<crate::directory::application::Missing>,
) {
    missing.retain(|asked| {
        visited
            .clone()
            .any(|view| reads_response(plan, view, asked.rule))
    });
}

/// Whether the templates of `plan` mount an instance: its view, or a pattern
/// that a value chooses. `PlanAssets::mounts_instances` also looks at the parts.
pub(crate) fn mounts_instances(plan: &ExecutablePlan) -> bool {
    plan.templates.values().any(|template| {
        client::projected::sites(&template.root)
            .into_iter()
            .any(|site| match site {
                TemplateNode::MemberView { .. } => true,
                TemplateNode::Application { sub_plan, .. } => matches!(
                    plan.sub_plans[sub_plan].target,
                    SubPlanTarget::Reference { .. }
                ),
                _ => false,
            })
    })
}

/// A view can read an export, ask whether an instance has a view or use a
/// role or membership there. An input that holds an instance at any depth
/// can also supply exports through the plan lock.
/// Other mounted plans can read instances in turn.
pub(crate) fn addresses_only(plan: &ExecutablePlan) -> bool {
    !plan.interface.requires.is_empty()
        && plan.rules.is_empty()
        && !plan
            .inputs
            .values()
            .any(|slot| plan.holds_instance(slot.ty, None))
        && plan.interface.member_inputs.is_empty()
        && !plan.reads_membership()
        && !plan.reads_through_references(plan.views.keys().copied(), |_| false)
        && plan.templates.values().all(|template| {
            template
                .root
                .sites()
                .into_iter()
                .all(|site| !matches!(site, TemplateNode::Application { .. }))
        })
}

impl DeliveryKind {
    /// Chooses how to deliver a view. `mounts_instances` says whether the page
    /// or one of its parts can mount an instance that the page names.
    pub(crate) fn select(
        plan: &ExecutablePlan,
        request: &SubscribeMessage,
        projected: &BTreeMap<QueryId, commonfabric_core_exec::eval::indexed::SortedWindow>,
        mounts_instances: bool,
        part_lookups: &[Lookup],
    ) -> Self {
        use commonfabric_core_ir::plan::SinkClass;
        let view = ViewId(request.view);
        let shared_editors = plan.shared_editors().next().is_some();
        // A provider can export its entry template as a member output.
        // An engine connection mounting that template needs the browser
        // contract, including child plans and subsequent provider changes.
        let root = crate::http::root_view(plan) == Some(view);
        if plan.interface.outputs.contains_key(&view) && !root {
            return Self::Rows;
        }
        // An editor stream needs its owning queue subscription. The queue
        // joins the same responses as a directory projection for these roots.
        if needs_responses(plan, view)
            || !plan.rules.is_empty()
                && cursor::mounted(plan, view, false)
                    .is_some_and(|(mounted, _)| mounted.iter().any(|&id| needs_responses(plan, id)))
        {
            return if !shared_editors {
                Self::Demand
            } else {
                Self::Session
            };
        }
        // An entry template can bind several independent lists to the
        // viewer's controls. Keep session and provider state on its usual
        // route, and require a window or an equality range for every list
        // it reads. An index cannot resolve what a part looks up.
        let single = plan.relations.len() == 1;
        if part_lookups.is_empty()
            && (single
                || root
                    && plan.rules.is_empty()
                    && !shared_editors
                    && plan.interface.reviewed_writers.is_empty()
                    && cursor::session_independent(plan))
            && plan
                .templates
                .values()
                .flat_map(|t| t.holes.values())
                .all(|h| !matches!(h.sink, SinkClass::InsideLink | SinkClass::BlobSource))
            && let Some(arguments) = commonfabric_core_abi::view_parameters(&request.parameters)
            && let Some((named, inputs)) = cursor::browser_view(
                plan,
                view,
                &arguments,
                Some(request.window.count),
                projected,
            )
            && named.window_relations().next().is_some()
            && (single || !inputs.provider && named.independent_windows())
        {
            // The queue restores each viewer's fields and labels on a
            // configured root and supplies singleton rows for prediction.
            // Directory instances restore those fields after selection.
            if !plan.interface.field_scopes.is_empty() || !single && !inputs.predicted.is_empty() {
                return Self::Directory;
            }
            return Self::Indexed;
        }
        // Member views and row-embedded instance export reads without
        // collaborative editors resolve dynamic provider bindings in a live
        // directory window, including providers created after the queue
        // installed its plans and cross-space handles. Roots with collaborative
        // editors stay on the queue session so editor streams stay attached
        // while member views resolve through `mounts::Windows`. The directory
        // evaluates a whole view after each change, so a page that names an
        // instance and never mounts or reads it stays on the queue session too.
        let member_view = mounts_instances
            && plan.interface.requires.values().any(|contract| {
                contract
                    .queries
                    .values()
                    .any(|query| query.name.current.index_key() == b"[UI]")
            });
        let instance = part_lookups.iter().any(|lookup| lookup.instance);
        if (member_view || instance || plan.reads_member_exports()) && !shared_editors {
            Self::Directory
        } else {
            Self::Session
        }
    }
}

/// Run one verified template slot. A cursor can supply either a materialized
/// page in the world or a direct index access. Both use the same parameter
/// binding, authored window, and packing rules as resident projections. A list
/// that fails has a reason instead of rows, and any other failure ends the page.
#[allow(clippy::too_many_arguments)]
pub(super) fn project_view(
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &commonfabric_core_kernel::Clearance,
    id: ViewId,
    nested: Option<&commonfabric_core_ir::plan::Window>,
    params: &[commonfabric_core_exec::Datum],
    labels: &mut LabelDictionary,
    counters: &mut commonfabric_core_exec::eval::EvalCounters,
    access: Option<commonfabric_core_exec::eval::indexed::Access<'_>>,
    projected_only: bool,
    children: bool,
    missing: commonfabric_core_exec::Refusal,
) -> Result<
    (
        commonfabric_core_exec::availability::Outcome<commonfabric_core_exec::eval::QueryOutput>,
        views::Output,
    ),
    commonfabric_core_exec::Refusal,
> {
    let plan = eval.plan();
    let query = plan.views[&id].query;
    let args = if nested.is_none()
        || plan.queries[&query]
            .parameters
            .iter()
            .any(|p| p.source == ParameterSource::Caller)
    {
        params
    } else {
        &[]
    };
    let output = if access.is_none() && projected_only {
        eval.read_display(id, display, args, labels, 16_777_216, counters)
    } else {
        eval.read_view(id, args, access, labels, 16_777_216, counters)
    };
    let mut output = if let Some(w) = nested {
        let output = output.and_then(|rows| {
            eval.template_window(query, w, args, &rows, labels, 16_777_216, counters)
        });
        let readers = [eval.session.clearance(), display];
        match counters.listed(output, readers, labels)? {
            Ok(output) => output,
            Err(failure) => {
                let packed = views::Output::failed(&failure, labels)?;
                return Ok((Err(failure), packed));
            }
        }
    } else {
        output?
    };
    if nested.is_none() {
        if let Some(after) = request.window.after {
            let at = output
                .rows
                .iter()
                .position(|r| r.id == after)
                .ok_or(missing)?;
            output.rows.drain(..=at);
        }
        if let Some(count) = request.window.count {
            output.rows.truncate(count as usize);
        }
    }
    let packed = if children {
        views::pack_window(eval, display, id, &output, labels)?
    } else {
        views::pack(eval, display, id, &output, labels)?
    };
    Ok((Ok(output), packed))
}

// At most four windows retain up to one MiB each of decoded rows and
// one MiB of source values for exact change detection.
const PAGE_BYTES: usize = 1024 * 1024;

/// The worker keeps decoded pages separate from the sequenced root.
/// Only this subscription can reuse it. Never promote its partial relation.
pub(super) struct Page {
    owner: std::sync::Weak<()>,
    rows: Vec<client::ConfirmedRow>,
    policy: client::BrowserPolicy,
    world: World,
    labels: LabelDictionary,
}

pub(crate) struct Inputs {
    pub rows: Vec<client::ConfirmedRow>,
    /// The relations in which the load checked every stored reference.
    pub stored_targets: BTreeSet<RelationId>,
    pub classes: BTreeMap<u32, commonfabric_core_kernel::TimedLabel>,
}

impl super::Worlds {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn project_window(
        &mut self,
        owner: Arc<()>,
        installed: Arc<PlanAsset>,
        identity: Arc<commonfabric_core_ir::identity::SpaceIdentity>,
        mut labels: LabelDictionary,
        inputs: Inputs,
        policy: client::BrowserPolicy,
        session: BrowserSession,
        request: BrowserSubscription,
        browser: bool,
        project: bool,
    ) -> Option<Result<views::Image, (ReadFailure, bool)>> {
        let verified = installed.verified();
        let plan = verified.executable();
        let Inputs {
            mut rows,
            stored_targets,
            classes,
        } = inputs;
        // Only public scalar pages with no time-sensitive facts can
        // preserve decoded values across label dictionaries.
        let retain = !check_loads()
            && !rows.is_empty()
            && rows.len() <= 4096
            && policy.inputs.is_empty()
            && policy.bindings.is_empty()
            && policy.floors.is_empty()
            && policy.space_members.is_empty()
            && classes.keys().all(|id| *id == 0)
            && rows.iter().all(|r| {
                r.row.expiry.is_none()
                    && r.row.reference_labels.is_empty()
                    && !r
                        .row
                        .fields
                        .values()
                        .any(crate::directory::application::inputs::has_reference)
            })
            && rows
                .iter()
                .map(|r| {
                    512 + r
                        .row
                        .fields
                        .values()
                        .map(|v| 128 + v.decoded_bytes())
                        .sum::<usize>()
                })
                .sum::<usize>()
                <= PAGE_BYTES;
        self.windows.retain(|p| p.owner.strong_count() != 0);
        let owner = Arc::downgrade(&owner);
        let mut previous = self
            .windows
            .iter()
            .position(|p| p.owner.ptr_eq(&owner))
            .and_then(|i| self.windows.remove(i))
            .filter(|p| retain && p.policy == policy);
        let mut world = if let Some(old) = &mut previous {
            let references = rows
                .iter()
                .map(|r| (r.row.id, r.relation))
                .collect::<BTreeMap<_, _>>();
            if references.len() != rows.len() {
                return None;
            }
            let mut prior = old
                .rows
                .iter()
                .map(|r| ((r.relation, r.row.id), &r.row))
                .collect::<BTreeMap<_, _>>();
            let changed = rows
                .iter()
                .filter(|r| prior.remove(&(r.relation, r.row.id)) != Some(&r.row))
                .cloned()
                .collect::<Vec<_>>();
            let gone = prior
                .into_keys()
                .map(|(relation, id)| (relation, id, false));
            let time = policy.time;
            let replaced = changed
                .iter()
                .map(|r| (r.relation, r.row.id, r.placed(time)));
            for (relation, id, placed) in gone.chain(replaced) {
                let key = commonfabric_core_exec::RowKey {
                    relation,
                    id: commonfabric_core_ir::identity::Id::from_bytes(id),
                };
                old.world.rows.remove(&key);
                if !placed {
                    old.world.row_order.remove(&key);
                }
                old.world.partitions.remove(&key);
            }
            labels = std::mem::take(&mut old.labels);
            let public = labels.public();
            client::update_rows(
                &mut old.world,
                &policy,
                plan,
                changed,
                &[(0, public.clone())].into(),
                &public,
                &references,
            )
            .ok()?;
            std::mem::take(&mut old.world)
        } else {
            let input = if retain {
                rows.clone()
            } else {
                std::mem::take(&mut rows)
            };
            let (caller, _) = policy.session(&session, 0, &labels).ok()?;
            let missing = client::MissingTarget::Gone {
                loaded: &|r| stored_targets.contains(&r),
                reader: caller.clearance(),
            };
            client::materialize_with(&policy, plan, input, &mut labels, &classes, missing).ok()?
        };
        crate::directory::application::inputs::attach(plan, &policy, &mut world)?;
        super::composition::Frame::prepare(plan, &mut world, &mut labels).ok()?;
        let (caller, display) = policy.session(&session, 0, &labels).ok()?;
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let mut eval = Evaluator::new(&verified, &world, &caller, &identity, &bindings, &authority);
        // Such a page has no members, so its lists need no other plans.
        let (assets, lists);
        if let Some(views) = super::demand::input_views(plan, request.view) {
            assets = super::PlanAssets::default();
            lists = super::Provider::arrays(
                &eval,
                &assets,
                super::Id::from_bytes(policy.instance),
                &mut labels,
                views.iter().map(|id| &plan.views[id]),
            )
            .ok()?;
            eval.query_bindings = Some(&lists);
        }
        let image = match view_image(plan, &request, &eval, &display, &mut labels, project, None) {
            Ok(image) => image,
            Err(error) => {
                let visible = error.visible(&world, &display, &mut labels);
                return Some(Err((error, visible)));
            }
        };
        if browser {
            let check = if project {
                views::check_window
            } else {
                views::check
            };
            if let Err(cause) = check(eval, &request, display, &image, &mut labels) {
                return Some(Err((ReadFailure { cause, bound: None }, false)));
            }
        }
        if retain && world.projection_bytes() > PAGE_BYTES {
            world.forget_filters();
        }
        if retain && world.member_queries.is_empty() && world.projection_bytes() <= PAGE_BYTES {
            if self.windows.len() == 4 {
                self.windows.pop_front();
            }
            self.windows.push_back(Page {
                owner,
                rows,
                policy,
                world,
                labels,
            });
        }
        Some(Ok(image))
    }
}

#[cfg(test)]
mod tests;
