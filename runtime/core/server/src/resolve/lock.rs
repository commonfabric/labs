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
        let plan = decode_executable(&bytes)?;
        let mut locks = Vec::new();
        let history = store.succession_history(plan.header.lineage)?;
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
            if lock.lineage == crate::auth::hex(&plan.header.lineage.0) {
                locks.push(lock);
            }
        }
        Ok(Self { plan, locks })
    }

    pub fn export(&self, token: &str) -> Option<(Kind, String)> {
        export(&self.plan, &self.locks, token)
    }
}

pub(super) fn export(
    plan: &ExecutablePlan,
    locks: &[PlanLock],
    token: &str,
) -> Option<(Kind, String)> {
    let interface = &plan.interface;
    let name = Text::from(token);
    let mut found = None;
    let mut select = |id, what, current: String| {
        let candidate = (Kind::Export { export: id, what }, current);
        if found.as_ref().is_some_and(|v| v != &candidate) {
            return None;
        }
        found = Some(candidate);
        Some(())
    };
    // A target has one canonical name. Retained data aliases cannot claim it.
    if token.starts_with("[UI.") {
        let (&id, _) = interface
            .presentations
            .iter()
            .find(|(_, t)| t.name() == token)?;
        return Some((
            Kind::Export {
                export: id.0,
                what: ExportKind::View,
            },
            token.into(),
        ));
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
            ExportKind::Verb => "verb:",
            ExportKind::Title | ExportKind::Output => "output:",
            ExportKind::Query => "query:",
            ExportKind::View => unreachable!(),
        };
        let alias = locks.iter().any(|lock| {
            if matches!(
                what,
                ExportKind::Title | ExportKind::Output | ExportKind::Query
            ) && lock
                .views
                .active
                .iter()
                .any(|(k, &i)| i == id && leaf(k) == token)
            {
                return true;
            }
            lock.exports.active.iter().any(|(key, &number)| {
                number == id && key.strip_prefix(prefix).is_some_and(|s| leaf(s) == token)
            })
        });
        if names.current == name || names.former.contains(&name) || alias {
            select(
                id,
                what,
                String::from_utf16(&names.current.to_utf16()).ok()?,
            )?;
        }
    }
    if let Some(current) = locks.first() {
        for (key, &id) in &current.views.active {
            if !interface.queries.contains_key(&ExportQueryId(id))
                && !interface.outputs.contains_key(&ViewId(id))
                && !interface.presentations.contains_key(&ViewId(id))
                && plan.views.contains_key(&ViewId(id))
                && locks.iter().any(|l| {
                    l.views
                        .active
                        .iter()
                        .any(|(k, &i)| i == id && leaf(k) == token)
                })
            {
                select(id, ExportKind::View, leaf(key).into())?;
            }
        }
    }
    found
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
