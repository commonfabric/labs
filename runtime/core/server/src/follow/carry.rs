//! A typed pair in a committed replacement permits a lookup against
//! the predecessor. The ordinary live checks still decide each use.

use crate::lifecycle::chain::Verified;
use commonfabric_core_exec::space_instance::following;
use commonfabric_core_identity::releases::{Action, ReplacementMap, SignedStatement, Statement};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::binding::{Snapshot, Store};

/// Source of the committed verb pairs for this request. A queued event
/// already holds its read transaction.
pub(crate) enum Revisions<'a, 's> {
    Store(&'a Store),
    Snapshot(&'a Snapshot<'s>),
}

fn mapped(
    snapshot: &Snapshot<'_>,
    lineage: LineageId,
) -> Option<(PlanHash, ExecutablePlan, ReplacementMap)> {
    let bytes = following::replacement_map(snapshot, lineage).ok()??;
    let (hash, statement) = bytes.split_first_chunk::<32>()?;
    let hash = PlanHash(*hash);
    let Statement::Publication(publication) =
        SignedStatement::decode_stored(statement).ok()?.statement
    else {
        return None;
    };
    let Action::Deprecate {
        replacement: Some(pointer),
        ..
    } = publication.action
    else {
        return None;
    };
    let old = decode_executable(&following::executable_bytes(snapshot, hash).ok()??).ok()?;
    if old.header.lineage.0 != publication.lineage
        || pointer.lineage != lineage.0
        || executable_hash(&old).ok()? != hash
    {
        return None;
    }
    Some((hash, old, pointer.map?))
}

pub(in crate::directory) fn permits(
    revisions: Revisions<'_, '_>,
    session: &Verified,
    plan: &ExecutablePlan,
    verb: VerbId,
) -> bool {
    let allows = |plan: &ExecutablePlan, id| {
        plan.interface.verbs.get(&id).is_some_and(|v| {
            String::from_utf16(&v.name.current.to_utf16()).is_ok_and(|name| {
                session.permits_role(
                    plan.header.lineage.0,
                    &name,
                    crate::describe::verb_role(plan, v.handler)
                        .unwrap_or(commonfabric_core_exec::roles::Role::Reader),
                )
            })
        })
    };
    if allows(plan, verb) {
        return true;
    }
    let carried = |snapshot: &Snapshot<'_>| {
        mapped(snapshot, plan.header.lineage).is_some_and(|(_, old, map)| {
            map.verbs
                .iter()
                .any(|&(from, to)| to == verb.0 && allows(&old, VerbId(from)))
        })
    };
    match revisions {
        Revisions::Store(store) => store.read(|s| Ok(carried(s))).unwrap_or(false),
        Revisions::Snapshot(snapshot) => carried(snapshot),
    }
}
