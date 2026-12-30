//! Visits durable inputs on either side of a lineage change.

use super::*;
use commonfabric_core_ir::plan::{ExecutablePlan, RefKind, TypeDef};
use std::collections::{BTreeMap, BTreeSet};

/// The plan that an instance leaves when its lineage gets a new version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Leaves {
    /// The plan of the pattern that the lineage installs.
    Installed,
    /// The plan of a pattern whose instances another pattern creates.
    Created(PlanHash),
}

/// The instances that one upgrade moves.
pub type Moving = BTreeMap<Id, Leaves>;

/// A created pattern's next version, for the instances that run `from`.
pub struct Successor<'a> {
    pub from: PlanHash,
    pub plan: &'a ExecutablePlan,
    pub hash: PlanHash,
}

/// Both ends move when an instance binds another in its own lineage.
pub struct RetainedBinding {
    pub child: Instance,
    pub provider: Id,
    pub input: InputId,
    pub binding: Binding,
    pub child_linked: bool,
    pub consumer_moves: Option<Leaves>,
    pub provider_moves: Option<Leaves>,
}

/// A created instance moves only when `created` names the plan that it runs.
/// Its pattern can be gone from the source, and then no plan succeeds it.
fn moving_instances(
    db: &Database,
    lineage: LineageId,
    created: &BTreeSet<PlanHash>,
) -> Result<Moving> {
    let instances = db.query(
        "SELECT id,plan,id IN (SELECT id FROM linked_instances) FROM instances WHERE lineage=?",
        [lineage.0],
        |r| {
            Ok((
                Id::from_bytes(r.get(0)?),
                PlanHash(r.get(1)?),
                r.get::<_, bool>(2)?,
            ))
        },
    )?;
    Ok(instances
        .into_iter()
        .filter_map(|(id, plan, linked)| {
            if !linked {
                return Some((id, Leaves::Installed));
            }
            created
                .contains(&plan)
                .then_some((id, Leaves::Created(plan)))
        })
        .collect())
}

// Authenticate while the one-shot capture still exists. Only the contract
// survives deletion. The historical record cannot authorize a verb call.
pub(super) fn retire(db: &Database, id: Id, batch: u64) -> Result<()> {
    let mut inputs = Vec::new();
    db.scan(
        "SELECT i.plan,i.owner,i.lineage,b.input,b.payload,i.created_batch
             FROM instances i JOIN bindings b ON b.instance=i.id WHERE i.id=?",
        [id.as_bytes()],
        |row| {
            let child = Instance {
                id,
                plan: PlanHash(row.get(0)?),
                owner: Some(Id::from_bytes(row.get(1)?)),
                lineage: LineageId(row.get(2)?),
            };
            let input = InputId(row.get(3)?);
            let mut binding: Binding = decode(&row.get::<_, Vec<u8>>(4)?)?;
            if matches!(binding.source, Source::Value(_)) {
                return Ok(true);
            }
            let authenticated = match handles::authenticate(db, child, input, &binding, row.get(5)?)
            {
                Ok(()) => true,
                Err(Error::Format(_)) => false,
                Err(e) => return Err(e),
            };
            if let Source::Verb(v) = &mut binding.source {
                v.session.clear();
                v.principal.clear();
            }
            inputs.push((input.0, binding, authenticated));
            Ok(true)
        },
    )?;
    db.execute(
        "INSERT INTO retired_instances
        SELECT ?,id,created_batch,plan,owner,lineage,
               EXISTS(SELECT 1 FROM linked_instances WHERE id=i.id),?
        FROM instances i WHERE id=? AND (created_batch IS NULL OR created_batch<?)",
        params![batch, encode(&inputs)?, id.as_bytes(), batch],
    )?;
    Ok(())
}

