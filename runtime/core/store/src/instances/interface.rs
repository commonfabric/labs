//! Durable member projections, their ordered keys and reader dependencies.

use super::*;
use crate::schema::key::{self, Kind};
use commonfabric_core_ir::plan::RelationId;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS interface_rows(
    collection BLOB, occurrence BLOB, payload BLOB NOT NULL,
    PRIMARY KEY(collection,occurrence)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS interface_versions(
    collection BLOB, occurrence BLOB, batch INTEGER, projection BLOB,
    PRIMARY KEY(collection,occurrence,batch)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS interface_inputs(
    collection BLOB, relation INTEGER,
    PRIMARY KEY(collection,relation)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS interface_keys(
    collection BLOB, occurrence BLOB, field INTEGER,
    asc_key BLOB NOT NULL, desc_key BLOB NOT NULL,
    existence INTEGER NOT NULL, label INTEGER NOT NULL, allow_skip INTEGER NOT NULL,
    PRIMARY KEY(collection,occurrence,field)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS interface_asc ON interface_keys(collection,field,asc_key,occurrence);
CREATE INDEX IF NOT EXISTS interface_desc ON interface_keys(collection,field,desc_key,occurrence);
CREATE TABLE IF NOT EXISTS interface_classes(
    collection BLOB, field INTEGER, existence INTEGER, label INTEGER,
    allow_skip INTEGER, members INTEGER NOT NULL,
    PRIMARY KEY(collection,field,existence,label,allow_skip)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS interface_add AFTER INSERT ON interface_keys BEGIN
    INSERT INTO interface_classes VALUES(NEW.collection,NEW.field,NEW.existence,
        NEW.label,NEW.allow_skip,1) ON CONFLICT DO UPDATE SET members=members+1;
END;
CREATE TRIGGER IF NOT EXISTS interface_remove AFTER DELETE ON interface_keys BEGIN
    UPDATE interface_classes SET members=members-1 WHERE collection=OLD.collection
        AND field=OLD.field AND existence=OLD.existence AND label=OLD.label
        AND allow_skip=OLD.allow_skip;
    DELETE FROM interface_classes WHERE collection=OLD.collection
        AND field=OLD.field AND existence=OLD.existence AND label=OLD.label
        AND allow_skip=OLD.allow_skip AND members=0;
END;
";

/// A mark without a terminal reason needs a fresh answer on wake.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Terminal {
    Refused,
    Error { kind: String, message: String },
    Obsolete { guidance: Option<String> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum InterfaceCell {
    Value(Labeled),
    Mark {
        label: LabelClassId,
        terminal: Option<Terminal>,
    },
}

impl InterfaceCell {
    pub fn label(&self) -> LabelClassId {
        match self {
            Self::Value(v) => v.label,
            Self::Mark { label, .. } => *label,
        }
    }
}

/// Occurrence identity is the primary key, independent of the member's identity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InterfaceRow {
    pub instance: [u8; 32],
    pub plan: [u8; 32],
    pub existence: LabelClassId,
    pub allow_skip: bool,
    pub fields: BTreeMap<u32, InterfaceCell>,
}

/// A direct projection of fields from a shared source row. The binding is
/// stable across a fork, but the values and labels follow the source image.
#[derive(Clone, Serialize, Deserialize)]
pub struct InterfaceSource {
    pub lineage: [u8; 32],
    pub relation: u32,
    pub row: [u8; 32],
    pub columns: BTreeMap<u32, u32>,
}

impl InterfaceSource {
    pub fn key(&self) -> RelationKey {
        RelationKey {
            lineage: LineageId(self.lineage),
            relation: RelationId(self.relation),
        }
    }

    fn project(&self, row: &crate::binding::Row, target: &mut InterfaceRow) -> Result<()> {
        if row.partition != 0 || row.expiry.is_some() {
            return Err(Error::Format("Expected a persistent shared member"));
        }
        target.existence = row.labels.existence;
        for (&field, source) in &self.columns {
            let Some(value) = row.fields.get(source) else {
                target.fields.insert(
                    field,
                    InterfaceCell::Mark {
                        label: row.labels.existence,
                        terminal: Some(Terminal::Refused),
                    },
                );
                continue;
            };
            let label = row
                .field_labels
                .get(source)
                .copied()
                .unwrap_or(row.labels.derived);
            target.fields.insert(
                field,
                InterfaceCell::Value(Labeled {
                    value: value.clone(),
                    label,
                }),
            );
        }
        Ok(())
    }
}

/// How a version gets its value in another image.
#[derive(Default, Serialize, Deserialize)]
pub enum InterfaceBinding {
    #[default]
    Unknown,
    Stored,
    View {
        view: u32,
        columns: BTreeMap<u32, u32>,
    },
}

#[derive(Serialize, Deserialize)]
struct Version {
    row: InterfaceRow,
    kinds: BTreeMap<u32, Kind>,
    source: Option<InterfaceSource>,
    #[serde(default)]
    binding: InterfaceBinding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_keys: Option<BTreeMap<u32, Vec<u8>>>,
}

impl Writer<'_> {
    /// Installs a member whose columns come from an existing handler-written row.
    pub fn project_interface(
        &self,
        collection: Id,
        occurrence: Id,
        member: &Instance,
        source: InterfaceSource,
        kinds: &BTreeMap<FieldId, Kind>,
    ) -> Result<()> {
        let mut row = InterfaceRow {
            instance: *member.id.as_bytes(),
            plan: member.plan.0,
            existence: 0,
            allow_skip: false,
            fields: BTreeMap::new(),
        };
        let current = self
            .get(source.key(), &source.row)?
            .ok_or(Error::Format("Missing member row"))?;
        if source
            .columns
            .values()
            .any(|column| !current.fields.contains_key(column))
        {
            return Err(Error::Format("Missing member field"));
        }
        source.project(&current, &mut row)?;
        self.write_interface(
            collection,
            occurrence,
            &row,
            kinds,
            &[RelationId(source.relation)],
            (Some(source), InterfaceBinding::Stored),
        )
    }

    /// Replaces one projection and its keys in the source edit's transaction.
    pub fn put_interface(
        &self,
        collection: Id,
        occurrence: Id,
        row: &InterfaceRow,
        kinds: &BTreeMap<FieldId, Kind>,
        inputs: &[RelationId],
    ) -> Result<()> {
        self.write_interface(
            collection,
            occurrence,
            row,
            kinds,
            inputs,
            (None, InterfaceBinding::Stored),
        )
    }

    pub(crate) fn replay_interface(
        &self,
        collection: Id,
        occurrence: Id,
        bytes: &[u8],
        inputs: Vec<u32>,
    ) -> Result<()> {
        let v: Version = decode(bytes)?;
        self.write_interface(
            collection,
            occurrence,
            &v.row,
            &v.kinds.into_iter().map(|(f, k)| (FieldId(f), k)).collect(),
            &inputs.into_iter().map(RelationId).collect::<Vec<_>>(),
            (v.source, v.binding),
        )
    }

    pub fn write_interface(
        &self,
        collection: Id,
        occurrence: Id,
        row: &InterfaceRow,
        kinds: &BTreeMap<FieldId, Kind>,
        inputs: &[RelationId],
        (source, binding): (Option<InterfaceSource>, InterfaceBinding),
    ) -> Result<()> {
        self.write_op(|db| {
            if row.fields.keys().copied().ne(kinds.keys().map(|id| id.0)) {
                return Err(Error::Format("Invalid interface columns"));
            }
            let c = collection.as_bytes();
            let o = occurrence.as_bytes();
            let version = Version { row: row.clone(), kinds: kinds.iter().map(|(id, kind)| (id.0, *kind)).collect(), source, binding, legacy_keys: None };
            let bytes = encode(&version)?;
            self.record_space_change(|| crate::space::replay::Mutation::Interface(
                *c, *o, bytes.clone(), inputs.iter().map(|r| r.0).collect(),
            ));
            self.record_interface(c, o, Some(&bytes))?;
            db.execute("INSERT INTO interface_rows VALUES(?,?,?) ON CONFLICT DO UPDATE SET payload=excluded.payload",
                params![c,o,encode(row)?])?;
            db.execute("DELETE FROM interface_keys WHERE collection=? AND occurrence=?", params![c,o])?;
            for (&field, cell) in &row.fields {
                let value = match cell {
                    InterfaceCell::Value(v) => Some(&v.value),
                    InterfaceCell::Mark { .. } => None,
                };
                let key = |reverse| key::encode(kinds[&FieldId(field)], value, reverse)
                    .map_err(|_| Error::Format("Invalid interface field type"));
                db.execute("INSERT INTO interface_keys VALUES(?,?,?,?,?,?,?,?)",
                    params![c,o,field,key(false)?,key(true)?,row.existence,cell.label(),row.allow_skip])?;
            }
            for input in inputs {
                db.execute("INSERT OR IGNORE INTO interface_inputs VALUES(?,?)", params![c,input.0])?;
            }
            Ok(())
        })
    }

    // The legacy table stores encoded keys without their column kinds.
    // Preserve them before the first version hides the unversioned row.
    fn record_interface(
        &self,
        collection: &[u8; 32],
        occurrence: &[u8; 32],
        projection: Option<&[u8]>,
    ) -> Result<()> {
        let db = self.db();
        let batch = self.interface_batch()?;
        let ids = params![collection, occurrence];
        if batch > 0 && let Some(payload) = db.query(
            "SELECT payload FROM interface_rows WHERE collection=?1 AND occurrence=?2
             AND NOT EXISTS (SELECT 1 FROM interface_versions WHERE collection=?1 AND occurrence=?2)",
            ids, |row| row.get::<_, Vec<u8>>(0),
        )?.pop() {
            let keys = db.query(
                "SELECT field,asc_key FROM interface_keys WHERE collection=? AND occurrence=?",
                ids, |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let baseline = Version {
                row: decode(&payload)?,
                kinds: BTreeMap::new(),
                source: None,
                binding: InterfaceBinding::Stored,
                legacy_keys: Some(keys.into_iter().collect()),
            };
            db.execute("INSERT INTO interface_versions VALUES(?,?,0,?)",
                params![collection, occurrence, encode(&baseline)?])?;
        }
        db.execute(
            "INSERT OR REPLACE INTO interface_versions VALUES(?,?,?,?)",
            params![collection, occurrence, batch, projection],
        )?;
        Ok(())
    }

    // Settlement runs before the sequencer advances the durable head.
    fn interface_batch(&self) -> Result<u64> {
        self.committing_batch
            .get()
            .map_or_else(|| crate::log::meta(self.db(), "batch"), Ok)
    }

    /// Removes one occurrence without affecting another link to its instance.
    pub fn delete_interface(&self, collection: Id, occurrence: Id) -> Result<()> {
        self.write_op(|db| {
            self.record_interface(collection.as_bytes(), occurrence.as_bytes(), None)?;
            self.record_space_change(|| {
                crate::space::replay::Mutation::RemoveInterface(
                    *collection.as_bytes(),
                    *occurrence.as_bytes(),
                )
            });
            let ids = params![collection.as_bytes(), occurrence.as_bytes()];
            db.execute(
                "DELETE FROM interface_keys WHERE collection=? AND occurrence=?",
                ids,
            )?;
            db.execute(
                "DELETE FROM interface_rows WHERE collection=? AND occurrence=?",
                ids,
            )?;
            Ok(())
        })
    }

    pub fn interface_row(&self, collection: Id, occurrence: Id) -> Result<Option<InterfaceRow>> {
        self.db()
            .query(
                "SELECT payload FROM interface_rows WHERE collection=? AND occurrence=?",
                params![collection.as_bytes(), occurrence.as_bytes()],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|data| decode(&data))
            .transpose()
    }

    pub fn has_plan(&self, hash: PlanHash) -> Result<bool> {
        Ok(!self
            .db()
            .query("SELECT 1 FROM plans WHERE hash=?", [hash.0], |_| Ok(()))?
            .is_empty())
    }
}

impl Snapshot<'_> {
    /// LIFE-21. Select occurrences and bindings at the fork, then order the
    /// projected values after applying the branch's edits and tombstones.
    pub fn projected_interfaces(
        &self,
        collection: Id,
        order: Option<FieldId>,
        batch: Option<u64>,
        removed: &[[u8; 32]],
        resolve: impl FnMut(&InterfaceSource, &mut InterfaceRow) -> Result<bool>,
        evaluate: impl FnMut(u32, &BTreeMap<u32, u32>, &mut InterfaceRow) -> Result<bool>,
    ) -> Result<Vec<(Id, InterfaceRow)>> {
        self.projected_interfaces_where(
            collection,
            order,
            batch,
            |id| !removed.contains(id),
            resolve,
            evaluate,
        )
    }

    /// Filters providers before resolving their sources or evaluating exports.
    /// A retained interface can outlive its provider's directory membership.
    pub fn projected_interfaces_where(
        &self,
        collection: Id,
        order: Option<FieldId>,
        batch: Option<u64>,
        includes: impl Fn(&[u8; 32]) -> bool,
        mut resolve: impl FnMut(&InterfaceSource, &mut InterfaceRow) -> Result<bool>,
        mut evaluate: impl FnMut(u32, &BTreeMap<u32, u32>, &mut InterfaceRow) -> Result<bool>,
    ) -> Result<Vec<(Id, InterfaceRow)>> {
        let mut entries = BTreeMap::new();
        // Legacy occurrences predate versioning. Use their stored keys only
        // when no version exists, even one newer than the requested batch.
        let sql = if batch.is_some() {
            "SELECT occurrence,projection,NULL,NULL FROM interface_versions v
             WHERE collection=?1 AND batch=(SELECT max(batch) FROM interface_versions
                WHERE collection=v.collection AND occurrence=v.occurrence AND batch<=?2)
             AND projection IS NOT NULL
             UNION ALL
             SELECT r.occurrence,NULL,r.payload,coalesce(k.asc_key,X'') FROM interface_rows r
             LEFT JOIN interface_keys k ON k.collection=r.collection
                AND k.occurrence=r.occurrence AND k.field=?3
             WHERE r.collection=?1 AND (?3 IS NULL OR k.field IS NOT NULL)
             AND NOT EXISTS (SELECT 1 FROM interface_versions
                WHERE collection=r.collection AND occurrence=r.occurrence)"
        } else if order.is_none() {
            // Live text has no usable packed order. Return every occurrence
            // for the provider to authorize and sort with the resolved keys.
            "SELECT r.occurrence,(SELECT projection FROM interface_versions
                WHERE collection=r.collection AND occurrence=r.occurrence
                ORDER BY batch DESC LIMIT 1),r.payload,X'' FROM interface_rows r
             WHERE r.collection=?1 AND ?3 IS NULL"
        } else {
            "SELECT k.occurrence,v.projection,r.payload,k.asc_key FROM interface_keys k
             JOIN interface_rows r USING(collection,occurrence)
             LEFT JOIN interface_versions v ON v.collection=k.collection AND v.occurrence=k.occurrence
                AND v.batch=(SELECT max(batch) FROM interface_versions
                    WHERE collection=k.collection AND occurrence=k.occurrence)
             WHERE k.collection=?1 AND k.field=?3"
        };
        self.db().scan(
            sql,
            params![collection.as_bytes(), batch, order.map(|field| field.0)],
            |record| {
                let id = Id::from_bytes(record.get(0)?);
                if entries.len() >= 65_536 {
                    return Err(Error::Format("Member input limit exceeded"));
                }
                let Some(bytes) = record.get::<_, Option<Vec<u8>>>(1)? else {
                    let row: InterfaceRow = decode(&record.get::<_, Vec<u8>>(2)?)?;
                    if includes(&row.instance) {
                        entries.insert((record.get(3)?, id), row);
                    }
                    return Ok(true);
                };
                let Version {
                    mut row,
                    kinds,
                    source,
                    binding,
                    legacy_keys,
                } = decode(&bytes)?;
                if !includes(&row.instance) {
                    return Ok(true);
                }
                if batch.is_some() {
                    match &binding {
                        InterfaceBinding::Unknown => {
                            return Err(Error::Format("Missing branch member binding"));
                        }
                        InterfaceBinding::View { view, columns } => {
                            if !evaluate(*view, columns, &mut row)? {
                                return Ok(true);
                            }
                        }
                        InterfaceBinding::Stored => {}
                    }
                }
                // The evaluator must authorize absence before dropping an occurrence.
                if let (InterfaceBinding::Stored, Some(source)) = (&binding, source)
                    && !resolve(&source, &mut row)?
                {
                    return Ok(true);
                }
                let Some(order) = order else {
                    entries.insert((Vec::new(), id), row);
                    return Ok(true);
                };
                if let Some(mut keys) = legacy_keys {
                    if let Some(key) = keys.remove(&order.0) {
                        entries.insert((key, id), row);
                    }
                    return Ok(true);
                }
                let kind = *kinds
                    .get(&order.0)
                    .ok_or(Error::Format("Missing member order"))?;
                let value = match row.fields.get(&order.0) {
                    Some(InterfaceCell::Value(cell)) => Some(&cell.value),
                    _ => None,
                };
                let key = key::encode(kind, value, false)
                    .map_err(|_| Error::Format("Invalid member order"))?;
                entries.insert((key, id), row);
                Ok(true)
            },
        )?;
        Ok(entries
            .into_iter()
            .map(|((_, id), row)| (id, row))
            .collect())
    }

    pub fn interface_row(&self, collection: Id, occurrence: Id) -> Result<Option<InterfaceRow>> {
        Ok(window(
            self.db(),
            "SELECT occurrence,payload FROM interface_rows WHERE collection=? AND occurrence",
            params![collection.as_bytes()],
            &[occurrence],
        )?
        .remove(&occurrence))
    }

    /// Seeks a single executable without decoding the space's other plans.
    pub fn plan_bytes(&self, hash: PlanHash) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db()
            .query(
                "SELECT executable FROM plans WHERE hash=?",
                [hash.0],
                |row| row.get(0),
            )?
            .pop())
    }

    pub fn interface_inputs(&self, collection: Id) -> Result<Vec<RelationId>> {
        self.db().query(
            "SELECT relation FROM interface_inputs WHERE collection=?",
            [collection.as_bytes()],
            |row| Ok(RelationId(row.get(0)?)),
        )
    }

    /// Checks all contributing classes even when a strict window ends early.
    pub fn interface_classes(
        &self,
        collection: Id,
        field: FieldId,
    ) -> Result<Vec<(LabelClassId, LabelClassId, bool)>> {
        self.db().query("SELECT existence,label,allow_skip FROM interface_classes WHERE collection=? AND field=?",
            params![collection.as_bytes(),field.0], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)))
    }

    /// Stops the index walk as soon as the caller fills its visible window.
    pub fn scan_interface(
        &self,
        collection: Id,
        field: FieldId,
        descending: bool,
        mut visit: impl FnMut(Id, InterfaceRow) -> Result<bool>,
    ) -> Result<()> {
        let order = if descending { "desc_key" } else { "asc_key" };
        let sql = format!(
            "SELECT k.occurrence,r.payload FROM interface_keys k
            CROSS JOIN interface_rows r ON r.collection=k.collection AND r.occurrence=k.occurrence
            WHERE k.collection=? AND k.field=? ORDER BY k.{order},k.occurrence"
        );
        self.db()
            .scan(&sql, params![collection.as_bytes(), field.0], |row| {
                visit(
                    Id::from_bytes(row.get(0)?),
                    decode(&row.get::<_, Vec<u8>>(1)?)?,
                )
            })
    }
}
