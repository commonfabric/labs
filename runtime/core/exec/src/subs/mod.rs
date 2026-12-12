//! Per-frame recomputation, viewer-class sharing, and output deltas.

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
    pub space: &'a [u8],
    pub instance: &'a [u8],
    pub identity: &'a commonfabric_core_ir::identity::SpaceIdentity,
    pub bindings: Option<&'a dyn crate::eval::QueryBindings>,
    pub policies: Option<&'a BTreeMap<PolicyId, commonfabric_core_kernel::TimedLabel>>,
}

/// Releases whole batches of labeled edits on a frame boundary.
#[derive(Clone, Default)]
pub struct SubscriptionManager {
    entries: BTreeMap<u32, Entry>,
    renderer: Renderer,
}

impl SubscriptionManager {
    pub(crate) fn contains(&self, id: u32) -> bool {
        self.entries.contains_key(&id)
    }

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
            space,
            instance,
            identity,
            bindings: query_bindings,
            policies,
        } = snapshot;
        let mut frame = Frame::new(labels, counters, fuel);
        let mut renderer = self.renderer.clone();
        let mut pending = BTreeMap::new();
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        for (&id, entry) in &self.entries {
            if entry.request.plan != plan.hash()
                || entry.request.space != space
                || entry.request.instance != instance
            {
                continue;
            }
            let mut entry = entry.clone();
            let viewer = entry.request.session.clone();
            let mut evaluator =
                Evaluator::new(&plan, world, &viewer, identity, &bindings, &authority);
            evaluator.query_bindings = query_bindings;
            evaluator.policies = policies;
            let delivery = refresh(&mut renderer, &mut entry, &evaluator, &mut frame)?;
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

    /// Recomputes a single subscription against its latest browser-visible snapshot.
    pub(crate) fn refresh_one(
        &mut self,
        id: u32,
        evaluator: &Evaluator<'_>,
        labels: &mut LabelDictionary,
        counters: &mut EvalCounters,
        fuel: u64,
    ) -> Result<Delivery, Refusal> {
        let mut entry = self.entries.get(&id).cloned().ok_or(Refusal::Missing)?;
        let mut renderer = self.renderer.clone();
        let delivery = refresh(
            &mut renderer,
            &mut entry,
            evaluator,
            &mut Frame::new(labels, counters, fuel),
        )?;
        self.renderer = renderer;
        self.entries.insert(id, entry);
        Ok(delivery)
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
        let mut batch = RenderBatch::default();
        if let Some(mut entry) = self.entries.remove(&id) {
            Renderer::remove(&mut entry.mounted, &mut batch);
        }
        batch
    }

    pub(crate) fn rekey(&mut self, id: u32, from: Id, to: Id) -> RenderBatch {
        let mut batch = RenderBatch::default();
        if let Some(mounted) = self
            .entries
            .get_mut(&id)
            .and_then(|entry| entry.mounted.as_mut())
        {
            mounted.rekey(from, to, &mut batch);
        }
        batch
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
}

impl<'a> Frame<'a> {
    fn new(labels: &'a mut LabelDictionary, counters: &'a mut EvalCounters, fuel: u64) -> Self {
        Self {
            labels,
            counters,
            fuel,
            shared: Vec::new(),
        }
    }

    fn query(
        &mut self,
        evaluator: &Evaluator<'_>,
        query: QueryId,
        params: &[Datum],
    ) -> Result<Rc<QueryOutput>, Refusal> {
        let definition = &evaluator.plan().queries[&query];
        let share = evaluator.query_bindings.is_none()
            && !definition.viewer_dependent
            && definition
                .parameters
                .iter()
                .all(|param| param.source == ParameterSource::Caller)
            && !definition.inputs.contains(&ViewInput::Viewer)
            && evaluator.plan().functions.iter().all(|f| {
                f.kind != FunctionKind::Pure
                    || !f.effects.context.contains(&ContextValue::Principal)
            });
        if share {
            for computed in &self.shared {
                if computed.query == query
                    && computed.params == params
                    && cfc::same_visibility(
                        evaluator.world,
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
            .query(query, params, self.labels, self.fuel, self.counters)
            .map(Rc::new);
        if share {
            self.shared.push(Computation {
                query,
                params: params.to_vec(),
                viewer: evaluator.session.clone(),
                output: output.clone(),
            });
        }
        output
    }

    fn check_view(
        &mut self,
        evaluator: &Evaluator<'_>,
        view: &ViewDef,
        args: &[Datum],
        display: &Clearance,
    ) -> Result<(), Refusal> {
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
        Ok(allowed)
    }

    fn project(
        &mut self,
        output: &QueryOutput,
        viewer: &Clearance,
        display: &Clearance,
        window: &ViewWindow,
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
        for row in output
            .rows
            .iter()
            .skip(start)
            .take(window.count.map_or(usize::MAX, |n| n as usize))
        {
            if !self.allowed(viewer, display, &row.record.label)? {
                return Err(Refusal::Refused);
            }
            let mut fields = BTreeMap::new();
            for (&id, value) in row.fields()? {
                if cfc::readable(value, viewer, self.labels).map_err(|_| Refusal::Refused)?
                    && cfc::readable(value, display, self.labels).map_err(|_| Refusal::Refused)?
                {
                    fields.insert(id, value.clone());
                }
            }
            rows.push(OutputRow {
                record: Datum::new(Value::Record(fields), row.record.label.clone()),
                ..row.clone()
            });
        }
        Ok(rows)
    }
}

fn refresh(
    renderer: &mut Renderer,
    entry: &mut Entry,
    evaluator: &Evaluator<'_>,
    frame: &mut Frame<'_>,
) -> Result<Delivery, Refusal> {
    let mut delivery = Delivery::default();
    let request = &entry.request;
    match evaluate(evaluator, request, frame) {
        Ok((rows, scene)) => {
            delivery.deltas = diff_rows(&entry.rows, &rows)?;
            renderer.diff(&mut entry.mounted, scene, &mut delivery.render)?;
            entry.rows = rows;
            entry.refused = false;
        }
        Err(_) => {
            Renderer::remove(&mut entry.mounted, &mut delivery.render);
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
                    .push(Change::Refused { event: None });
            }
            entry.refused = true;
        }
    }
    Ok(delivery)
}

fn evaluate(
    evaluator: &Evaluator<'_>,
    request: &Subscription,
    frame: &mut Frame<'_>,
) -> Result<(Vec<OutputRow>, render::Scene), Refusal> {
    let plan = evaluator.plan();
    let view = plan.views.get(&request.view).ok_or(Refusal::Missing)?;
    frame.check_view(evaluator, view, &request.parameters, &request.display)?;
    let output = frame.query(evaluator, view.query, &request.parameters)?;
    let rows = frame.project(
        &output,
        request.session.clearance(),
        &request.display,
        &request.window,
    )?;
    let frame = RefCell::new(frame);
    let scene = render::scene(
        plan,
        request.plan,
        request.view,
        &rows,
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
            let output = frame.query(evaluator, view.query, args)?;
            let output = match window {
                Some(window) => Rc::new(evaluator.template_window(
                    view.query,
                    window,
                    args,
                    &output,
                    frame.labels,
                    frame.fuel,
                    frame.counters,
                )?),
                None => output,
            };
            frame.project(
                &output,
                request.session.clearance(),
                &request.display,
                &ViewWindow::default(),
            )
        },
        &mut |hole, datum| {
            if matches!(hole.sink, SinkClass::Trusted { .. }) {
                return Ok(None);
            }
            if cfc::readable(datum, &request.display, frame.borrow_mut().labels)
                .map_err(|_| Refusal::Refused)?
            {
                Ok(Some(datum.clone()))
            } else {
                Ok(None)
            }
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
            if old.record.label != row.record.label {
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