pub(super) fn retired_endpoint(
    db: &Database,
    id: Id,
    base: u64,
) -> Result<Option<(Instance, bool)>> {
    Ok(db
        .query(
            "SELECT plan,owner,lineage,linked FROM retired_instances
             WHERE removed_batch>?1 AND created_batch<=?1 AND id=?2",
            params![base, id.as_bytes()],
            |row| {
                Ok((
                    Instance {
                        id,
                        plan: PlanHash(row.get(0)?),
                        owner: Some(Id::from_bytes(row.get(1)?)),
                        lineage: LineageId(row.get(2)?),
                    },
                    row.get(3)?,
                ))
            },
        )?
        .pop())
}

fn tracks_instances(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE name='instances'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

impl Snapshot<'_> {
    /// A worker that only keeps source can run without the composition tables.
    pub fn tracks_instances(&self) -> Result<bool> {
        tracks_instances(self.db())
    }

    /// Resolves the endpoint and pin from the lifetime containing the fork.
    pub fn retired_endpoint(&self, id: Id, base: u64) -> Result<Option<(Instance, bool)>> {
        retired_endpoint(self.db(), id, base)
    }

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

    /// The save that supplied the current plan of a created instance.
    /// This position outlives the branch history in `moved_instances`.
    pub fn last_move(&self, id: Id) -> Result<Option<u64>> {
        Ok(self
            .db()
            .query(
                "SELECT moved_batch FROM linked_instances WHERE id=? AND moved_batch IS NOT NULL",
                [id.as_bytes()],
                |row| row.get(0),
            )?
            .pop())
    }

    /// The plan that a created instance ran at a batch, if a save has moved the
    /// instance since then.
    pub fn plan_before_move(&self, id: Id, base: u64) -> Result<Option<PlanHash>> {
        let plans = self.db().query(
            "SELECT plan FROM moved_instances WHERE id=? AND moved_batch>?
             ORDER BY moved_batch LIMIT 1",
            params![id.as_bytes(), base],
            |row| Ok(PlanHash(row.get(0)?)),
        )?;
        Ok(plans.into_iter().next())
    }

    /// Returns no verdict when a row-owned instance lacks creation evidence.
    pub fn row_owned_at(&self, id: Id, base: u64) -> Result<Option<bool>> {
        Ok(self
            .db()
            .query(
                "SELECT created_batch FROM instances WHERE id=?1 AND owner IS NOT NULL
                 UNION ALL SELECT created_batch FROM retired_instances WHERE id=?1
                 AND removed_batch>?2 AND (created_batch IS NULL OR created_batch<=?2)",
                params![id.as_bytes(), base],
                |row| row.get::<_, Option<u64>>(0),
            )?
            .pop()
            .map_or(Some(false), |batch| batch.map(|b| b <= base)))
    }

    /// Finds what an upgrade of the lineage moves. A created instance stays
    /// on its plan unless `created` names that plan.
    pub fn moving_instances(
        &self,
        lineage: LineageId,
        created: &BTreeSet<PlanHash>,
    ) -> Result<Moving> {
        moving_instances(self.db(), lineage, created)
    }

    /// The plans that the created instances of a lineage run.
    pub fn created_plans(&self, lineage: LineageId) -> Result<BTreeSet<PlanHash>> {
        Ok(self
            .db()
            .query(
                "SELECT DISTINCT plan FROM instances
                 WHERE lineage=? AND id IN (SELECT id FROM linked_instances)",
                [lineage.0],
                |r| Ok(PlanHash(r.get(0)?)),
            )?
            .into_iter()
            .collect())
    }

    /// Checks authenticated endpoints before testing their successor contracts.
    pub fn retained_bindings_fit(
        &self,
        lineage: LineageId,
        created: &BTreeSet<PlanHash>,
        accepts: impl FnMut(RetainedBinding) -> Result<bool>,
    ) -> Result<bool> {
        self.generation_bindings_fit(&self.moving_instances(lineage, created)?, accepts)
    }

    /// Restores overwritten inputs before selecting edges by provider.
    pub fn branch_bindings_fit(
        &self,
        lineage: LineageId,
        base: u64,
        prior: impl Fn(Id, InputId) -> Option<u64>,
        mut accepts: impl FnMut(RetainedBinding) -> Result<bool>,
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
        let floor = crate::log::history_floor(self)?
            .max(crate::log::meta(self.db(), "instance_history_floor")?);
        if !(floor..=self.image_positions()?.batch).contains(&base) {
            return Err(Error::Format(
                "Branch base outside retained instance history",
            ));
        }
        let moving = self.db().query(
            "SELECT id FROM instances WHERE lineage=?2 AND (created_batch IS NULL OR created_batch<=?1)
             AND id NOT IN (SELECT id FROM linked_instances)
             UNION ALL SELECT id FROM retired_instances WHERE removed_batch>?1
             AND (created_batch IS NULL OR created_batch<=?1) AND lineage=?2 AND NOT linked",
            params![base, lineage.0],
            |row| Ok((Id::from_bytes(row.get(0)?), Leaves::Installed)),
        )?.into_iter().collect::<Moving>();
        if moving.is_empty() {
            return Ok(true);
        }
        if !visit(self.db(), &moving, Some((base, &restore)), &mut accepts)? {
            return Ok(false);
        }
        let mut fits = true;
        self.db().scan(
            "SELECT id,plan,owner,lineage,linked,inputs FROM retired_instances
             WHERE removed_batch>?1 AND (created_batch IS NULL OR created_batch<=?1)",
            [base],
            |row| {
                let child = Instance {
                    id: Id::from_bytes(row.get(0)?),
                    plan: PlanHash(row.get(1)?),
                    owner: Some(Id::from_bytes(row.get(2)?)),
                    lineage: LineageId(row.get(3)?),
                };
                let inputs: Vec<(u32, Binding, bool)> = decode(&row.get::<_, Vec<u8>>(5)?)?;
                for (input, binding, authenticated) in inputs {
                    if let Some(edge) =
                        retained(&moving, child, InputId(input), binding, row.get(4)?)
                    {
                        fits = authenticated && accepts(edge)?;
                        if !fits {
                            break;
                        }
                    }
                }
                Ok(fits)
            },
        )?;
        Ok(fits)
    }

    /// Checks this store against endpoints from all active generations.
    pub fn generation_bindings_fit(
        &self,
        moving: &Moving,
        accepts: impl FnMut(RetainedBinding) -> Result<bool>,
    ) -> Result<bool> {
        visit(self.db(), moving, None, accepts)
    }
}

