//! Per-frame recomputation, viewer-class sharing, and output deltas.

pub mod handles;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Clearance, LabelDictionary};

use crate::{
    Datum, Refusal, Value,
    cfc::{self, Session},
    eval::{EvalCounters, Evaluator, OutputRow, QueryOutput},
    render::{self, Change, Mounted, RenderBatch, Renderer},
};

/// A requested slice of the query output in its declared order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ViewWindow {
    pub after: Option<Id>,
    pub count: Option<u32>,
}

/// Subscription identity and query parameters resolved by the session host.
#[derive(Clone)]
pub struct Subscription {
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub plan: PlanHash,
    pub view: ViewId,
    pub session: Session,
    pub display: Clearance,
    pub parameters: Vec<Datum>,
    pub window: ViewWindow,
}

/// Labeled output edits in application order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Delta {
    Remove {
        row: Id,
    },
    Insert {
        row: Id,
        before: Option<Id>,
        record: Datum,
    },
    Move {
        row: Id,
        before: Option<Id>,
    },
    Update {
        row: Id,
        fields: BTreeMap<u32, Option<Datum>>,
    },
    Refused,
}

/// One confirmed view delivery.
#[derive(Clone, Default)]
pub struct Delivery {
    pub deltas: Vec<Delta>,
    pub render: RenderBatch,
}

/// A subscription retains only the output and mount state delivered to it.
#[derive(Clone)]
struct Entry {
    request: Subscription,
    rows: Vec<OutputRow>,
    mounted: Option<Mounted>,
    refused: bool,
}

/// The durable state and resolved bindings used for one release.
pub struct FrameSnapshot<'a> {
    pub plan: crate::VerifiedPlan<'a>,
    pub world: &'a crate::World,
    pub time: u64,
    pub position: commonfabric_core_kernel::MemoPosition,
    pub audit: Option<&'a crate::eval::Audit<'a>>,
    /// Resolves current grant evidence by authenticated subscription.
    pub access: &'a dyn Fn(u32) -> Result<cfc::Access, Refusal>,
    pub space: &'a [u8],
    pub instance: &'a [u8],
    pub identity: &'a commonfabric_core_ir::identity::SpaceIdentity,
    pub bindings: Option<&'a dyn crate::eval::QueryBindings>,
    pub policies: Option<&'a PlanTable<PolicyId, commonfabric_core_kernel::TimedLabel>>,
}

/// Releases whole batches of labeled edits on a frame boundary.
#[derive(Clone, Default)]
pub struct SubscriptionManager {
    entries: PlanTable<u32, Entry>,
    renderer: Renderer,
}

impl SubscriptionManager {
    /// Opens a subscription and returns its initial row edits and template changes.
    pub fn subscribe(
        &mut self,
        id: u32,
        request: Subscription,
        evaluator: &Evaluator<'_>,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        fuel: u64,
    ) -> Result<Delivery, Refusal> {
        if self.entries.contains_key(&id) {
            return Err(Refusal::InvalidInput);
        }
        let mut entry = Entry {
            request,
            rows: Vec::new(),
            mounted: None,
            refused: false,
        };
        let delivery = refresh(
            id,
            &mut self.renderer,
            &mut entry,
            evaluator,
            &mut Frame::new(labels, counters, fuel),
        )?;
        self.entries.insert(id, entry);
        Ok(delivery)
    }

