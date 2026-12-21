//! Convert the verified report once, while committing the installation.

use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, SubPlanTarget};
use commonfabric_core_store::binding;
use commonfabric_core_store::space::writer_audit::{WriterChange, WriterChanges, WriterGrant};
use commonfabric_core_verify::upgrade::{Change, SchemaChange, Target, WriterBinding};
use commonfabric_core_verify::{
    PlanSchema, VerifiedPlan,
    upgrade::{LockUpgradeInput, RowWork, UpgradeCheckInput, verify_upgrade},
};

fn grant(binding: &WriterBinding) -> WriterGrant {
    match binding {
        WriterBinding::Handler(id) => WriterGrant::Handler(id.0),
        WriterBinding::Reviewed(id) => WriterGrant::Reviewed(id.0),
        WriterBinding::Paired(id, ui) => WriterGrant::Paired {
            handler: id.0,
            action: ui.action.clone(),
            surface: ui.trusted_pattern.clone(),
            integrity: ui.required_event_integrity.clone(),
        },
    }
}

/// Preserve the target identities and both complete alternatives in report order.
pub fn record_writer_changes(report: &[SchemaChange]) -> WriterChanges {
    let mut edits = Vec::new();
    for edit in report {
        if let Change::ReauthorizedWriters { before, after } = &edit.change {
            let (relation, field) = match edit.target {
                Target::Relation(r) => (r.0, None),
                Target::Field(r, f) => (r.0, Some(f.0)),
                Target::Existence(_) | Target::Index(..) => unreachable!("invalid writer target"),
            };
            edits.push(WriterChange {
                relation,
                field,
                before: before.iter().map(grant).collect(),
                after: after.iter().map(grant).collect(),
            });
        }
    }
    WriterChanges::V1(edits)
}

/// Check a retained predecessor without executing it. Immediate installations
/// have no private generation in which to rewrite rows. A refused transition
/// returns no report and the host must abandon the installation.
pub fn immediate_writer_changes(
    old: &ExecutablePlan,
    hash: PlanHash,
    candidate: &VerifiedPlan<'_>,
    locks: LockUpgradeInput<'_>,
    mut load: impl FnMut(PlanHash) -> binding::Result<ExecutablePlan>,
) -> binding::Result<Option<WriterChanges>> {
    // An update can replace an import. Only the predecessor's own
    // dependency closure can establish its schema.
    let mut imports = vec![];
    let mut seen = std::collections::BTreeSet::new();
    let mut stack = vec![];
    let push = |stack: &mut Vec<_>, plan: &ExecutablePlan| {
        for sub in plan.sub_plans.values() {
            if let SubPlanTarget::Plan { hash } = sub.target {
                stack.push((hash, None));
            }
        }
    };
    push(&mut stack, old);
    while let Some((id, pending)) = stack.pop() {
        if let Some(plan) = pending {
            imports.push((id, plan));
        } else if seen.insert(id) {
            let plan = load(id)?;
            let index = stack.len();
            push(&mut stack, &plan);
            stack.insert(index, (id, Some(plan)));
        }
    }
    let schema = PlanSchema::stored_bundle(old, hash, &imports)
        .map_err(|_| binding::Error::Format("Invalid installed predecessor"))?;
    let Ok(report) = verify_upgrade(&UpgradeCheckInput::new(&schema, candidate, locks)) else {
        return Ok(None);
    };
    if report
        .changes
        .iter()
        .any(|c| c.row_work() != RowWork::NoRowRewrite)
    {
        return Ok(None);
    }
    Ok(Some(record_writer_changes(&report.changes)))
}
