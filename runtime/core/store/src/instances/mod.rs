//! Composition metadata and sparse state share the space writer and snapshot.

use std::collections::BTreeMap;

use commonfabric_core_ir::{
    identity::{Id, SiteId},
    plan::{FieldId, InputId, LineageId, PlanHash},
};
use rusqlite::{params, params_from_iter, types::ToSql};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    LabelClassId,
    binding::{Database, Error, Result, Snapshot, Store, Writer},
    schema::{RelationKey, Value},
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pattern_references(
    id INTEGER PRIMARY KEY, payload BLOB NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS instances(
    id BLOB PRIMARY KEY, plan BLOB NOT NULL, owner BLOB, lineage BLOB NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS instances_owner ON instances(owner) WHERE owner IS NOT NULL;
CREATE TABLE IF NOT EXISTS bindings(
    instance BLOB NOT NULL, input INTEGER NOT NULL, payload BLOB NOT NULL,
    PRIMARY KEY(instance,input)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS owner_state(
    owner BLOB NOT NULL, site BLOB NOT NULL, lineage BLOB NOT NULL,
    partition BLOB NOT NULL, payload BLOB NOT NULL,
    PRIMARY KEY(owner,site,lineage,partition)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS overrides(
    lineage BLOB NOT NULL, relation INTEGER NOT NULL, field INTEGER NOT NULL,
    row_id BLOB NOT NULL, payload BLOB NOT NULL,
    PRIMARY KEY(lineage,relation,field,row_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS override_marks(
    lineage BLOB NOT NULL, relation INTEGER NOT NULL, field INTEGER NOT NULL,
    PRIMARY KEY(lineage,relation,field)
) WITHOUT ROWID;
";

/// The installed plan and the optional row that owns this instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Instance {
    pub id: Id,
    pub plan: PlanHash,
    pub owner: Option<Id>,
    pub lineage: LineageId,
}

/// Durable class IDs survive a restart of the kernel dictionary.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Labeled {
    pub value: Value,
    pub label: LabelClassId,
}

/// An address with the label and integrity of the supplied link.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub instance: [u8; 32],
    pub relation: u32,
    pub row: [u8; 32],
    pub field: u32,
    pub label: LabelClassId,
    pub supplier: LabelClassId,
    pub writable: bool,
}

/// Source parameters are captured once and keyed by permanent parameter ID.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Value(Labeled),
    Reference(Link),
    Query {
        target_instance: [u8; 32],
        query_id: u32,
        parameters: BTreeMap<u32, Labeled>,
    },
}

/// The map is from the reader's fields to the provider's fields.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub source: Source,
    pub fields: BTreeMap<u32, u32>,
    pub allow_skip: bool,
}

/// A transferable reference carries its home and bound inputs only.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PatternReference {
    pub home: [u8; 32],
    pub hash: [u8; 32],
    pub lineage: [u8; 32],
    pub inputs: BTreeMap<u32, Binding>,
}

/// A shared application site within one pattern and authenticated partition.
#[derive(Clone, Copy, Debug)]
pub struct StateKey<'a> {
    pub site: SiteId,
    pub lineage: LineageId,
    pub partition: &'a [u8],
}

/// The sparse redirect index belongs to a single permanent column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Column {
    pub relation: RelationKey,
    pub field: FieldId,
}

/// A change of access path requires replanning after commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    First,
    Unchanged,
    Last,
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Cannot encode composition record"))
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid composition record"))
}

impl Store {
    /// Installs the space's composition tables before opening readers.
    pub fn prepare_instances(&mut self) -> Result<()> {
        self.write(|writer| writer.write_op(|db| db.batch(SCHEMA)))
    }
}

