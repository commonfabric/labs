//! Looks up declaration names across retained locks, using the installed
//! executable as the authority on which permanent IDs still exist.

use commonfabric_core_abi::resolve::{ExportKind, Kind};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{
    binding::{Row, Store},
    schema::Value,
};

use crate::HostResult;

pub(super) struct Declarations {
    locks: Vec<PlanLock>,
    pub(super) plan: ExecutablePlan,
}

impl Declarations {
    pub fn load(store: &Store, hash: PlanHash) -> HostResult<Self> {
        let bytes = store
            .read(|s| s.plan_bytes(hash))?
            .or_else(|| {
                commonfabric_core_exec::space_instance::following::release_bytes(store, hash)
                    .ok()
                    .flatten()
            })
            .ok_or("Missing installed plan")?;
        let (plan, actual) =
            decode_hashed_executable(&bytes).map_err(|_| "Invalid installed plan")?;
        if actual != hash {
            return Err("Invalid installed plan".into());
        }
        let locks = retained(store, hash, plan.header.lineage)?;
        Ok(Self { plan, locks })
    }

    /// The lock of the plan itself, which its installed sources supply.
    pub fn lock(&self) -> Option<&PlanLock> {
        self.locks.first()
    }

    pub fn export(&self, token: &str) -> HostResult<Option<(Kind, String)>> {
        export(&self.plan, &self.locks, token)
    }
}

/// All source reservations in this lineage, newest installation first.
pub(crate) fn retained(
    store: &Store,
    hash: PlanHash,
    lineage: LineageId,
) -> HostResult<Vec<PlanLock>> {
    let mut locks = Vec::new();
    let history = store.succession_history(lineage)?;
    for id in std::iter::once(hash).chain(
        history
            .into_iter()
            .rev()
            .map(|(h, _)| h)
            .filter(|h| *h != hash),
    ) {
        let Some(files) = store.source_bundle(id)?.and_then(|source| source.files) else {
            if id == hash {
                break;
            }
            continue;
        };
        let lock = PlanLock::parse(std::str::from_utf8(&files.lock)?)
            .map_err(|_| "Invalid installed lock")?;
        if lock.lineage == crate::auth::hex(&lineage.0) {
            locks.push(lock);
        }
    }
    Ok(locks)
}

/// A collection member's implicit view slot accepts either web root.
/// Explicit addresses continue to resolve each presentation by its own name.
pub(crate) fn owns_member(
    plan: &ExecutablePlan,
    locks: &[PlanLock],
    token: &str,
) -> HostResult<bool> {
    if token == "[UI]" && plan.interface.web_presentation().is_some() {
        return Ok(true);
    }
    Ok(export(plan, locks, token)?.is_some())
}

pub(crate) fn export(
    plan: &ExecutablePlan,
    locks: &[PlanLock],
    token: &str,
) -> HostResult<Option<(Kind, String)>> {
    let mut found = None;
    names(plan, locks, |name, id, what, current| {
        if name == token {
            let candidate = (Kind::Export { export: id, what }, current.to_owned());
            if found.as_ref().is_some_and(|v| v != &candidate) {
                return Err("Ambiguous export".into());
            }
            found = Some(candidate);
        }
        Ok(())
    })?;
    Ok(found)
}

