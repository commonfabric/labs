//! Writer selection on a retained field or collection membership (§8.15.12).

use super::*;
use kernel::decisions::{WriterRequirement, reauthorize_writers};

/// One alternative in a change report. A stored predecessor can require a
/// gesture without naming its surface and action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WriterBinding {
    Handler(HandlerId),
    Reviewed(HandlerId),
    Paired(HandlerId, UiContract),
}

impl WriterBinding {
    fn decode(atom: &PolicyAtom) -> Option<Self> {
        if let Some(id) = crate::plan::predecessor_writer(atom) {
            return Some(Self::Reviewed(id));
        }
        match atom.writer()? {
            (id, None) => Some(Self::Handler(id)),
            (id, Some(contract)) => Some(Self::Paired(id, contract)),
        }
    }

    fn requirement(&self) -> WriterRequirement {
        let (id, gesture) = match self {
            Self::Handler(id) => (id, false),
            Self::Reviewed(id) | Self::Paired(id, _) => (id, true),
        };
        WriterRequirement {
            symbol: id.0,
            gesture,
        }
    }
}

// The compiler emits one disjunction of writers and separate conditions.
// Conjunctions of several writer lists and mixed clauses stay on the
// ordinary implication path. A UI contract with no writer is independent.
fn split(policy: &PolicyDef, scalar_pair: bool) -> Option<(Vec<WriterBinding>, PolicyDef)> {
    let mut clauses = policy
        .authorized_writers
        .as_ref()?
        .clauses
        .iter()
        .filter(|clause| {
            clause
                .alternatives
                .iter()
                .any(|a| matches!(a.kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER))
        });
    let clause = clauses.next()?;
    if clauses.next().is_some() {
        return None;
    }
    let mut bindings = clause
        .alternatives
        .iter()
        .map(WriterBinding::decode)
        .collect::<Option<Vec<_>>>()?;
    let mut rest = policy.clone();
    let clauses = &mut rest.authorized_writers.as_mut()?.clauses;
    clauses.remove(clause);
    if let Some(ui) = policy.condition(atom_kind::UI_ACTION) {
        // A scalar TrustedActionWrite stores its pair in two clauses.
        // A shared condition still governs every plain handler in the
        // report, even when it stays in both policies for comparison.
        if scalar_pair && matches!(bindings.as_slice(), [WriterBinding::Handler(_)]) {
            clauses.retain(|c| !c.alternatives.contains(ui));
        }
        for binding in &mut bindings {
            if let WriterBinding::Handler(id) = binding {
                *binding = WriterBinding::Paired(*id, ui.ui_contract()?);
            }
        }
    }
    Some((bindings, rest))
}

fn split_target(
    target: Target,
    policy: &PolicyDef,
    other: &PolicyDef,
) -> Option<(Vec<WriterBinding>, PolicyDef)> {
    if policy.authorized_writers == other.authorized_writers {
        return None;
    }
    // A shared condition stays on both policies even when a writer list
    // shrinks to one. Membership pairs are always inline in the alternative.
    let scalar_pair = matches!(target, Target::Field(..))
        && policy.condition(atom_kind::UI_ACTION) != other.condition(atom_kind::UI_ACTION);
    split(policy, scalar_pair)
}

/// Reconstructs the writer changes of a recorded installation from its two
/// retained executables. Inspection never grants permission to install them.
pub fn writer_changes(old: &ExecutablePlan, new: &ExecutablePlan) -> Vec<SchemaChange> {
    let mut changes = Vec::new();
    if old.header.lineage != new.header.lineage {
        return changes;
    }
    let mut visit = |target, from: Option<PolicyId>, to: Option<PolicyId>| {
        if let Some(a) = from.and_then(|id| old.policies.get(&id))
            && let Some(b) = to.and_then(|id| new.policies.get(&id))
            && let Some((before, _)) = split_target(target, a, b)
            && let Some((after, _)) = split_target(target, b, a)
            && before != after
        {
            changes.push(SchemaChange {
                target,
                change: Change::ReauthorizedWriters { before, after },
            });
        }
    };
    for (&r, a) in &old.relations {
        let Some(b) = new.relations.get(&r) else {
            continue;
        };
        visit(
            Target::Relation(r),
            a.policies.authorized_writers,
            b.policies.authorized_writers,
        );
        for (&f, x) in &a.fields {
            if let Some(y) = b.fields.get(&f) {
                visit(Target::Field(r, f), x.write_ceiling, y.write_ceiling);
            }
        }
    }
    changes
}

// A second writer on an authored field also requires the acting principal
// on the replacement value. This checks the next write. The stored field
// already carries the same authorship declaration on both plans.
fn retained_authorship(input: &UpgradeCheckInput<'_>, target: Target, atom: &PolicyAtom) -> bool {
    let Target::Field(r, f) = target else {
        return false;
    };
    let relation = &input.candidate.relations[&r];
    let field = &relation.fields[&f];
    if field.write_requirement(&relation.policies) != field.write_ceiling {
        return false;
    }
    let plans: [&ExecutablePlan; 2] = [input.current, input.candidate];
    atom.kind == atom_kind::AUTHORED_BY
        && matches!(
            atom.parameters.as_slice(),
            [AtomParameter::Context {
                value: ContextValue::Principal
            }]
        )
        && plans.into_iter().all(|plan| {
            policy(plan, plan.relations[&r].fields[&f].floor).and_then(|p| p.authorship.as_ref())
                == Some(atom)
        })
}

pub(super) struct Comparison {
    pub before: PolicyDef,
    pub after: PolicyDef,
    pub change: Option<Change>,
}

pub(super) fn compare(
    input: &UpgradeCheckInput<'_>,
    target: Target,
    old: &PolicyDef,
    new: &PolicyDef,
) -> Result<Option<Comparison>, UpgradeRejection> {
    let Some((before, a)) = split_target(target, old, new) else {
        return Ok(None);
    };
    let Some((after, mut b)) = split_target(target, new, old) else {
        return Err(LoosenedIntegrity(target));
    };
    let requirements = |writers: &[WriterBinding]| {
        writers
            .iter()
            .map(WriterBinding::requirement)
            .collect::<Vec<_>>()
    };
    if !reauthorize_writers(&requirements(&before), &requirements(&after)) {
        return Err(LoosenedIntegrity(target));
    }
    if a.integrity == IntegrityExpr::None
        && let IntegrityExpr::Atom { atom } = &b.integrity
        && retained_authorship(input, target, atom)
    {
        b.integrity = IntegrityExpr::None;
    }
    // A scalar pair can also be written as a one-element disjunction.
    // Compare the other conditions even if only the encoding changed.
    Ok(Some(Comparison {
        before: a,
        after: b,
        change: (before != after).then_some(Change::ReauthorizedWriters { before, after }),
    }))
}
