//! Binds each installed lineage to its durable owner before seeding state.

use super::*;
use serde::Serialize;

#[derive(Serialize, Deserialize, PartialEq)]
struct Installation {
    owner: [u8; 32],
    bindings: BTreeSet<[u32; 3]>,
    identities: Vec<IdentitySeed>,
    inline: Vec<InlineIdentity>,
    relations: BTreeMap<u32, (u8, Option<u32>, Option<u32>)>,
}

impl BrowserBindings {
    pub(super) fn preflight(&mut self, store: &Store) -> HostResult<()> {
        let existing = store.reader()?.read(|s| Ok(s.relations()))?;
        let mut pending = BTreeMap::new();
        for asset in self.assets.entries.values() {
            let plan = asset.installed.verified().executable();
            let lineage = plan.header.lineage;
            let previous = store
                .installation(lineage)?
                .map(|bytes| serde_json::from_slice::<Installation>(&bytes))
                .transpose()?;
            let mut owner = [0; 32];
            if previous.is_some() || existing.iter().any(|r| r.lineage == lineage) {
                store.check_layout(plan)?;
                if let Some(prior) = &previous {
                    owner = prior.owner;
                } else {
                    // An unregistered database may have singleton IDs minted
                    // under the sole retained executable. Adopt that owner once.
                    let mut old = store
                        .retained_plans()?
                        .into_iter()
                        .filter(|p| p.header.lineage == lineage);
                    let prior = old.next().ok_or("Missing installed plan")?;
                    if old.next().is_some() || shape(&prior) != shape(plan) {
                        return Err("Ambiguous or incompatible prior installation".into());
                    }
                    owner = executable_hash(&prior)?.0;
                }
            } else {
                getrandom::fill(&mut owner)?;
            }
            let current = Installation {
                owner,
                bindings: self
                    .seed
                    .inputs
                    .iter()
                    .copied()
                    .filter(|[i, _, _]| plan.inputs.contains_key(&InputId(*i)))
                    .collect(),
                identities: self
                    .seed
                    .identities
                    .iter()
                    .filter(|s| plan.relations.contains_key(&RelationId(s.selection[0])))
                    .cloned()
                    .collect(),
                inline: self.seed.inline.clone(),
                relations: shape(plan),
            };
            for &[_, relation, field] in &current.bindings {
                if !plan
                    .relations
                    .get(&RelationId(relation))
                    .is_some_and(|r| r.fields.contains_key(&FieldId(field)))
                {
                    return Err("Invalid state binding".into());
                }
            }
            if previous.as_ref().is_some_and(|old| old != &current) {
                return Err("Incompatible installed state bindings".into());
            }
            if pending
                .insert(lineage, (owner, serde_json::to_vec(&current)?))
                .is_some()
            {
                return Err("Conflicting instance lineages".into());
            }
        }
        if existing.iter().any(|r| !pending.contains_key(&r.lineage)) {
            return Err("Missing installed lineage".into());
        }
        self.installations = pending;
        Ok(())
    }
}

fn shape(plan: &ExecutablePlan) -> BTreeMap<u32, (u8, Option<u32>, Option<u32>)> {
    plan.relations
        .iter()
        .map(|(id, r)| {
            let subject = match r.kind {
                RowKind::Record => None,
                RowKind::Statement { subject } => Some(subject.0),
            };
            (id.0, (r.scope as u8, subject, r.owner_column.map(|f| f.0)))
        })
        .collect()
}