    /// Recomputes one space and plan at its current durable snapshot.
    pub fn tick(
        &mut self,
        snapshot: FrameSnapshot<'_>,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        fuel: u64,
    ) -> Result<BTreeMap<u32, Delivery>, Refusal> {
        let FrameSnapshot {
            plan,
            world,
            time,
            position,
            access,
            audit,
            space,
            instance,
            identity,
            bindings: query_bindings,
            policies,
        } = snapshot;
        labels
            .advance_positions(position)
            .map_err(|_| Refusal::Refused)?;
        let mut frame = Frame::new(labels, counters, fuel);
        let mut renderer = self.renderer.clone();
        let mut pending = BTreeMap::new();
        let bindings = PlanTable::new();
        let authority = PlanTable::new();
        for (&id, entry) in &self.entries {
            if entry.request.plan != plan.hash()
                || entry.request.space != space
                || entry.request.instance != instance
            {
                continue;
            }
            let mut entry = entry.clone();
            let (viewer, display) = entry
                .request
                .session
                .release(&access(id)?, time, position)?;
            entry.request.session = viewer.clone();
            entry.request.display = display;
            let mut evaluator =
                Evaluator::new(&plan, world, &viewer, identity, &bindings, &authority);
            evaluator.query_bindings = query_bindings;
            evaluator.audit = audit;
            evaluator.policies = policies.or(Some(&world.policies));
            let delivery = refresh(id, &mut renderer, &mut entry, &evaluator, &mut frame)?;
            pending.insert(id, (entry, delivery));
        }
        self.renderer = renderer;
        Ok(pending
            .into_iter()
            .filter_map(|(id, (entry, delivery))| {
                self.entries.insert(id, entry);
                (!delivery.deltas.is_empty() || !delivery.render.changes.is_empty())
                    .then_some((id, delivery))
            })
            .collect())
    }

    /// Changes the display's clearance at the next release.
    pub fn update_clearance(
        &mut self,
        id: u32,
        session: Session,
        display: Clearance,
    ) -> Result<(), Refusal> {
        let entry = self.entries.get_mut(&id).ok_or(Refusal::Missing)?;
        entry.request.session = session;
        entry.request.display = display;
        Ok(())
    }

    /// Changes the output window for the next frame.
    pub fn window(&mut self, id: u32, window: ViewWindow) -> Result<(), Refusal> {
        self.entries
            .get_mut(&id)
            .ok_or(Refusal::Missing)?
            .request
            .window = window;
        Ok(())
    }

    /// Ends the subscription and unmounts its view.
    pub fn unsubscribe(&mut self, id: u32) -> RenderBatch {
        unmount(self.entries.remove(&id).and_then(|entry| entry.mounted))
    }
}

fn unmount(mut mounted: Option<Mounted>) -> RenderBatch {
    let mut batch = RenderBatch::default();
    Renderer::remove(&mut mounted, &mut batch.changes);
    batch
}

/// The browser keeps requests in its confirmed snapshots. A provisional
/// paint only needs the mount tree and whether a refusal was already sent.
#[derive(Clone, Default)]
pub(crate) struct BrowserMounts {
    entries: PlanTable<u32, MountState>,
    renderer: Renderer,
}

#[derive(Clone, Default)]
struct MountState {
    // A provisional tick reads the published tree until its replacement
    // has passed every check and the publisher accepts the batch.
    mounted: Option<Rc<Mounted>>,
    refused: bool,
}

impl MountState {
    fn remove(&mut self, changes: &mut Vec<Change>) {
        if let Some(root) = self.mounted.take() {
            changes.push(Change::Unmount {
                instance: root.instance.clone(),
            });
        }
    }
}

