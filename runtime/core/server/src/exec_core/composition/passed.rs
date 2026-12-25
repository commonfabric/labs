//! Reads an output that the root of a space passes on from another instance,
//! for a lookup in that root.

use super::*;
use crate::exec_core::demand;
use commonfabric_core_exec::{
    availability::Reason,
    eval::{OutputRow, member::SourcePlan},
    runtime::QueryOrder,
    wish::{self, Unavailable},
};
use commonfabric_core_kernel::TimedLabel;
use std::rc::Rc;

/// An output in the label dictionary of the person who looks it up.
struct PassedOutput {
    source: Rc<dyn SourcePlan>,
    output: QueryOutput,
}

impl wish::Passed for PassedOutput {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.source.plan()
    }

    fn output(&self) -> &QueryOutput {
        &self.output
    }
}

/// What a lookup gets of an output that a root passes on.
pub(crate) type Supplied = Result<Rc<dyn wish::Passed>, Unavailable>;

/// Whether a root that runs `plan` gives its output `name` through another
/// instance: a spread passes it on, or its view reads a member of an instance.
/// `member` says which inputs hold the member of an instance.
pub(crate) fn passes_on(
    plan: &ExecutablePlan,
    name: &Text,
    member: impl Fn(&InputId) -> bool,
) -> bool {
    let mut outputs = plan.interface.outputs.iter();
    match outputs.find(|(_, output)| output.name.current == *name) {
        None => plan.interface.delegate.is_some(),
        Some((view, _)) => {
            !plan.interface.requires.is_empty() && reads_members(plan, *view, &member)
        }
    }
}

/// Whether `view` depends on a member of an instance, also through the views,
/// queries and functions that it uses.
fn reads_members(plan: &ExecutablePlan, view: ViewId, member: &dyn Fn(&InputId) -> bool) -> bool {
    let mut inputs = demand::dependencies(plan, [ViewInput::View { view }]);
    let mut queries = Vec::new();
    let mut seen = (BTreeSet::new(), BTreeSet::new());
    loop {
        for input in std::mem::take(&mut inputs) {
            match input {
                ViewInput::Binding { input } if member(&input) => return true,
                ViewInput::View { view } => queries.push(plan.views[&view].query),
                ViewInput::Members {
                    collection: CollectionSource::Query { query },
                    ..
                } => queries.push(query),
                _ => {}
            }
        }
        let Some(id) = queries.pop() else {
            return false;
        };
        let Some(query) = plan.queries.get(&id).filter(|_| seen.0.insert(id)) else {
            continue;
        };
        let taken = query
            .parameters
            .iter()
            .any(|p| matches!(&p.source, ParameterSource::Input { input } if member(input)));
        if taken {
            return true;
        }
        inputs = demand::dependencies(plan, query.inputs.iter().cloned());
        let mut functions = Vec::from_iter(query.dependencies(plan).functions);
        while let Some(id) = functions.pop() {
            let function = plan.functions.get(id.0 as usize);
            let Some(function) = function.filter(|_| seen.1.insert(id)) else {
                continue;
            };
            let reads = &function.effects.reads;
            let reads_export = function.body.contains_op(
                |op| matches!(op, Operation::Library { op, .. } if op.member_parts().is_some()),
            );
            if reads_export || reads.inputs.iter().any(member) {
                return true;
            }
            functions.extend(&function.calls);
            queries.extend(&reads.queries);
        }
    }
}

impl Declaration<'_> {
    /// Whether this root gives its output `name` through another instance.
    pub(crate) fn passes_on(&self, name: &Text) -> bool {
        let prefix = format!("member:{}.", self.name);
        let named = self.lock.exports.active.iter();
        let members = named
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(_, &id)| InputId(id))
            .collect::<BTreeSet<_>>();
        passes_on(&self.plan, name, |input| members.contains(input))
    }
}