type Restore<'a> = dyn Fn(Id, InputId, &mut Binding) -> Result<bool> + 'a;

fn visit(
    db: &Database,
    moving: &Moving,
    branch: Option<(u64, &Restore<'_>)>,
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
               FROM bindings b JOIN instances i ON b.instance=i.id
               WHERE ?1 IS NULL OR i.created_batch IS NULL OR i.created_batch<=?1";
    let base = branch.map(|(base, _)| base);
    db.scan(sql, [base], |row| {
        let child = Instance {
            id: Id::from_bytes(row.get(0)?),
            plan: PlanHash(row.get(1)?),
            owner: row.get::<_, Option<[u8; 32]>>(2)?.map(Id::from_bytes),
            lineage: LineageId(row.get(3)?),
        };
        let input = InputId(row.get(4)?);
        let Ok(mut binding) = decode::<Binding>(&row.get::<_, Vec<u8>>(5)?) else {
            fits = false;
            return Ok(false);
        };
        if let Some((_, restore)) = branch
            && !restore(child.id, input, &mut binding)?
        {
            return Ok(true);
        }
        let Some(edge) = retained(moving, child, input, binding, row.get(6)?) else {
            return Ok(true);
        };
        fits = match handles::authenticate(db, child, input, &edge.binding, base) {
            Ok(()) => accepts(edge)?,
            Err(Error::Format(_)) => false,
            Err(e) => return Err(e),
        };
        Ok(fits)
    })?;
    Ok(fits)
}

fn retained(
    moving: &Moving,
    child: Instance,
    input: InputId,
    binding: Binding,
    child_linked: bool,
) -> Option<RetainedBinding> {
    let provider = Id::from_bytes(match &binding.source {
        Source::Value(_) => return None,
        Source::Reference(link) => link.instance,
        Source::Query {
            target_instance, ..
        } => *target_instance,
        Source::Instance(t) => t.instance,
        Source::Verb(v) => v.target.instance,
    });
    let consumer_moves = moving.get(&child.id).copied();
    let provider_moves = moving.get(&provider).copied();
    (consumer_moves.is_some() || provider_moves.is_some()).then_some(RetainedBinding {
        child,
        provider,
        input,
        binding,
        child_linked,
        consumer_moves,
        provider_moves,
    })
}

/// The number of the type of a handle input, which is local to the plan.
fn handle_type(plan: &ExecutablePlan, input: InputId) -> Option<u32> {
    let slot = plan.inputs.get(&input)?;
    let ty = match plan.types.get(slot.ty.0 as usize)? {
        TypeDef::Optional { value } => *value,
        _ => slot.ty,
    };
    let TypeDef::Reference { kind } = plan.types.get(ty.0 as usize)? else {
        return None;
    };
    match kind {
        RefKind::Instance { interface } => Some(interface.0),
        RefKind::Verb { signature } => Some(signature.0),
        RefKind::Collection { row_type } => Some(row_type.0),
        _ => None,
    }
}

impl Writer<'_> {
    /// Advances authenticated addresses, their one-shot capture records and
    /// the instances themselves in the plan publication transaction. Created
    /// instances move to the successor of the plan that they run.
    /// The caller has checked the bindings of every instance that is not removed.
    pub fn advance_instances(
        &self,
        plan: &ExecutablePlan,
        hash: PlanHash,
        created: &[Successor<'_>],
    ) -> Result<()> {
        // Writes under this executable can skip the postings of another.
        self.reset_text(plan.header.lineage, |site| Ok(!site.starts_with(&hash.0)))?;
        self.write_op(|db| {
            if !tracks_instances(db)? {
                return Ok(());
            }
            let lineage = plan.header.lineage;
            let mut changes = Vec::new();
            let left = created.iter().map(|next| next.from).collect();
            let moving = moving_instances(db, lineage, &left)?;
            let next = |leaves: Leaves| match leaves {
                Leaves::Installed => Some((plan, hash)),
                Leaves::Created(from) => created
                    .iter()
                    .find(|next| next.from == from)
                    .map(|next| (next.plan, next.hash)),
            };
            let valid = visit(db, &moving, None, |mut edge| {
                let target = match &mut edge.binding.source {
                    Source::Instance(t) => t,
                    Source::Verb(v) => &mut v.target,
                    _ => return Ok(true),
                };
                if let Some((plan, hash)) = edge.consumer_moves.and_then(next) {
                    target.consumer = hash.0;
                    // Signature and collection type numbers are local to the consumer.
                    // After either endpoint is removed the consumer can drop
                    // the input. A branch can still show both instances, so
                    // keep the number of the last plan that had the input.
                    if let Some(number) = handle_type(plan, edge.input) {
                        target.interface = number;
                    }
                }
                if let Some((_, hash)) = edge.provider_moves.and_then(next) {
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
            for next in created {
                let batch = self.instance_batch()?;
                db.execute(
                    "INSERT INTO moved_instances SELECT ?,id,plan FROM instances
                     WHERE lineage=? AND plan=? AND id IN (SELECT id FROM linked_instances)",
                    params![batch, lineage.0, next.from.0],
                )?;
                db.execute(
                    "UPDATE linked_instances SET moved_batch=?1 WHERE id IN
                     (SELECT id FROM moved_instances WHERE moved_batch=?1 AND plan=?2)",
                    params![batch, next.from.0],
                )?;
                db.execute(
                    "UPDATE instances SET plan=? WHERE lineage=? AND plan=?
                     AND id IN (SELECT id FROM linked_instances)",
                    params![next.hash.0, lineage.0, next.from.0],
                )?;
            }
            Ok(())
        })
    }
}
