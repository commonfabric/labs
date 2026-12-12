//! Durable member projections, their ordered keys and reader dependencies.

use super::*;
use crate::schema::key::{self, Kind};
use commonfabric_core_ir::plan::RelationId;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS interface_rows(
    collection BLOB, occurrence BLOB, payload BLOB NOT NULL,
    PRIMARY KEY(collection,occurrence)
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

impl Writer<'_> {
    /// Replaces one projection and its keys in the source edit's transaction.
    pub fn put_interface(
        &self,
        collection: Id,
        occurrence: Id,
        row: &InterfaceRow,
        kinds: &BTreeMap<FieldId, Kind>,
        inputs: &[RelationId],
    ) -> Result<()> {
        self.write_op(|db| {
            if row.fields.keys().copied().ne(kinds.keys().map(|id| id.0)) {
                return Err(Error::Format("Invalid interface columns"));
            }
            let c = collection.as_bytes();
            let o = occurrence.as_bytes();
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

    /// Removes one occurrence without affecting another link to its instance.
    pub fn delete_interface(&self, collection: Id, occurrence: Id) -> Result<()> {
        self.write_op(|db| {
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