impl Frame {
    /// Evaluates the output `name` of this frame's instance, which `provider`
    /// declares, and moves it into the dictionary `labels` of the reader.
    /// `audience` is the label of everything that led here. A value that the
    /// reader may not read, or that cannot be computed, is withheld, and the
    /// reader learns no more.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn supply(
        &self,
        provider: &Declaration,
        source: Rc<dyn SourcePlan>,
        identity: &SpaceIdentity,
        dictionary: &mut LabelDictionary,
        name: &Text,
        labels: &mut LabelDictionary,
        audience: &TimedLabel,
    ) -> Supplied {
        let plan = &provider.plan;
        if self.hash != plan.hash() {
            return Err(Unavailable::Withheld);
        }
        let mut outputs = plan.interface.outputs.iter();
        let (&view, declared) = outputs
            .find(|(_, output)| output.name.current == *name)
            .ok_or(Unavailable::Export)?;
        let mut counters = EvalCounters::default();
        let result = Evaluator::new(
            plan,
            &self.world,
            &self.session,
            identity,
            &Default::default(),
            &Default::default(),
        )
        .available_query(
            plan.views[&view].query,
            &[],
            dictionary,
            16_777_216,
            &mut counters,
        );
        if let Some(space) = self.world.withheld.read() {
            return Err(Unavailable::Away(space));
        }
        let mut output = result.map_err(|failed| {
            if let Reason::Error { kind, .. } = &failed.reason {
                members::report_export(provider, view, kind == "Limit");
            }
            missing(&failed.reason)
        })?;
        let reasons = output.rows.iter().filter_map(|row| row.record.reason());
        if let Some(reason) = reasons.map(Reason::from).min_by_key(|reason| {
            // A value that can still arrive says nothing if another one cannot.
            matches!(reason, Reason::Pending | Reason::Syncing)
        }) {
            return Err(missing(&reason));
        }
        if let LabelExpr::Declared { policy } = declared.label {
            let floor = self.world.policies.get(&policy);
            let floor = floor.ok_or(Unavailable::Withheld)?;
            output.existence = dictionary
                .observe(&output.existence, floor)
                .map_err(|_| Unavailable::Withheld)?;
        }
        let clearance = self.session.clearance();
        let existence = Datum::new(Value::Undefined, output.existence);
        let mut transfer = |datum: &Datum| {
            // The provider's roles decide first, as they do for a reference.
            if !commonfabric_core_exec::cfc::readable(datum, clearance, dictionary).unwrap_or(false)
            {
                return Err(Unavailable::Withheld);
            }
            commonfabric_core_exec::across::transfer_observing(datum, dictionary, labels, audience)
                .map_err(|_| Unavailable::Withheld)
        };
        let existence = transfer(&existence)?.label;
        let rows = output
            .rows
            .iter()
            .zip(0..)
            .map(|(row, position)| {
                Ok(OutputRow {
                    id: row.id,
                    record: transfer(&row.record)?,
                    order: Rc::new(QueryOrder::Ordinal(position)),
                })
            })
            .collect::<Result<_, Unavailable>>()?;
        let output = QueryOutput {
            rows,
            existence,
            cursors: Default::default(),
        };
        Ok(Rc::new(PassedOutput { source, output }))
    }
}

fn missing(reason: &Reason) -> Unavailable {
    match reason {
        Reason::Pending | Reason::Syncing => Unavailable::Syncing,
        Reason::Refused | Reason::Error { .. } | Reason::Obsolete { .. } => Unavailable::Withheld,
    }
}

/// What a lookup finds behind a path that ends without the value. If a label
/// limits who can read the path, this does not tell that nothing is there.
pub(crate) fn behind(path: &commonfabric_core_kernel::Label, supplied: Supplied) -> Supplied {
    match supplied {
        Err(Unavailable::Export) if *path != Default::default() => Err(Unavailable::Withheld),
        supplied => supplied,
    }
}