/// Both address resolution and delegation reserve the same names. Index
/// retained aliases once per installation, including declarations that a
/// particular viewer cannot use.
pub(crate) fn names(
    plan: &ExecutablePlan,
    locks: &[PlanLock],
    mut visit: impl FnMut(&str, u32, ExportKind, &str) -> HostResult<()>,
) -> HostResult<()> {
    use std::collections::BTreeMap;
    let interface = &plan.interface;
    let root = crate::http::root_view(plan);
    if let Some(id) = root {
        let what = if interface.queries.contains_key(&ExportQueryId(id.0)) {
            ExportKind::Query
        } else if interface.outputs.contains_key(&id) {
            ExportKind::Output
        } else {
            ExportKind::View
        };
        visit("[UI]", id.0, what, "[UI]")?;
    }
    for (id, target) in &interface.presentations {
        visit(target.name(), id.0, ExportKind::View, target.name())?;
    }
    // A retained alias cannot claim a presentation.
    let mut alias = |name: &str, id, what, current: &str| {
        if name.starts_with("[UI.") || name == "[UI]" && root.is_some() {
            return Ok(());
        }
        visit(name, id, what, current)
    };
    let mut index = BTreeMap::<(&str, u32), Vec<&str>>::new();
    for lock in locks {
        for (key, &id) in &lock.views.active {
            index.entry(("view", id)).or_default().push(leaf(key));
        }
        for (key, &id) in &lock.exports.active {
            if let Some((prefix, suffix)) = key.split_once(':') {
                index.entry((prefix, id)).or_default().push(leaf(suffix));
            }
        }
    }
    for (id, what, names) in interface
        .verbs
        .iter()
        .map(|(id, x)| (id.0, ExportKind::Verb, &x.name))
        .chain(interface.outputs.iter().map(|(id, x)| {
            (
                id.0,
                if x.kind() == commonfabric_core_ir::plan::OutputKind::Title {
                    ExportKind::Title
                } else {
                    ExportKind::Output
                },
                &x.name,
            )
        }))
        .chain(
            interface
                .queries
                .iter()
                .map(|(id, x)| (id.0, ExportKind::Query, &x.name)),
        )
    {
        let prefix = match what {
            ExportKind::Verb => "verb",
            ExportKind::Title | ExportKind::Output => "output",
            ExportKind::Query => "query",
            ExportKind::View => unreachable!(),
        };
        let current = String::from_utf16(&names.current.to_utf16())?;
        alias(&current, id, what, &current)?;
        for name in &names.former {
            alias(&String::from_utf16(&name.to_utf16())?, id, what, &current)?;
        }
        for name in index.get(&(prefix, id)).into_iter().flatten() {
            alias(name, id, what, &current)?;
        }
        if what != ExportKind::Verb {
            for name in index.get(&("view", id)).into_iter().flatten() {
                alias(name, id, what, &current)?;
            }
        }
    }
    if let Some(current) = locks.first() {
        for (key, &id) in &current.views.active {
            if !interface.queries.contains_key(&ExportQueryId(id))
                && !interface.outputs.contains_key(&ViewId(id))
                && !interface.presentations.contains_key(&ViewId(id))
                && interface.delegate_mount != Some(ViewId(id))
                && plan.views.contains_key(&ViewId(id))
            {
                for name in index.get(&("view", id)).into_iter().flatten() {
                    alias(name, id, ExportKind::View, leaf(key))?;
                }
            }
        }
    }
    Ok(())
}

impl Declarations {
    pub fn fields(
        &self,
        relation: RelationId,
        row: &Row,
        tokens: &[String],
    ) -> Option<(Vec<FieldId>, Vec<String>)> {
        let fields = &self.plan.relations.get(&relation)?.fields;
        let current = &self.locks.first()?.fields.get(&relation.0)?.active;
        let mut path: Vec<FieldId> = Vec::new();
        let mut names = Vec::new();
        let mut value: Option<&Value> = None;
        let mut prefix = String::new();
        for token in tokens {
            if let Some(Value::Array(items)) = value {
                let index = token.parse::<usize>().ok()?;
                if index.to_string() != *token {
                    return None;
                }
                value = Some(items.get(index)?.as_ref()?);
                names.push(token.clone());
                continue;
            }
            let id = *self.locks.iter().find_map(|lock| {
                let scope = &lock.fields.get(&relation.0)?.active;
                if let Some(parent) = path.last() {
                    let (key, _) = scope.iter().find(|(_key, id)| **id == parent.0)?;
                    scope.get(&format!("{key}.{token}"))
                } else {
                    scope.get(token)
                }
            })?;
            let (active, _) = current.iter().find(|(_, i)| **i == id)?;
            let field = FieldId(id);
            let def = fields.get(&field)?;
            if let Some(first) = path.first() {
                if def.nested_path.as_ref()?.root != *first {
                    return None;
                }
            } else if def.nested_path.is_some() {
                return None;
            }
            names.push(active.strip_prefix(&prefix)?.to_owned());
            prefix = format!("{active}.");
            value = row.fields.get(&id);
            path.push(field);
        }
        Some((path, names))
    }
}

fn leaf(key: &str) -> &str {
    if let Some(at) = key.rfind(".[UI.")
        && UiTarget::from_export(&key[at + 1..]).is_some()
    {
        return &key[at + 1..];
    }
    key.rsplit('.').next().unwrap_or(key)
}
