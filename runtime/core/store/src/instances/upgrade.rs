//! Visits durable inputs on either side of a lineage change.

use super::*;
use commonfabric_core_ir::plan::{ExecutablePlan, RefKind, TypeDef};
use std::collections::BTreeSet;

/// Both ends move when an instance binds another in its own lineage.
pub struct RetainedBinding {
    pub child: Instance,
    pub provider: Id,
    pub input: InputId,
    pub binding: Binding,
    pub child_linked: bool,
    pub consumer_moves: bool,
    pub provider_moves: bool,
}

fn moving_instances(db: &Database, lineage: LineageId) -> Result<BTreeSet<Id>> {
    Ok(db.query(
        "SELECT id FROM instances WHERE lineage=? AND id NOT IN (SELECT id FROM linked_instances)",
        [lineage.0],
        |r| Ok(Id::from_bytes(r.get(0)?)),
    )?.into_iter().collect())
}

impl Snapshot<'_> {
    /// Reads the endpoint and its pin in the same physical store.
    pub fn binding_endpoint(&self, id: Id) -> Result<Option<(Instance, bool)>> {
        let Some(instance) = self.instance(id)? else {
            return Ok(None);
        };
        let linked = !self
            .db()
            .query(
                "SELECT 1 FROM linked_instances WHERE id=?",
                [id.as_bytes()],
                |_| Ok(()),
            )?
            .is_empty();
        Ok(Some((instance, linked)))
    }

    /// Returns no verdict when a row-owned instance lacks creation evidence.
    pub fn row_owned_at(&self, id: Id, base: u64) -> Result<Option<bool>> {
        Ok(self
            .db()
            .query(
                "SELECT created_batch FROM instances WHERE id=? AND owner IS NOT NULL",
                [id.as_bytes()],
                |row| row.get::<_, Option<u64>>(0),
            )?
            .pop()
            .map_or(Some(false), |batch| batch.map(|b| b <= base)))
    }

    /// Linked instances stay pinned when their origin lineage moves.
    pub fn moving_instances(&self, lineage: LineageId) -> Result<BTreeSet<Id>> {
        moving_instances(self.db(), lineage)
    }

    /// Checks authenticated endpoints before testing their successor contracts.
    pub fn retained_bindings_fit(
        &self,
        lineage: LineageId,
        accepts: impl FnMut(RetainedBinding) -> Result<bool>,
    ) -> Result<bool> {
        self.generation_bindings_fit(&self.moving_instances(lineage)?, accepts)
    }

    /// Restores overwritten inputs before selecting edges by provider.
    pub fn branch_bindings_fit(
        &self,
        lineage: LineageId,
        prior: impl Fn(Id, InputId) -> Option<u64>,
        accepts: impl FnMut(RetainedBinding) -> Result<bool>,
    ) -> Result<bool> {
        let restore = |child, input, binding: &mut Binding| {
            if !matches!(binding.source, Source::Value(_))
                && let Some(batch) = prior(child, input)
            {
                let Some(previous) = self.binding_change(batch, child, input)? else {
                    return Ok(false);
                };
                *binding = previous;
            }
            Ok(true)
        };
        visit(
            self.db(),
            &self.moving_instances(lineage)?,
            Some(&restore),
            accepts,
        )
    }

    /// Checks this store against endpoints from all active generations.
    pub fn generation_bindings_fit(
        &self,
        moving: &BTreeSet<Id>,
        accepts: impl FnMut(RetainedBinding) -> Result<bool>,
    ) -> Result<bool> {
        visit(self.db(), moving, None, accepts)
    }
}

type Restore<'a> = dyn Fn(Id, InputId, &mut Binding) -> Result<bool> + 'a;

