//! Compares the artifacts that two compilers wrote for one entry.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::{decode_executable, executable_hash};
use commonfabric_core_verify::{
    InstalledPlan,
    upgrade::{
        LockScope, LockSnapshot,
        compare::{Difference, Kind, differences, identifiers},
    },
};
use serde::Deserialize;
use serde_json::json;

use super::Result;

/// One compile's output directory: its lock, and each plan with its bytes in
/// dependency order, the entry last.
struct Output {
    lock: PlanLock,
    plans: Vec<(String, Vec<u8>)>,
}

/// The part of `manifest.json` that names the plans.
#[derive(Deserialize)]
struct Manifest {
    links: Vec<Artifact>,
    root: Artifact,
}

#[derive(Deserialize)]
struct Artifact {
    root: String,
    plan: String,
}

impl Output {
    fn read(dir: &Path) -> Result<Self> {
        let read = |name: &str| {
            let path = dir.join(name);
            fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
        };
        let manifest: Manifest = serde_json::from_slice(&read("manifest.json")?)?;
        let artifacts = manifest.links.into_iter().chain([manifest.root]);
        let plans = artifacts.map(|artifact| Ok((artifact.root, read(&artifact.plan)?)));
        let lock = String::from_utf8(read("root.lock")?)?;
        Ok(Self {
            lock: PlanLock::parse(&lock).map_err(|e| format!("{e:?}"))?,
            plans: plans.collect::<Result<_>>()?,
        })
    }
}

/// Names a number of the lock as an author would, such as `field shelf.boxes`.
fn place(locks: [&LockSnapshot<'_>; 2], id: u32) -> Option<String> {
    // The later lock keeps every number, and the earlier one the name of a
    // number that has been retired since.
    let find = |id| {
        let found = locks.iter().filter_map(|lock| lock.describe(id));
        found.max_by_key(|(_, name)| name.is_some())
    };
    let (scope, name) = find(id)?;
    let name = name.unwrap_or("?");
    Some(match scope {
        LockScope::Relation => format!("relation {name}"),
        LockScope::Fields(relation) => {
            let owner = find(relation.0).and_then(|(_, name)| name).unwrap_or("?");
            format!("field {owner}.{name}")
        }
        LockScope::Site => format!("site {name}"),
        LockScope::Handler => format!("handler {name}"),
        LockScope::View => format!("view {name}"),
        LockScope::Template => format!("template {name}"),
        LockScope::Export => format!("export {name}"),
        LockScope::Policy => format!("policy {name}"),
    })
}

/// Lists how the later plans differ from the earlier ones, and which of the
/// earlier ones this build's verifier no longer accepts.
pub fn run(before: &Path, after: &Path) -> Result<()> {
    let (before, after) = (Output::read(before)?, Output::read(after)?);
    let invalid = |e| format!("invalid lock: {e:?}");
    let old = before.lock.upgrade_snapshot().map_err(invalid)?;
    let new = after.lock.upgrade_snapshot().map_err(invalid)?;
    let mut found = Vec::new();
    let mut report = |plan: Option<&str>, all: BTreeSet<Difference>| {
        found.extend(all.into_iter().map(|difference| {
            json!({
                "plan": plan,
                "kind": difference.kind.name(),
                "urgent": difference.kind.urgent(),
                "part": difference.part,
                "at": difference.at.and_then(|id| place([&new, &old], id)),
            })
        }));
    };
    // The two compilers may divide a pattern into other linked plans.
    let unmatched = || {
        BTreeSet::from([Difference {
            kind: Kind::Unpaired,
            part: "linked plan",
            at: None,
        }])
    };
    report(None, identifiers(&old, &new));

    let mut later = BTreeMap::new();
    for (root, bytes) in &after.plans {
        let plan = decode_executable(bytes).map_err(|e| format!("{root}: {e:?}"))?;
        later.insert(root, plan);
    }
    let mut refused = Vec::new();
    let mut installed: Vec<InstalledPlan> = Vec::new();
    for (root, bytes) in &before.plans {
        let next = later.remove(root);
        let mut refuse = |reason: String| refused.push(json!({ "plan": root, "reason": reason }));
        let earlier = match decode_executable(bytes) {
            Ok(plan) => plan,
            Err(error) => {
                refuse(format!("{error:?}"));
                continue;
            }
        };
        let hash = executable_hash(&earlier).map_err(|e| format!("{root}: {e:?}"))?;
        let imports: Vec<_> = installed.iter().collect();
        match InstalledPlan::install_with_imports(bytes, hash, &imports) {
            Ok(plan) => installed.push(plan),
            Err(error) => refuse(error.to_string()),
        }
        let differences = next.map_or_else(unmatched, |next| differences(&earlier, &next));
        report(Some(root), differences);
    }
    for root in later.keys() {
        report(Some(root), unmatched());
    }
    println!("{}", json!({ "refused": refused, "differences": found }));
    Ok(())
}
