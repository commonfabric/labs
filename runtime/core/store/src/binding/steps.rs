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
    Reclaim([u8; 32], u32),
    Fork(u64, u64),
    Branch(
        u64,
        u64,
        #[serde(with = "serde_bytes")] Vec<u8>,
        Vec<serde_bytes::ByteBuf>,
    ),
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

    fn apply(&self, w: &Writer<'_>) -> Result<()> {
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
            Self::Page(lineage, relation, layout, changes) => {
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
            Self::Branch(id, sequence, entry, blobs) => {
                for bytes in blobs {
                    let hash = external_hash(bytes).ok_or(Error::Format("Invalid branch blob"))?;
                    retain_blob(w.db(), &hash, bytes)?;
                }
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
    Ok(db.execute(
        "DELETE FROM meta WHERE k=(SELECT k FROM meta WHERE k>='step/' AND k<? ORDER BY k LIMIT 1)",
        [before],
    )? != 0)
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
            store.write_batch(|w| {
                step.apply(w)?;
                w.db()
                    .execute("INSERT INTO meta VALUES (?,?)", params![key, bytes])?;
                Ok(())
            })?;
        }
        after = key;
    }
    Ok(())
}