impl BrowserMounts {
    /// Builds and publishes one composed browser scene with stable mount IDs.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn browser_scene(
        &mut self,
        id: u32,
        scene: Option<render::Scene>,
    ) -> Result<RenderBatch, Refusal> {
        let entry = self.entries.entry(id).or_default();
        let mut batch = RenderBatch::default();
        if let Some(scene) = scene {
            entry.mounted = self
                .renderer
                .render(id, entry.mounted.as_deref(), scene, &mut batch)?
                .map(Rc::new);
            entry.refused = false;
        } else {
            entry.remove(&mut batch.changes);
            if !entry.refused {
                batch.changes.push(Change::ViewRefused { subscription: id });
            }
            entry.refused = true;
        }
        Ok(batch)
    }

    pub(crate) fn unsubscribe(&mut self, id: u32, changes: &mut Vec<Change>) {
        if let Some(mut entry) = self.entries.remove(&id) {
            entry.remove(changes);
        }
    }

    /// The texts that the person entered in the fields of the page.
    pub(crate) fn typed(&self) -> &render::Typed {
        &self.renderer.typed
    }

    /// Counts texts together with the rest of the page.
    pub(crate) fn share_typed(&mut self, page: &Self) {
        self.renderer.typed = page.renderer.typed.clone();
    }

    /// Moves the mounts of one subscription out.
    pub(crate) fn take(&mut self, id: u32) -> Self {
        let taken = self.entries.remove(&id).map(|it| (id, it));
        Self {
            entries: taken.into_iter().collect(),
            renderer: Default::default(),
        }
    }

    pub(crate) fn rekey(&mut self, id: u32, from: Id, to: Id, changes: &mut Vec<Change>) {
        if let Some(mounted) = self
            .entries
            .get_mut(&id)
            .and_then(|entry| entry.mounted.as_mut())
        {
            Rc::make_mut(mounted).rekey(from, to, changes);
        }
    }

    pub(crate) fn root(&self, id: u32) -> Option<&Mounted> {
        self.entries.get(&id)?.mounted.as_deref()
    }

    /// Index one root once for a pass that resolves many child slots.
    pub(crate) fn nodes(&self, id: u32) -> PlanTable<&render::InstanceRef, &Mounted> {
        let mut nodes = Vec::new();
        if let Some(root) = self.root(id) {
            root.collect_nodes(&mut nodes);
        }
        crate::table(nodes)
    }

    pub(crate) fn contains(&self, id: u32, instance: &render::InstanceRef) -> bool {
        self.root(id)
            .is_some_and(|tree| tree.find(instance).is_some())
    }

    pub(crate) fn mounted(&self, instance: &render::InstanceRef) -> Option<(u32, &Mounted)> {
        self.entries.iter().find_map(|(&id, entry)| {
            entry
                .mounted
                .as_ref()?
                .find(instance)
                .map(|mount| (id, mount))
        })
    }
}

/// A binding provider affects only graphs that actually consume its values.
fn shareable(plan: &ExecutablePlan, id: QueryId, seen: &mut PlanKeys<QueryId>) -> bool {
    if !seen.insert(id) {
        return true;
    }
    let query = &plan.queries[&id];
    let relation = |id: &RelationId| &plan.relations[id];
    !query.viewer_dependent
        && query.guards.is_empty()
        && query.row_set_mode == RowSetMode::Strict
        && query
            .parameters
            .iter()
            .all(|p| p.source == ParameterSource::Caller)
        && query.inputs.iter().all(|input| match input {
            ViewInput::Binding { .. }
            | ViewInput::BindingRelation { .. }
            | ViewInput::Members { .. }
            | ViewInput::MirrorPosition { .. }
            | ViewInput::Viewer => false,
            ViewInput::View { view } => shareable(plan, plan.views[view].query, seen),
            ViewInput::Relation { relation: id } => match &relation(id).source {
                RelationSource::Derived { query, .. } => shareable(plan, *query, seen),
                RelationSource::Stored => true,
                _ => false,
            },
            _ => true,
        })
        && query.nodes.iter().all(|node| match &node.operator {
            Operator::Input { .. }
            | Operator::Members { .. }
            | Operator::PerRow { .. }
            | Operator::PerRowRef { .. } => false,
            Operator::CollectionPointRead { collection, .. } => match collection {
                CollectionSource::Query { query } => shareable(plan, *query, seen),
                CollectionSource::Relation { .. } => true,
                _ => false,
            },
            _ => true,
        })
}

struct Computation {
    query: QueryId,
    params: Vec<Datum>,
    viewer: Session,
    output: Result<Rc<QueryOutput>, Refusal>,
}

struct Frame<'a> {
    labels: &'a mut LabelDictionary,
    counters: &'a mut EvalCounters,
    fuel: u64,
    shared: Vec<Computation>,
    releasing: bool,
    missing_member: bool,
}

