//! A typed pair in a committed replacement permits a lookup against
//! the predecessor. The ordinary live checks still decide each use.

use crate::{
    connectors::{Registry, SinkBinding},
    lifecycle::chain::Verified,
};
use commonfabric_core_exec::{outbox::SinkSpec, space_instance::SpaceInstance};
use commonfabric_core_identity::releases::{Action, ReplacementMap, SignedStatement, Statement};
use commonfabric_core_ir::plan::*;

fn mapped(
    core: &SpaceInstance,
    lineage: LineageId,
) -> Option<(PlanHash, ExecutablePlan, ReplacementMap)> {
    let bytes = core.replacement_map(lineage).ok()??;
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
    let old = decode_executable(&core.executable_bytes(hash).ok()??).ok()?;
    if old.header.lineage.0 != publication.lineage
        || pointer.lineage != lineage.0
        || executable_hash(&old).ok()? != hash
    {
        return None;
    }
    Some((hash, old, pointer.map?))
}

pub(in crate::directory) fn permits(
    core: Option<&SpaceInstance>,
    session: &Verified,
    plan: &ExecutablePlan,
    verb: VerbId,
) -> bool {
    let allows = |plan: &ExecutablePlan, id| {
        plan.interface.verbs.get(&id).is_some_and(|v| {
            String::from_utf16(&v.name.current.to_utf16())
                .is_ok_and(|name| session.permits(plan.header.lineage.0, &name))
        })
    };
    allows(plan, verb)
        || core
            .and_then(|c| mapped(c, plan.header.lineage))
            .is_some_and(|(_, old, map)| {
                map.verbs
                    .iter()
                    .any(|&(from, to)| to == verb.0 && allows(&old, VerbId(from)))
            })
}

pub(in crate::directory) fn sink<'a>(
    core: &SpaceInstance,
    registry: &'a Registry,
    plan: &ExecutablePlan,
    effect: EffectId,
) -> Option<(&'a SinkSpec, &'a SinkBinding)> {
    let (hash, old, map) = mapped(core, plan.header.lineage)?;
    let mut result = None;
    for (from, to) in map.sinks {
        if to != effect.0 {
            continue;
        }
        let id = EffectId(from);
        if let Some(binding) = registry.binding(hash, id, &old.effects.get(&id)?.sink) {
            if result.is_some() {
                return None;
            }
            result = Some(binding)
        }
    }
    result
}
