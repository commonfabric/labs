//! Private writer turns between sequencer batches. Each step and its replay
//! cursor commit with the data, so a snapshot may stop anywhere in a scan.

use super::*;
use crate::log::meta;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(crate) enum Step {
    Begin(
        #[serde(with = "serde_bytes")] Vec<u8>,
        BTreeMap<u32, Vec<u32>>,
    ),
    Page([u8; 32], u32, u32, Vec<([u8; 32], Option<Row>)>),
    LabeledPage([u8; 32], u32, u32, Vec<([u8; 32], Option<Row>)>, Dictionary),
    Reclaim([u8; 32], u32),
    Fork(u64, u64),
    Branch(
        u64,
        u64,
        #[serde(with = "serde_bytes")] Vec<u8>,
        Vec<serde_bytes::ByteBuf>,
    ),
    ReservedBranch(
        u64,
        u64,
        #[serde(with = "serde_bytes")] Vec<u8>,
        Vec<serde_bytes::ByteBuf>,
        u64,
    ),
    // The encoded entry contains the hashes for both arguments and rows.
    ReferencedBranch(u64, u64, #[serde(with = "serde_bytes")] Vec<u8>, u64),
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Dictionary {
    prior: [i64; 2],
    atoms: Vec<(u32, serde_bytes::ByteBuf)>,
    classes: Vec<(u32, serde_bytes::ByteBuf)>,
}

impl Dictionary {
    pub(super) fn append(
        w: &Writer<'_>,
        additions: &[(u32, commonfabric_core_kernel::FactoredLabel)],
    ) -> Result<Self> {
        let db = w.db();
        let head = |table| -> Result<i64> {
            Ok(db.query(
                &format!("SELECT coalesce(max(id),-1) FROM {table}"),
                [],
                |r| r.get(0),
            )?[0])
        };
        let atoms = head("label_atoms")?;
        let classes = head("label_dict")?;
        if additions.is_empty() {
            return Ok(Self {
                prior: [atoms, classes],
                atoms: vec![],
                classes: vec![],
            });
        }
        let invalid = |_| Error::Format("Invalid migration label");
        let labels = crate::labels::LabelStore::load_db(&db.read_only()).map_err(invalid)?;
        let mut tx = labels.batch_writer(w).map_err(invalid)?;
        for (expected, shape) in additions {
            if tx.intern_class_shape(shape).map_err(invalid)? != *expected {
                return Err(Error::Format("Migration label ID changed"));
            }
        }
        let suffix = |table, after: i64| {
            db.query(
                &format!("SELECT * FROM {table} WHERE id>? ORDER BY id"),
                [after],
                |r| {
                    Ok((
                        r.get(0)?,
                        serde_bytes::ByteBuf::from(r.get::<_, Vec<u8>>(1)?),
                    ))
                },
            )
        };
        Ok(Self {
            prior: [atoms, classes],
            atoms: suffix("label_atoms", atoms)?,
            classes: suffix("label_dict", classes)?,
        })
    }

    fn apply(&self, db: &Database) -> Result<()> {
        for (table, entries) in [("label_atoms", &self.atoms), ("label_dict", &self.classes)] {
            for (id, bytes) in entries {
                // An earlier step can have brought it. A number never changes
                // its meaning.
                let stored = db.query(&format!("SELECT * FROM {table} WHERE id=?"), [id], |r| {
                    r.get::<_, Vec<u8>>(1)
                })?;
                if stored
                    .first()
                    .is_some_and(|stored| stored == bytes.as_ref())
                {
                    continue;
                }
                db.execute(
                    &format!("INSERT INTO {table} VALUES (?,?)"),
                    params![id, bytes.as_ref()],
                )?;
            }
        }
        Ok(())
    }
}

pub(crate) fn advance_ingress(db: &Database, bound: u64) -> Result<()> {
    if meta(db, "ingress_bound")? < bound {
        db.execute(
            "INSERT OR REPLACE INTO meta VALUES ('ingress_bound', ?)",
            [bound.to_le_bytes()],
        )?;
    }
    Ok(())
}

fn prefix(generation: u64, batch: u64) -> String {
    format!("step/{generation:016x}/{batch:016x}/")
}

impl Step {
    pub(crate) fn record(&self, db: &Database) -> Result<()> {
        let prefix = prefix(meta(db, "generation")?, meta(db, "batch")?);
        let last = db
            .query(
                "SELECT k FROM meta WHERE k>=? AND k<? ORDER BY k DESC LIMIT 1",
                params![prefix, format!("{prefix}g")],
                |r| r.get::<_, String>(0),
            )?
            .pop();
        let ordinal = match last {
            None => 0,
            Some(k) => u64::from_str_radix(&k[prefix.len()..], 16)
                .ok()
                .and_then(|n| n.checked_add(1))
                .ok_or(Error::Format("Invalid step number"))?,
        };
        db.execute(
            "INSERT INTO meta VALUES(?,?)",
            params![format!("{prefix}{ordinal:016x}"), to_bytes(self)?],
        )?;
        Ok(())
    }

    fn apply(&self, w: &Writer<'_>, source: &Snapshot<'_>) -> Result<()> {
        match self {
            Self::Begin(plan, work) => {
                let candidate = commonfabric_core_ir::plan::decode_executable(plan)?;
                ReleaseMigration::prepare(
                    w,
                    &candidate,
                    work.iter()
                        .map(|(&id, inputs)| {
                            (
                                RelationId(id),
                                inputs.iter().copied().map(RelationId).collect(),
                            )
                        })
                        .collect(),
                )?;
            }
            Self::Page(lineage, relation, layout, changes)
            | Self::LabeledPage(lineage, relation, layout, changes, _) => {
                if let Self::LabeledPage(.., dictionary) = self {
                    dictionary.apply(w.db())?;
                }
                let key = RelationKey {
                    lineage: LineageId(*lineage),
                    relation: RelationId(*relation),
                };
                release::apply_page(w, key, *layout, changes)?;
            }
            Self::Reclaim(lineage, limit) => {
                release::reclaim_page(w, LineageId(*lineage), *limit)?;
            }
            Self::Fork(id, base) => w.fork_branch(*id, *base)?,
            Self::ReferencedBranch(id, sequence, entry, bound) => {
                crate::history::replay_branch_inputs(w, source, entry, None)?;
                advance_ingress(w.db(), *bound)?;
                w.append_branch(*id, *sequence, entry)?;
            }
            Self::Branch(id, sequence, entry, blobs)
            | Self::ReservedBranch(id, sequence, entry, blobs, _) => {
                let ingress = crate::history::replay_branch_inputs(w, source, entry, Some(blobs))?;
                let bound = if let Self::ReservedBranch(.., bound) = self {
                    *bound
                } else {
                    ingress
                };
                advance_ingress(w.db(), bound)?;
                w.append_branch(*id, *sequence, entry)?;
            }
        }
        Ok(())
    }
}

// The first retained batch still needs the steps after its predecessor.
// Retire only one page per maintenance commit, even after a large rewrite.
pub(super) fn retire(db: &Database, floor: u64) -> Result<bool> {
    let before = prefix(meta(db, "generation")?, floor.saturating_sub(1));
    let Some((key, bytes)) = db
        .query(
            "SELECT k,v FROM meta WHERE k>='step/' AND k<? ORDER BY k LIMIT 1",
            [before],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?
        .pop()
    else {
        return Ok(false);
    };
    if let Step::ReferencedBranch(_, _, entry, _) = from_bytes(&bytes)? {
        for hash in crate::history::step_blobs(&entry)? {
            retire_blob(db, &hash)?;
        }
    }
    db.execute("DELETE FROM meta WHERE k=?", [key])?;
    Ok(true)
}

pub(crate) fn replay(
    store: &mut Store,
    source: &Snapshot<'_>,
    generation: u64,
    batch: u64,
) -> Result<()> {
    let prefix = prefix(generation, batch);
    let mut after = prefix.clone();
    let mut ordinal = 0u64;
    while let Some((key, bytes)) = source
        .db()
        .query(
            "SELECT k,v FROM meta WHERE k>? AND k<? ORDER BY k LIMIT 1",
            params![after, format!("{prefix}g")],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?
        .pop()
    {
        if key != format!("{prefix}{ordinal:016x}") {
            return Err(Error::Format("Missing replay step"));
        }
        ordinal += 1;
        if let Some(prior) = store
            .db()
            .query("SELECT v FROM meta WHERE k=?", [&key], |r| {
                r.get::<_, Vec<u8>>(0)
            })?
            .pop()
        {
            if prior != bytes {
                return Err(Error::Format("Conflicting replay step"));
            }
        } else {
            let step: Step = from_bytes(&bytes)?;
            // Interleaved writers can reserve classes between a snapshot
            // and this page. Restore the append-only prefix before its delta.
            // An entry of a branch names its classes without their shapes, and
            // the space can have got them outside of any batch.
            use crate::space::replay::{label_heads, label_suffix};
            let end = match &step {
                Step::LabeledPage(.., dictionary) => Some(dictionary.prior),
                Step::ReferencedBranch(..) | Step::Branch(..) | Step::ReservedBranch(..) => {
                    Some(label_heads(source.db())?)
                }
                _ => None,
            };
            let prefix = end
                .map(|end| label_suffix(source, store, end))
                .transpose()?;
            store.write_batch(|w| {
                if let Some(prefix) = prefix {
                    prefix(w)?;
                }
                step.apply(w, source)?;
                w.db()
                    .execute("INSERT INTO meta VALUES (?,?)", params![key, bytes])?;
                Ok(())
            })?;
        }
        after = key;
    }
    Ok(())
}