/// A provider may have other views that need the instance even when
/// this one can draw from the plan alone (CLIENT-41).
fn needs_member(plan: &ExecutablePlan, view: &ViewDef) -> bool {
    let mut pending = vec![view];
    let mut seen = PlanKeys::new();
    while let Some(view) = pending.pop() {
        for dependency in &view.inputs {
            match dependency {
                ViewInput::View { view } if seen.insert(*view) => pending.push(&plan.views[view]),
                ViewInput::Relation { .. }
                | ViewInput::ThroughField { .. }
                | ViewInput::Override { .. }
                | ViewInput::NextExpiry { .. }
                | ViewInput::Members { .. } => return true,
                ViewInput::Binding { input }
                | ViewInput::BindingRelation { input, .. }
                | ViewInput::MirrorPosition { input }
                    if plan.inputs[input].wish.is_none() =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

impl<'a> Frame<'a> {
    fn new(labels: &'a mut LabelDictionary, counters: &'a mut EvalCounters, fuel: u64) -> Self {
        Self {
            labels,
            counters,
            fuel,
            shared: Vec::new(),
            releasing: false,
            missing_member: false,
        }
    }

    fn query(
        &mut self,
        evaluator: &Evaluator<'_>,
        query: QueryId,
        params: &[Datum],
    ) -> Result<Rc<QueryOutput>, Refusal> {
        let share = shareable(evaluator.plan(), query, &mut Default::default());
        if share {
            for computed in &self.shared {
                if computed.query == query
                    && computed.params == params
                    && cfc::same_visibility(
                        evaluator.world,
                        params,
                        evaluator.session,
                        &computed.viewer,
                        self.labels,
                    )
                {
                    return computed.output.clone();
                }
            }
        }
        let output = evaluator
            .as_view()
            .query(query, params, self.labels, self.fuel, self.counters)
            .map(Rc::new);
        if share && output.is_ok() {
            self.shared.push(Computation {
                query,
                params: params.to_vec(),
                viewer: evaluator.session.clone(),
                output: output.clone(),
            });
        }
        output
    }

    /// Reads the rows of one list of a page.
    fn list(
        &mut self,
        evaluator: &Evaluator<'_>,
        query: QueryId,
        window: Option<&Window>,
        args: &[Datum],
    ) -> Result<Rc<QueryOutput>, Refusal> {
        if let Some(window) = window
            && let Some(output) = evaluator.delivered_window(
                query,
                window,
                args,
                self.labels,
                self.fuel,
                self.counters,
            )?
        {
            return Ok(Rc::new(output.clone()));
        }
        let output = self.query(evaluator, query, args)?;
        let Some(window) = window else {
            return Ok(output);
        };
        evaluator
            .window_from_rows(
                query,
                window,
                args,
                &output,
                self.labels,
                self.fuel,
                self.counters,
            )
            .map(Rc::new)
    }

    fn check_view(
        &mut self,
        evaluator: &Evaluator<'_>,
        view: &ViewDef,
        args: &[Datum],
        display: &Clearance,
    ) -> Result<(), Refusal> {
        // Check each view as the template selects it. A member's
        // adapter can select a list or a region with its own inputs.
        if self.missing_member && needs_member(evaluator.plan(), view) {
            return Err(Refusal::Missing);
        }
        let label = evaluator.view_label(&view.label, view.query, args, self.labels)?;
        if self.allowed(evaluator.session.clearance(), display, &label)? {
            Ok(())
        } else {
            Err(Refusal::Refused)
        }
    }

    fn allowed(
        &mut self,
        viewer: &Clearance,
        display: &Clearance,
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Result<bool, Refusal> {
        let allowed = self
            .labels
            .can_access_id(viewer, label)
            .map_err(|_| Refusal::Refused)?
            && self
                .labels
                .can_access_id(display, label)
                .map_err(|_| Refusal::Refused)?;
        if !allowed {
            cfc::Cause::Clearance.refused();
        }
        Ok(allowed)
    }

    fn project(
        &mut self,
        output: &QueryOutput,
        viewer: &Clearance,
        display: &Clearance,
        window: &ViewWindow,
        evaluator: &Evaluator,
        view: &ViewDef,
    ) -> Result<Vec<OutputRow>, Refusal> {
        if !self.allowed(viewer, display, &output.existence)? {
            return Err(Refusal::Refused);
        }
        let start = if let Some(after) = window.after {
            output
                .rows
                .iter()
                .position(|row| row.id == after)
                .ok_or(Refusal::Refused)?
                + 1
        } else {
            0
        };
        let mut rows = Vec::new();
        let template = view.template.map(|id| {
            let template = &evaluator.plan().templates[&id];
            (id, template, render::hole_targets(&template.root))
        });
        for row in output
            .rows
            .iter()
            .skip(start)
            .take(window.count.map_or(usize::MAX, |n| n as usize))
        {
            if !self.allowed(viewer, display, &row.record.label)? {
                return Err(Refusal::Refused);
            }
            if *row.record.value == Value::Undefined {
                rows.push(row.clone());
                continue;
            }
            // Keep the original record when every field survives the sink checks.
            let mut filtered = None;
            for (&id, value) in row.fields()? {
                if cfc::readable(value, viewer, self.labels).map_err(|_| Refusal::Refused)?
                    && cfc::readable(value, display, self.labels).map_err(|_| Refusal::Refused)?
                {
                    // The renderer checks each hole again. A denied property
                    // cannot erase text the same row shows in another hole.
                    let mut shown = false;
                    let mut withheld = false;
                    if let Some((template_id, template, targets)) = &template {
                        for (hole_id, hole) in
                            template.holes.iter().filter(|(_, hole)| hole.field.0 == id)
                        {
                            let target = targets
                                .get(hole_id)
                                .copied()
                                .unwrap_or_default()
                                .selected_by(std::slice::from_ref(&row.record.label), self.labels);
                            let value_at_hole = target.display(
                                *template_id,
                                *hole_id,
                                value,
                                evaluator,
                                display,
                                self.labels,
                            )?;
                            if value_at_hole.is_some() {
                                shown = true;
                            } else if self.releasing
                                && !target.text_control(evaluator.plan(), hole)
                                && !target.public_property(hole)
                            {
                                return Err(Refusal::Refused);
                            } else {
                                withheld = true;
                            }
                        }
                    }
                    if shown || !withheld {
                        continue;
                    }
                }
                let fields = row.fields()?;
                filtered.get_or_insert_with(|| fields.clone()).remove(&id);
            }
            let mut checked = row.clone();
            if let Some(fields) = filtered {
                checked.record = Datum::new(Value::Record(fields), row.record.label.clone());
            }
            rows.push(checked);
        }
        Ok(rows)
    }
}

fn refresh(
    id: u32,
    renderer: &mut Renderer,
    entry: &mut Entry,
    evaluator: &Evaluator<'_>,
    frame: &mut Frame<'_>,
) -> Result<Delivery, Refusal> {
    let mut delivery = Delivery::default();
    let request = &entry.request;
    match evaluate(evaluator, request, frame, entry.mounted.as_ref()) {
        Ok((rows, scene)) => {
            delivery.deltas = diff_rows(&entry.rows, &rows)?;
            renderer.diff(id, &mut entry.mounted, scene, &mut delivery.render)?;
            entry.rows = rows;
            entry.refused = false;
        }
        Err(_) => {
            Renderer::remove(&mut entry.mounted, &mut delivery.render.changes);
            delivery.deltas = entry
                .rows
                .drain(..)
                .map(|row| Delta::Remove { row: row.id })
                .collect();
            if !entry.refused {
                delivery.deltas.push(Delta::Refused);
                delivery
                    .render
                    .changes
                    .push(Change::ViewRefused { subscription: id });
            }
            entry.refused = true;
        }
    }
    Ok(delivery)
}

/// Checks the subscribed projection before its source rows cross the wire.
pub(crate) fn check_projection(
    evaluator: &Evaluator,
    request: &Subscription,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<(), Refusal> {
    checked_scene(evaluator, request, labels, budget).map(drop)
}

pub(crate) fn checked_scene(
    evaluator: &Evaluator,
    request: &Subscription,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<render::Scene, Refusal> {
    let mut counters = EvalCounters::default();
    let mut frame = Frame::new(labels, &mut counters, budget);
    frame.releasing = true;
    evaluate(evaluator, request, &mut frame, None).map(|(_, scene)| scene)
}

pub(crate) fn compose(
    evaluator: &Evaluator,
    request: &Subscription,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
    budget: u64,
) -> Result<render::Scene, Refusal> {
    compose_from(evaluator, request, labels, counters, budget, None)
}

pub(crate) fn compose_slot(
    evaluator: &Evaluator,
    request: &Subscription,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
    budget: u64,
    missing_member: bool,
) -> Result<render::Scene, Refusal> {
    let mut frame = Frame::new(labels, counters, budget);
    frame.missing_member = missing_member;
    evaluate(evaluator, request, &mut frame, None).map(|(_, scene)| scene)
}

pub(crate) fn compose_from(
    evaluator: &Evaluator,
    request: &Subscription,
    labels: &mut LabelDictionary,
    counters: &mut EvalCounters,
    budget: u64,
    previous: Option<&Mounted>,
) -> Result<render::Scene, Refusal> {
    evaluate(
        evaluator,
        request,
        &mut Frame::new(labels, counters, budget),
        previous,
    )
    .map(|(_, scene)| scene)
}

fn evaluate(
    evaluator: &Evaluator<'_>,
    request: &Subscription,
    frame: &mut Frame<'_>,
    previous: Option<&Mounted>,
) -> Result<(Vec<OutputRow>, render::Scene), Refusal> {
    let plan = evaluator.plan();
    let view = plan.views.get(&request.view).ok_or(Refusal::Missing)?;
    frame.check_view(evaluator, view, &request.parameters, &request.display)?;
    let output = frame.query(evaluator, view.query, &request.parameters)?;
    let rows = frame.project(
        &output,
        evaluator.session.clearance(),
        &request.display,
        &request.window,
        evaluator,
        view,
    )?;
    let frame = RefCell::new(frame);
    let scene = render::scene(
        plan,
        request.plan,
        request.view,
        &rows,
        previous,
        &mut |view, window| {
            let view = plan.views.get(&view).ok_or(Refusal::Missing)?;
            let frame = &mut **frame.borrow_mut();
            let args = if plan.queries[&view.query]
                .parameters
                .iter()
                .any(|p| p.source == ParameterSource::Caller)
            {
                request.parameters.as_slice()
            } else {
                &[]
            };
            frame.check_view(evaluator, view, args, &request.display)?;
            let output = frame.list(evaluator, view.query, window, args);
            let readers = [evaluator.session.clearance(), &request.display];
            let output = match frame.counters.listed(output, readers, frame.labels)? {
                Ok(output) => output,
                Err(failure) => return Ok(Err(failure)),
            };
            frame
                .project(
                    &output,
                    readers[0],
                    readers[1],
                    &ViewWindow::default(),
                    evaluator,
                    view,
                )
                .map(Ok)
        },
        render::Show {
            hole: &mut |template, id, target, datum, selected_by| {
                let mut frame = frame.borrow_mut();
                let hole = &plan.templates[&template].holes[&id];
                let target = target.selected_by(selected_by, frame.labels);
                if let Some(shown) = target.display(
                    template,
                    id,
                    datum,
                    evaluator,
                    &request.display,
                    frame.labels,
                )? {
                    if let SinkClass::Trusted { policy } = hole.sink
                        && let Value::Text(text) = &*datum.value
                    {
                        return Ok(Some(Datum::new(
                            Value::Trusted(policy, text.clone()),
                            datum.label.clone(),
                        )));
                    }
                    Ok(Some(shown))
                } else if frame.releasing
                    && !target.text_control(plan, hole)
                    && !target.public_property(hole)
                {
                    Err(Refusal::Refused)
                } else {
                    Ok(None)
                }
            },
            place: &mut |around| {
                let mut frame = frame.borrow_mut();
                let labels = &mut *frame.labels;
                let public = labels.public();
                around
                    .iter()
                    .all(|label| labels.can_write_ids(label, &public) == Ok(true))
            },
            fits: &mut |template, id, target, datum, selected_by| {
                let labels = &mut *frame.borrow_mut().labels;
                let hole = &plan.templates[&template].holes[&id];
                // The control or the property is blank instead.
                if target.text_control(plan, hole)
                    || target
                        .selected_by(selected_by, labels)
                        .public_property(hole)
                {
                    return Ok(true);
                }
                let admits = |datum: &Datum, labels: &mut LabelDictionary| {
                    let display = &request.display;
                    let shown = target.display(template, id, datum, evaluator, display, labels)?;
                    Ok(shown.is_some())
                };
                if admits(datum, labels)? {
                    return Ok(true);
                }
                // A failed value has nothing to check but its label.
                let label = datum.joined_label(labels).map_err(|_| Refusal::Refused)?;
                let failed = Value::Reason(UnavailableReason::Error);
                admits(&Datum::new(failed, label), labels)
            },
        },
    )?;
    Ok((rows, scene))
}

fn diff_rows(previous: &[OutputRow], next: &[OutputRow]) -> Result<Vec<Delta>, Refusal> {
    let before: BTreeMap<_, _> = previous.iter().map(|row| (row.id, row)).collect();
    let after: BTreeMap<_, _> = next.iter().map(|row| (row.id, row)).collect();
    if before.len() != previous.len() || after.len() != next.len() {
        return Err(Refusal::InvalidInput);
    }
    let mut changes = Vec::new();
    let mut order = Vec::new();
    for row in previous {
        if after.contains_key(&row.id) {
            order.push(row.id);
        } else {
            changes.push(Delta::Remove { row: row.id });
        }
    }
    let mut anchor = None;
    for row in next.iter().rev() {
        if let Some(old) = before.get(&row.id) {
            let position = order
                .iter()
                .position(|id| *id == row.id)
                .ok_or(Refusal::InvalidInput)?;
            if order.get(position + 1).copied() != anchor {
                order.remove(position);
                let at = anchor
                    .and_then(|id| order.iter().position(|item| *item == id))
                    .unwrap_or(order.len());
                order.insert(at, row.id);
                changes.push(Delta::Move {
                    row: row.id,
                    before: anchor,
                });
            }
            if old.record.label != row.record.label
                || (*old.record.value == Value::Undefined)
                    != (*row.record.value == Value::Undefined)
            {
                changes.push(Delta::Remove { row: row.id });
                changes.push(Delta::Insert {
                    row: row.id,
                    before: anchor,
                    record: row.record.clone(),
                });
            } else if old.record != row.record {
                let old = old.fields()?;
                let new = row.fields()?;
                let fields = old
                    .keys()
                    .chain(new.keys())
                    .filter(|field| old.get(field) != new.get(field))
                    .map(|field| (*field, new.get(field).cloned()))
                    .collect();
                changes.push(Delta::Update {
                    row: row.id,
                    fields,
                });
            }
        } else {
            let at = anchor
                .and_then(|id| order.iter().position(|item| *item == id))
                .unwrap_or(order.len());
            order.insert(at, row.id);
            changes.push(Delta::Insert {
                row: row.id,
                before: anchor,
                record: row.record.clone(),
            });
        }
        anchor = Some(row.id);
    }
    Ok(changes)
}