impl Writer<'_> {
    /// Creates the instance and all its checked bindings in the enclosing batch.
    pub fn create_instance(
        &self,
        instance: Instance,
        bindings: &BTreeMap<InputId, Binding>,
    ) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT INTO instances(id,plan,owner,lineage) VALUES(?,?,?,?)",
                params![
                    instance.id.as_bytes(),
                    instance.plan.0,
                    instance.owner.map(|id| *id.as_bytes()),
                    instance.lineage.0
                ],
            )?;
            for (input, binding) in bindings {
                db.execute(
                    "INSERT INTO bindings(instance,input,payload) VALUES(?,?,?)",
                    params![instance.id.as_bytes(), input.0, encode(binding)?],
                )?;
            }
            Ok(())
        })
    }

    /// Replaces a checked input on an existing instance.
    pub fn rebind(&self, instance: Id, input: InputId, binding: &Binding) -> Result<()> {
        self.write_op(|db| {
            if db.execute(
                "UPDATE bindings SET payload=? WHERE instance=? AND input=?",
                params![encode(binding)?, instance.as_bytes(), input.0],
            )? != 1
            {
                return Err(Error::Format("Unknown instance input"));
            }
            Ok(())
        })
    }

    /// Runs a handler with its implicit owner against the latest state in the batch.
    pub fn handle_state(
        &self,
        key: StateKey<'_>,
        owner: Id,
        default: &Labeled,
        handler: impl FnOnce(Id, &Labeled) -> Result<Labeled>,
    ) -> Result<()> {
        self.write_op(|db| {
            let mut values = state(db, key, &[owner])?;
            let next = handler(owner, values.remove(&owner).as_ref().unwrap_or(default))?;
            db.execute(
                "INSERT INTO owner_state(owner,site,lineage,partition,payload)
                VALUES(?,?,?,?,?) ON CONFLICT(owner,site,lineage,partition)
                DO UPDATE SET payload=excluded.payload",
                params![
                    owner.as_bytes(),
                    key.site.0,
                    key.lineage.0,
                    key.partition,
                    encode(&next)?
                ],
            )?;
            Ok(())
        })
    }

    /// Removes the state and descendant instances of a deleted owner.
    pub fn remove_owned(&self, owner: Id) -> Result<()> {
        self.write_op(|db| {
            let mut pending = vec![owner];
            while let Some(id) = pending.pop() {
                db.execute("DELETE FROM owner_state WHERE owner=?", [id.as_bytes()])?;
                for child in db.query(
                    "SELECT id FROM instances WHERE owner=?",
                    [id.as_bytes()],
                    |row| row.get::<_, [u8; 32]>(0),
                )? {
                    db.execute("DELETE FROM bindings WHERE instance=?", [child])?;
                    db.execute("DELETE FROM instances WHERE id=?", [child])?;
                    pending.push(Id::from_bytes(child));
                }
            }
            Ok(())
        })
    }

    /// Changes a redirect and reports the first or last edge atomically.
    pub fn redirect(&self, column: Column, row: Id, link: Option<&Link>) -> Result<Mark> {
        self.write_op(|db| {
            let Column {relation,field} = column;
            let keys = params![relation.lineage.0,relation.relation.0,field.0];
            if let Some(link) = link {
                db.execute("INSERT INTO overrides VALUES(?,?,?,?,?)
                    ON CONFLICT(lineage,relation,field,row_id) DO UPDATE SET payload=excluded.payload",
                    params![relation.lineage.0,relation.relation.0,field.0,row.as_bytes(),encode(link)?])?;
                if db.execute("INSERT OR IGNORE INTO override_marks VALUES(?,?,?)",keys)? == 1 {
                    return Ok(Mark::First);
                }
            } else {
                db.execute("DELETE FROM overrides WHERE lineage=? AND relation=? AND field=? AND row_id=?",
                    params![relation.lineage.0,relation.relation.0,field.0,row.as_bytes()])?;
                if db.execute("DELETE FROM override_marks WHERE lineage=?1 AND relation=?2 AND field=?3
                    AND NOT EXISTS (SELECT 1 FROM overrides WHERE lineage=?1 AND relation=?2 AND field=?3)",keys)? == 1 {
                    return Ok(Mark::Last);
                }
            }
            Ok(Mark::Unchanged)
        })
    }
}

/// Seeks only keys in a requested window and bounds the SQLite variable count.
fn window<T: DeserializeOwned>(
    db: &Database,
    prefix: &str,
    arguments: &[&dyn ToSql],
    ids: &[Id],
) -> Result<BTreeMap<Id, T>> {
    let mut rows = BTreeMap::new();
    for chunk in ids.chunks(512) {
        let slots = vec!["?"; chunk.len()].join(",");
        let sql = format!("{prefix} IN ({slots})");
        let params = arguments
            .iter()
            .copied()
            .chain(chunk.iter().map(|id| id.as_bytes() as &dyn ToSql));
        db.scan(&sql, params_from_iter(params), |row| {
            rows.insert(
                Id::from_bytes(row.get(0)?),
                decode(&row.get::<_, Vec<u8>>(1)?)?,
            );
            Ok(true)
        })?;
    }
    Ok(rows)
}

fn state(db: &Database, key: StateKey<'_>, owners: &[Id]) -> Result<BTreeMap<Id, Labeled>> {
    window(
        db,
        "SELECT owner,payload FROM owner_state WHERE site=? AND lineage=? AND partition=? AND owner",
        params![key.site.0, key.lineage.0, key.partition],
        owners,
    )
}

