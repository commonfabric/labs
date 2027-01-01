//! The locks and explanations that both save paths use for created instances.

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::space_instance::{CreatedRefusal, HeldBack};
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_store::binding;
use commonfabric_core_verify::upgrade::LockSnapshot;
use std::collections::BTreeMap;

/// What an author can do about instances that cannot take a new version.
fn way_out(reason: CreatedRefusal) -> String {
    use commonfabric_core_verify::upgrade::{Target, UpgradeRejection as Reason};

    let instead = match reason {
        CreatedRefusal::KeptList(_) => return "Undo the change of that list".into(),
        CreatedRefusal::RetiredList(_) => {
            return "They keep their rows and go on working. The new list begins without any"
                .into();
        }
        CreatedRefusal::MigrationRequired(Some(Target::Field(..)))
        | CreatedRefusal::Upgrade(Reason::IncompatibleTypeWithoutMigration(Target::Field(..))) => {
            "Keep that field as it was and add one with another name"
        }
        CreatedRefusal::Upgrade(Reason::MissingDefault(_) | Reason::MissingInput(_)) => {
            "Give it a default"
        }
        _ => "Undo that change",
    };
    format!(
        "{instead}, or give the pattern another name. With another name, its existing instances \
         keep their version and their data, and the new pattern begins without any"
    )
}

fn created_name(store: &binding::Store, plan: PlanHash) -> binding::Result<String> {
    let path = store.declaration_path(plan)?;
    let name = path.and_then(|path| Some(format!("`{}`", path.rsplit('#').next()?)));
    Ok(name.unwrap_or_else(|| "A pattern of this source".into()))
}

pub(crate) fn created_rule(reason: CreatedRefusal) -> &'static str {
    match reason {
        CreatedRefusal::MigrationRequired(_) => "migration-required",
        _ => "upgrade",
    }
}

/// Says what keeps the instances of a created pattern from its new version, in
/// the names of the new source.
fn created_cause(reason: CreatedRefusal, lock: &PlanLock) -> String {
    use commonfabric_core_verify::upgrade::{Target, UpgradeRejection as Reason};

    let find = |names: &BTreeMap<String, u32>, id: u32| {
        let name = names.iter().find(|(_, known)| **known == id)?.0;
        Some(name.clone())
    };
    // A list is `entry#Note.lines`. The fields that a pattern declares on
    // their own share `entry#Note/PerSpace`.
    let list = |id: u32| {
        let path = find(&lock.relations.active, id)?;
        let pattern = path.rsplit('#').next()?;
        Some(pattern.split_once('.').map(|(_, list)| list.to_string()))
    };
    let name = |target: Target| {
        let name = match target {
            Target::Relation(relation) | Target::Existence(relation) => list(relation.0)?,
            Target::Field(relation, field) => {
                let field = find(&lock.fields.get(&relation.0)?.active, field.0)?;
                Some(match list(relation.0)? {
                    Some(list) => format!("{list}.{field}"),
                    None => field,
                })
            }
            Target::Index(..) => None,
        };
        name.map(|name| format!("`{name}`"))
    };
    let named = |target| name(target).unwrap_or_else(|| "one of its fields".into());
    let named_list = |relation| {
        name(Target::Relation(relation)).map_or("a list".into(), |name| format!("the list {name}"))
    };
    match reason {
        CreatedRefusal::MigrationRequired(target) => format!(
            "{} needs a migration of their rows, which does not reach a pattern that another one \
             creates",
            target.map_or("the change".into(), |target| {
                format!("the change of {}", named(target))
            })
        ),
        CreatedRefusal::KeptList(relation) => format!(
            "they use {}, which this version changes in a way that theirs cannot read or write",
            named_list(relation)
        ),
        CreatedRefusal::RetiredList(relation) => format!(
            "{} is a new one in this version, and their rows are in the old one",
            named_list(relation)
        ),
        CreatedRefusal::Connected => "they depend on other instances that cannot take it".into(),
        CreatedRefusal::Upgrade(reason) => match reason {
            Reason::IncompatibleTypeWithoutMigration(target) => {
                format!("the type of {} changed", named(target))
            }
            Reason::MissingDefault(target) => {
                format!("{} is new and has no default", named(target))
            }
            Reason::MissingInput(input) => {
                let input = find(&lock.exports.active, input.0)
                    .and_then(|path| Some(path.rsplit_once('.')?.1.to_string()))
                    .map_or("one of its inputs".into(), |name| format!("`{name}`"));
                format!("{input} is now required and has no default")
            }
            Reason::LoosenedConfidentiality(target) => {
                format!("the new policy of {} admits more readers", named(target))
            }
            Reason::LoosenedIntegrity(target) => {
                format!("the new policy of {} asks for less evidence", named(target))
            }
            Reason::ConsumerContractBroken(_) => {
                "it no longer fits another instance that is connected to them".into()
            }
            _ => "the server cannot compare it with theirs".into(),
        },
    }
}

/// The locks of the earlier sources whose instances a save can move. Instances
/// whose lock this server cannot read stay on their version.
pub(crate) fn parse_locks(locks: BTreeMap<[u8; 32], Vec<u8>>) -> Vec<([u8; 32], PlanLock)> {
    locks
        .into_iter()
        .filter_map(|(bundle, bytes)| {
            let lock = PlanLock::parse(std::str::from_utf8(&bytes).ok()?).ok()?;
            Some((bundle, lock))
        })
        .collect()
}

pub(crate) fn lock_snapshots(locks: &[([u8; 32], PlanLock)]) -> Vec<([u8; 32], LockSnapshot<'_>)> {
    locks
        .iter()
        .filter_map(|(bundle, lock)| Some((*bundle, lock.upgrade_snapshot().ok()?)))
        .collect()
}

pub(crate) fn refusal_message(
    store: &binding::Store,
    plan: PlanHash,
    reason: CreatedRefusal,
    lock: &PlanLock,
) -> binding::Result<String> {
    let pattern = created_name(store, plan)?;
    let cause = created_cause(reason, lock);
    let problem = match reason {
        CreatedRefusal::KeptList(_) => "stay on an earlier version",
        _ => "cannot take this version",
    };
    Ok(format!(
        "{pattern} has instances in this space that {problem}: {cause}. {}.",
        way_out(reason),
    ))
}

pub(crate) fn held_message(
    store: &binding::Store,
    held: HeldBack,
    lock: &PlanLock,
) -> binding::Result<String> {
    let pattern = created_name(store, held.plan)?;
    let creation = if held.stops_creation {
        " No other instance of it can be created."
    } else {
        ""
    };
    Ok(format!(
        "{pattern} has instances in this space that stay on an earlier version: \
                 {}.{creation} These instances keep the label rules of that version, \
                 even if this save sets stricter ones. {}.",
        created_cause(held.reason, lock),
        way_out(held.reason)
    ))
}
