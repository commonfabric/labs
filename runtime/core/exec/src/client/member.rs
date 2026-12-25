//! Provider inputs for opaque slots, separate from the reader's own rows.

use super::*;
use crate::{Reference, RowKey, runtime::RowTable};
use commonfabric_core_kernel::LabelDictionary;
use std::cell::RefCell;

/// The directory supplies a reader for the duration of one synchronous writer
/// turn. A projection can include several sessions, each with its own clearance.
pub trait Source {
    /// Shares the same committed provider catalog with a projection worker.
    #[cfg(not(target_arch = "wasm32"))]
    fn for_worker(&self) -> Box<dyn Source + Send>;

    fn project(
        &mut self,
        request: Request<'_>,
        rows: &mut BTreeMap<RowKey, views::Row>,
    ) -> Result<(), Refusal>;
}

pub struct Request<'a> {
    pub reader: &'a crate::VerifiedPlan<'a>,
    pub input: InputId,
    pub interface: InterfaceId,
    pub mounts: BTreeMap<Id, (Id, ViewId)>,
    pub viewer: String,
    pub time: u64,
    pub identity: &'a SpaceIdentity,
}

thread_local! {
    static SOURCE: RefCell<Option<Box<dyn Source>>> = const { RefCell::new(None) };
}

/// Captures the current turn's member source before dispatching a projection.
#[cfg(not(target_arch = "wasm32"))]
pub fn worker_source() -> Option<Box<dyn Source + Send>> {
    SOURCE.with_borrow(|source| source.as_ref().map(|s| s.for_worker()))
}

/// Installs the reader on this thread and restores the enclosing scope on unwind.
pub fn with_source<T>(source: Box<dyn Source>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Box<dyn Source>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SOURCE.replace(self.0.take());
        }
    }
    let _scope = Restore(SOURCE.replace(Some(source)));
    run()
}

// An Apply assembling a member and its interface columns can mint intermediate
// IDs. Recover the declared input occurrence without changing the handle.
pub(super) fn project(
    evaluator: &Evaluator,
    view: ViewId,
    source: &[crate::eval::OutputRow],
    output: &mut views::Output,
    labels: &LabelDictionary,
) -> Result<(), Refusal> {
    let plan = evaluator.plan();
    let query = &plan.queries[&plan.views[&view].query];
    let ElementIdentity::Input { from } = query.identity else {
        return Ok(());
    };
    let Operator::Input { input, .. } = query.nodes[from.0 as usize].operator else {
        return Ok(());
    };
    let TypeDef::Reference {
        kind: RefKind::Members { interface },
    } = plan.types[plan.inputs[&input].ty.0 as usize]
    else {
        return Ok(());
    };
    let Some(provider) = evaluator.query_bindings else {
        return Ok(());
    };
    let mut holes = BTreeMap::new();
    for template in plan.templates.values().filter(|t| t.view == view) {
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::MemberView {
                    member,
                    interface: i,
                    view,
                } if *i == interface => {
                    holes.insert(template.holes[member].field.0, *view);
                }
                _ => {}
            }
        }
    }
    if holes.is_empty() || output.rows.is_empty() {
        return Ok(());
    }
    let mut occurrences = BTreeMap::<Id, Vec<Id>>::new();
    let input_rows = provider.input(input, &Default::default())?.rows;
    for row in &input_rows {
        let Value::Reference(Reference::Handle(id)) = *row.record.value else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        occurrences.entry(id).or_default().push(row.id);
    }
    let mut mounts = BTreeMap::new();
    for (source, row) in source.iter().zip(&mut output.rows) {
        for (&field, &view) in &holes {
            let Some(Some(commonfabric_core_store::schema::Value::Ref(bytes))) =
                row.fields.get(&field).map(|f| &f.value)
            else {
                continue;
            };
            let handle = Id::from_bytes(*bytes);
            let Some(ids) = occurrences.get(&handle) else {
                continue;
            };
            // A handle can occur more than once. Keep an existing occurrence
            // or match the input ordinal of an order-preserving map.
            if !ids.contains(&row.id) {
                if let [id] = ids.as_slice() {
                    row.id = *id;
                } else if let crate::runtime::QueryOrder::Ordinal(i) = *source.order
                    && let Some(original) = input_rows.get(i as usize)
                    && ids.contains(&original.id)
                {
                    row.id = original.id;
                } else {
                    continue;
                }
            }
            mounts.insert(row.id, (handle, view));
            break;
        }
    }
    if mounts.is_empty() {
        return Ok(());
    }
    SOURCE.with_borrow_mut(|source| {
        let Some(source) = source else { return Ok(()) };
        let principal = evaluator
            .session
            .parameter(&ParameterSource::Viewer, labels)
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
        let Value::Principal(viewer) = &*principal.value else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        source.project(
            Request {
                reader: plan,
                input,
                interface,
                mounts,
                viewer: String::from_utf16(&viewer.to_utf16()).map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?,
                time: evaluator.session.event_time().try_into().map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?,
                identity: evaluator.identity,
            },
            &mut output.members,
        )
    })
}

/// Project the durable singleton inputs of the selected provider view only.
/// Check the provider's own sinks, membership floors and both clearances before
/// carrying any value into the consumer's release.
pub fn inputs(
    evaluator: &Evaluator,
    view: ViewId,
    display: &Clearance,
    instance: Id,
    labels: &mut LabelDictionary,
) -> Result<BTreeMap<RowKey, views::Row>, Refusal> {
    let plan = evaluator.plan();
    let mut fields = PlanKeys::new();
    let request = BrowserSubscription {
        id: 1,
        plan: plan.hash(),
        instance: instance.as_bytes().to_vec(),
        space: vec![],
        view,
        params: vec![],
        window: Default::default(),
    };
    let mut counters = EvalCounters::default();
    views::walk(plan, &request, |id, window| {
        let def = &plan.views[&id];
        for input in &def.inputs {
            if let ViewInput::Binding { input } = input
                && let Some((key, field)) = evaluator.world.inputs.get(input)
                && plan.relations[&key.relation].scope != Scope::PerSession
            {
                fields.insert(FieldUse {
                    relation: key.relation,
                    field: *field,
                });
            }
        }
        let output = evaluator.read_view(id, &[], None, labels, BUDGET, &mut counters)?;
        if let Some(w) = window {
            Ok(evaluator
                .template_window(def.query, w, &[], &output, labels, BUDGET, &mut counters)?
                .rows)
        } else {
            Ok(output.rows)
        }
    })?;
    if fields.is_empty() {
        return Ok(Default::default());
    }
    let sub = Subscription {
        space: vec![],
        instance: request.instance,
        plan: plan.hash(),
        view,
        parameters: vec![],
        window: Default::default(),
        session: evaluator.session.clone(),
        display: display.clone(),
    };
    crate::subs::check_projection(evaluator, &sub, labels, BUDGET)?;
    let mut rows = RowTable::default();
    for (key, _) in evaluator.world.inputs.values() {
        let target = RowKey {
            id: instance,
            relation: key.relation,
        };
        if !rows.contains_key(&target) && fields.iter().any(|f| f.relation == key.relation) {
            let mut row = views::support_row(evaluator, display, key, labels, Some(&fields))?;
            row.id = instance;
            rows.insert(target, row);
        }
    }
    Ok(rows)
}