fn visit(
    db: &Database,
    moving: &BTreeSet<Id>,
    restore: Option<&Restore<'_>>,
    mut accepts: impl FnMut(RetainedBinding) -> Result<bool>,
) -> Result<bool> {
    if moving.is_empty() {
        return Ok(true);
    }
    let mut fits = true;
    // The provider address is inside the serialized source, including for
    // linked consumers whose own plan stays pinned.
    let sql = "SELECT i.id,i.plan,i.owner,i.lineage,b.input,b.payload,
                      EXISTS (SELECT 1 FROM linked_instances l WHERE l.id=i.id)
               FROM bindings b JOIN instances i ON b.instance=i.id";
    db.scan(sql, [], |row| {
        let child = Instance {
            id: Id::from_bytes(row.get(0)?),
            plan: PlanHash(row.get(1)?),
            owner: row.get::<_, Option<[u8; 32]>>(2)?.map(Id::from_bytes),
            lineage: LineageId(row.get(3)?),
        };
        let input = InputId(row.get(4)?);
        let consumer_moves = moving.contains(&child.id);
        let Ok(mut binding) = decode::<Binding>(&row.get::<_, Vec<u8>>(5)?) else {
            fits = false;
            return Ok(false);
        };
        if let Some(restore) = restore
            && !restore(child.id, input, &mut binding)?
        {
            fits = false;
            return Ok(false);
        }
        let target = match &binding.source {
            Source::Value(_) => return Ok(true),
            Source::Reference(link) => link.instance,
            Source::Query {
                target_instance, ..
            } => *target_instance,
            Source::Instance(t) => t.instance,
            Source::Verb(v) => v.target.instance,
        };
        let provider = Id::from_bytes(target);
        let provider_moves = moving.contains(&provider);
        if !consumer_moves && !provider_moves {
            return Ok(true);
        }
        fits = match handles::authenticate(db, child, input, &binding) {
            Ok(()) => accepts(RetainedBinding {
                child,
                provider,
                input,
                binding,
                child_linked: row.get(6)?,
                consumer_moves,
                provider_moves,
            })?,
            Err(Error::Format(_)) => false,
            Err(e) => return Err(e),
        };
        Ok(fits)
    })?;
    Ok(fits)
}

impl Writer<'_> {
    /// Advances authenticated addresses, their one-shot capture records and
    /// the instances themselves in the plan publication transaction.
    pub fn advance_instances(&self, plan: &ExecutablePlan, hash: PlanHash) -> Result<()> {
        self.write_op(|db| {
            if db
                .query(
                    "SELECT 1 FROM sqlite_schema WHERE name='instances'",
                    [],
                    |_| Ok(()),
                )?
                .is_empty()
            {
                return Ok(());
            }
            let lineage = plan.header.lineage;
            let mut changes = Vec::new();
            let moving = moving_instances(db, lineage)?;
            let valid = visit(db, &moving, None, |mut edge| {
                let target = match &mut edge.binding.source {
                    Source::Instance(t) => t,
                    Source::Verb(v) => &mut v.target,
                    _ => return Ok(true),
                };
                if edge.consumer_moves {
                    target.consumer = hash.0;
                    // Signature and collection type numbers are local to the consumer.
                    let Some(slot) = plan.inputs.get(&edge.input) else {
                        return Ok(false);
                    };
                    target.interface = match plan.types.get(slot.ty.0 as usize) {
                        Some(TypeDef::Reference {
                            kind: RefKind::Instance { interface },
                        }) => interface.0,
                        Some(TypeDef::Reference {
                            kind: RefKind::Verb { signature },
                        }) => signature.0,
                        Some(TypeDef::Reference {
                            kind: RefKind::Collection { row_type },
                        }) => row_type.0,
                        _ => return Ok(false),
                    };
                }
                if edge.provider_moves {
                    target.provider = hash.0;
                }
                changes.push(edge);
                Ok(true)
            })?;
            if !valid {
                return Err(Error::Format("Invalid retained binding"));
            }
            for edge in changes {
                let id = edge.child.id.as_bytes();
                if let Source::Verb(v) = &edge.binding.source {
                    db.execute(
                        "UPDATE captured_verbs SET payload=? WHERE handle=? AND child=?",
                        params![encode(v)?, v.handle, id],
                    )?;
                }
                db.execute(
                    "UPDATE bindings SET payload=? WHERE instance=? AND input=?",
                    params![encode(&edge.binding)?, id, edge.input.0],
                )?;
            }
            db.execute(
                "UPDATE instances SET plan=? WHERE lineage=? AND plan<>?
                 AND id NOT IN (SELECT id FROM linked_instances)",
                params![hash.0, lineage.0, hash.0],
            )?;
            Ok(())
        })
    }
}