impl Snapshot<'_> {
    /// Returns the installed identity without evaluating any input.
    pub fn instance(&self, id: Id) -> Result<Option<Instance>> {
        Ok(self
            .db()
            .query(
                "SELECT plan,owner,lineage FROM instances WHERE id=?",
                [id.as_bytes()],
                |row| {
                    Ok(Instance {
                        id,
                        plan: PlanHash(row.get(0)?),
                        owner: row.get::<_, Option<[u8; 32]>>(1)?.map(Id::from_bytes),
                        lineage: LineageId(row.get(2)?),
                    })
                },
            )?
            .pop())
    }

    /// Loads the input map once when planning this instance.
    pub fn bindings(&self, id: Id) -> Result<BTreeMap<InputId, Binding>> {
        let mut bindings = BTreeMap::new();
        self.db().scan(
            "SELECT input,payload FROM bindings WHERE instance=?",
            [id.as_bytes()],
            |row| {
                bindings.insert(InputId(row.get(0)?), decode(&row.get::<_, Vec<u8>>(1)?)?);
                Ok(true)
            },
        )?;
        Ok(bindings)
    }

    /// Reads only materialized state for the supplied owners.
    pub fn owned_state(&self, key: StateKey<'_>, owners: &[Id]) -> Result<BTreeMap<Id, Labeled>> {
        state(self.db(), key, owners)
    }

    /// Tests a mark at plan time.
    pub fn marked(&self, column: Column) -> Result<bool> {
        Ok(!self
            .db()
            .query(
                "SELECT 1 FROM override_marks WHERE lineage=? AND relation=? AND field=?",
                params![
                    column.relation.lineage.0,
                    column.relation.relation.0,
                    column.field.0
                ],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// Fetches the sparse part of a marked column in one window.
    pub fn overrides(&self, column: Column, ids: &[Id]) -> Result<BTreeMap<Id, Link>> {
        window(
            self.db(),
            "SELECT row_id,payload FROM overrides WHERE lineage=? AND relation=? AND field=? AND row_id",
            params![
                column.relation.lineage.0,
                column.relation.relation.0,
                column.field.0
            ],
            ids,
        )
    }
}

impl Writer<'_> {
    /// Interns equal pattern references without installing an executable.
    pub fn intern_pattern(&self, pattern: &PatternReference) -> Result<i64> {
        self.write_op(|db| {
            let payload = encode(pattern)?;
            db.execute(
                "INSERT OR IGNORE INTO pattern_references(payload) VALUES(?)",
                [&payload],
            )?;
            db.query(
                "SELECT id FROM pattern_references WHERE payload=?",
                [payload],
                |row| row.get(0),
            )?
            .pop()
            .ok_or(Error::Format("Missing interned pattern"))
        })
    }

    /// Creates a statement once under the issuer assigned at event admission.
    pub fn create_statement(
        &self,
        relation: RelationKey,
        mut row: crate::binding::Row,
        event: &crate::events::AdmittedEvent,
        space: &commonfabric_core_ir::identity::SpaceIdentity,
        site: SiteId,
        ordinal: u64,
    ) -> Result<Id> {
        use commonfabric_core_ir::identity::{Cause, mint};
        let id = mint(
            space,
            &Cause::Created {
                ingress: event.ingress(),
                site,
                ordinal,
            },
        );
        if self.get(relation, id.as_bytes())?.is_some() {
            return Err(Error::Format("Statement already exists"));
        }
        row.id = *id.as_bytes();
        row.issuer = Some(event.principal().0);
        self.upsert(relation, &row)?;
        Ok(id)
    }

    /// Checks the current issuer before changing or removing a statement.
    pub fn edit_statement(
        &self,
        relation: RelationKey,
        id: Id,
        issuer: crate::events::PrincipalId,
        edit: impl FnOnce(&mut crate::binding::Row) -> Result<bool>,
    ) -> Result<()> {
        let mut row = self
            .get(relation, id.as_bytes())?
            .filter(|row| row.issuer == Some(issuer.0))
            .ok_or(Error::Format("Statement edit refused"))?;
        if edit(&mut row)? {
            row.id = *id.as_bytes();
            row.issuer = Some(issuer.0);
            self.upsert(relation, &row)
        } else {
            self.delete(relation, id.as_bytes())?;
            self.remove_owned(id)
        }
    }
}

impl Snapshot<'_> {
    /// Returns the portable pattern reference at a space-local slot.
    pub fn pattern_reference(&self, slot: i64) -> Result<Option<PatternReference>> {
        self.db()
            .query(
                "SELECT payload FROM pattern_references WHERE id=?",
                [slot],
                |row| row.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|bytes| decode(&bytes))
            .transpose()
    }
}
