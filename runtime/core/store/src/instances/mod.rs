//! Composition metadata and sparse state share the space writer and snapshot.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{
    identity::{Cause, Id, SiteId, SpaceIdentity, mint},
    plan::{FieldId, InputId, LineageId, PlanHash},
};
use rusqlite::{params, params_from_iter, types::ToSql};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    LabelClassId,
    binding::{Database, Error, Result, Snapshot, Store, Writer},
    schema::{RelationKey, Value},
};

mod upgrade;
pub use upgrade::{Leaves, Moving, RetainedBinding, Successor};
mod handles;
pub use handles::*;
mod interface;
pub use interface::*;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pattern_refs(
    id INTEGER PRIMARY KEY, payload BLOB NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS pattern_gestures(
    destination BLOB, actor BLOB, ingress INTEGER,
    PRIMARY KEY(destination,actor,ingress)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pattern_installs(
    destination BLOB PRIMARY KEY, slot INTEGER NOT NULL, label INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS external_instances(
    handle BLOB PRIMARY KEY, space BLOB NOT NULL, instance BLOB NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS instance_labels(
    instance BLOB PRIMARY KEY, label INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pattern_versions(
    lineage BLOB, hash BLOB, revision INTEGER NOT NULL,
    PRIMARY KEY(lineage,hash), UNIQUE(lineage,revision)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS root_events(
    actor BLOB NOT NULL, event BLOB NOT NULL, instance BLOB,
    PRIMARY KEY(actor,event)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS space_root(
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), owner BLOB NOT NULL, instance BLOB
);
CREATE TABLE IF NOT EXISTS instances(
    id BLOB PRIMARY KEY, plan BLOB NOT NULL, owner BLOB, lineage BLOB NOT NULL,
    created_batch INTEGER
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS instances_lineage ON instances(lineage);
CREATE TABLE IF NOT EXISTS linked_instances(
    id BLOB PRIMARY KEY REFERENCES instances(id) ON DELETE CASCADE, moved_batch INTEGER
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS instances_owner ON instances(owner) WHERE owner IS NOT NULL;
CREATE TABLE IF NOT EXISTS bindings(
    instance BLOB NOT NULL, input INTEGER NOT NULL, payload BLOB NOT NULL,
    PRIMARY KEY(instance,input)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS retired_instances(
    removed_batch INTEGER, id BLOB, created_batch INTEGER, plan BLOB NOT NULL,
    owner BLOB NOT NULL, lineage BLOB NOT NULL, linked INTEGER NOT NULL, inputs BLOB NOT NULL,
    PRIMARY KEY(removed_batch,id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS retired_by_id ON retired_instances(id,removed_batch);
CREATE TABLE IF NOT EXISTS moved_instances(
    moved_batch INTEGER, id BLOB, plan BLOB NOT NULL, PRIMARY KEY(moved_batch,id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS moved_by_id ON moved_instances(id,moved_batch);
CREATE TABLE IF NOT EXISTS captured_verbs(
    handle BLOB PRIMARY KEY, child BLOB NOT NULL, payload BLOB NOT NULL, published INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS captured_children ON captured_verbs(child);
CREATE TABLE IF NOT EXISTS owner_state(
    owner BLOB NOT NULL, site BLOB NOT NULL, lineage BLOB NOT NULL,
    partition BLOB NOT NULL, payload BLOB NOT NULL,
    PRIMARY KEY(owner,site,lineage,partition)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS part_owners(
    owner BLOB NOT NULL, site BLOB NOT NULL, lineage BLOB NOT NULL,
    instance BLOB NOT NULL, child BLOB NOT NULL,
    PRIMARY KEY(owner,site,lineage)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS parts_of_instance ON part_owners(lineage,instance);
CREATE TABLE IF NOT EXISTS owner_text(
    owner BLOB NOT NULL, lineage BLOB NOT NULL, relation INTEGER NOT NULL, row_id BLOB NOT NULL,
    PRIMARY KEY(owner,lineage,relation,row_id)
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
    Instance(InstanceSource),
    Verb(Box<VerbSource>),
}

/// The map is from the reader's fields to the provider's fields.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub source: Source,
    pub fields: BTreeMap<u32, u32>,
    pub allow_skip: bool,
}

/// Physical metadata of one reader snapshot. Each endpoint still checks access.
#[derive(Default)]
pub(crate) struct StoredInstances {
    rows: BTreeMap<Id, Instance>,
    external: Option<(Id, ExternalInstance)>,
    existence: Option<(Id, Option<LabelClassId>)>,
    inputs: Option<(Id, BTreeMap<InputId, Binding>)>,
}

/// Bounds the fixed-size rows a reader retains across visits to the same page.
const INSTANCE_CACHE_ROWS: usize = 256;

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

pub(crate) fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Cannot encode composition record"))
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let mut decoder = rmp_serde::Deserializer::new(std::io::Cursor::new(bytes));
    let value =
        T::deserialize(&mut decoder).map_err(|_| Error::Format("Invalid composition record"))?;
    if decoder.position() != bytes.len() as u64 {
        return Err(Error::Format("Trailing bytes in composition record"));
    }
    Ok(value)
}

/// Mints an instance at a pattern application site (DATA-17).
pub fn mint_instance(identity: &SpaceIdentity, ingress: u64, site: SiteId, ordinal: u64) -> Id {
    mint(
        identity,
        &Cause::Created {
            ingress,
            site,
            ordinal,
        },
    )
}

impl Store {
    /// Configured applications belong to the space's genesis. Ingress zero
    /// is outside the sequencer's allocation range. Each lineage has one
    /// configured site, independent of the order in which assets are loaded.
    pub fn configured_instance(&self, lineage: LineageId) -> Result<Id> {
        Ok(mint_instance(
            &self.space_identity()?,
            0,
            SiteId(lineage.0),
            0,
        ))
    }

    /// Returns the plans of one instance, or of all, with the live ones last.
    /// A removed instance has the plan that it ran at the end.
    pub(crate) fn instance_plans(&self, id: Option<[u8; 32]>) -> Result<Vec<([u8; 32], PlanHash)>> {
        let tables = "SELECT 1 FROM sqlite_schema WHERE name='retired_instances'";
        if self.db().query(tables, [], |_| Ok(()))?.is_empty() {
            return Ok(vec![]);
        }
        let filter = if id.is_some() { "=?" } else { ">=?" };
        self.db().query(
            &format!(
                "SELECT id,plan,0 AS live,removed_batch AS at FROM retired_instances WHERE id{filter}1
                 UNION ALL SELECT id,plan,1,0 FROM instances WHERE id{filter}1 ORDER BY live,at"
            ),
            [&id.unwrap_or_default()[..]],
            |row| Ok((row.get(0)?, PlanHash(row.get(1)?))),
        )
    }

    /// The initial root principal for a space without a populated ACL.
    pub fn root_founder(&self) -> Result<Option<crate::events::PrincipalId>> {
        Ok(self
            .db()
            .query(
                "SELECT owner FROM space_root WHERE length(owner)=32",
                [],
                |r| Ok(crate::events::PrincipalId(r.get(0)?)),
            )?
            .pop())
    }

    /// Whether `initialize_root` and `install_root_candidate` would change
    /// nothing for these root candidates.
    pub fn roots_installed(
        &self,
        owner: Option<crate::events::PrincipalId>,
        candidates: &[Instance],
    ) -> Result<bool> {
        let initialized = self.db().query(
            "SELECT 1 FROM space_root WHERE singleton=1 AND NOT (
               length(owner)=0 AND ? AND NOT EXISTS(SELECT 1 FROM root_events))",
            [owner.is_some()],
            |_| Ok(()),
        );
        if initialized?.is_empty() {
            return Ok(false);
        }
        for candidate in candidates {
            let installed = self.db().query(
                "SELECT 1 FROM instances WHERE id=?1 AND plan=?2 AND lineage=?3 AND owner IS NULL
                 AND NOT EXISTS(SELECT 1 FROM instances WHERE lineage=?3 AND plan<>?2
                   AND id NOT IN (SELECT id FROM linked_instances))",
                params![
                    candidate.id.as_bytes(),
                    candidate.plan.0,
                    candidate.lineage.0
                ],
                |_| Ok(()),
            );
            if installed?.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Installs the space's composition tables before opening readers.
    pub fn prepare_instances(&mut self) -> Result<()> {
        // Check current and obsolete objects in one pass over the schema.
        // A legacy root journal needs its founder migration even when every
        // object is present.
        if self.db().query(
            "SELECT count(*) FROM sqlite_schema WHERE name IN (
                'pattern_refs','pattern_gestures','pattern_installs',
                'external_instances','instance_labels','pattern_versions',
                'root_events','space_root','instances',
                'instances_lineage','linked_instances',
                'instances_owner','bindings','captured_verbs','retired_instances','retired_by_id',
                'moved_instances','moved_by_id',
                'captured_children','owner_state','owner_text','part_owners','parts_of_instance','overrides',
                'override_marks','interface_rows','interface_versions','interface_inputs',
                'interface_keys','interface_asc','interface_desc',
                'interface_classes','interface_add','interface_remove',
                'pattern_references','upgrade_instances')
             AND (name!='instances' OR instr(lower(sql),'created_batch')>0)
             AND (name!='linked_instances' OR instr(lower(sql),'moved_batch')>0)
             AND (name!='root_events' OR instr(lower(sql),'actor blob')>0)
             HAVING count(*) FILTER (WHERE name IN ('pattern_references','upgrade_instances'))=0",
            [],
            |r| r.get::<_, usize>(0),
        )? == [34]
        {
            return Ok(());
        }
        self.write(|writer| writer.write_op(|db| {
            if !db.query("SELECT 1 FROM sqlite_master WHERE type='table' AND name='pattern_references'", [], |_| Ok(()))?.is_empty() {
                db.batch("ALTER TABLE pattern_references RENAME TO pattern_refs")?;
            }
            // Earlier deletions cannot be reconstructed from live instances.
            if db.query("SELECT 1 FROM sqlite_schema WHERE name='retired_instances'", [], |_| Ok(()))?.is_empty() {
                db.execute("INSERT OR REPLACE INTO meta VALUES ('instance_history_floor', ?)",
                    [crate::log::meta(db, "batch")?.to_le_bytes()])?;
            }
            db.batch("DROP TRIGGER IF EXISTS upgrade_instances")?;
            db.batch(SCHEMA)?;
            // A part stores its text in owner_state. Its relations never
            // enter the page's catalog, but it needs the same edit history.
            db.batch(crate::schema::TEXT_TABLES)?;
            // A missing creation batch leaves fork membership unknown.
            if db.query("SELECT 1 FROM pragma_table_info('instances') WHERE name='created_batch'", [], |_| Ok(()))?.is_empty() {
                db.batch("ALTER TABLE instances ADD COLUMN created_batch INTEGER")?;
            }
            if db.query("SELECT 1 FROM pragma_table_info('linked_instances') WHERE name='moved_batch'", [], |_| Ok(()))?.is_empty() {
                db.batch("ALTER TABLE linked_instances ADD COLUMN moved_batch INTEGER")?;
            }
            // Unscoped retries belong to the founding principal.
            if db.query("SELECT 1 FROM pragma_table_info('root_events') WHERE name='actor'", [], |_| Ok(()))?.is_empty() {
                db.batch("ALTER TABLE root_events RENAME TO founder_events")?;
                db.batch(SCHEMA)?;
                db.batch("INSERT INTO root_events(actor,event,instance)
                    SELECT space_root.owner, event, founder_events.instance FROM founder_events CROSS JOIN space_root;
                    DROP TABLE founder_events;")?;
            }
            db.batch(interface::SCHEMA)
        }))
    }
}

impl Writer<'_> {
    /// Records the founding principal once, before any designation event.
    pub fn initialize_root(&self, owner: Option<crate::events::PrincipalId>) -> Result<bool> {
        self.record_space_change(|| crate::space::replay::Mutation::Founder(owner));
        self.write_op(|db| {
            Ok(db.execute(
                "INSERT INTO space_root(singleton,owner) VALUES(1,?)
                 ON CONFLICT(singleton) DO UPDATE SET owner=excluded.owner
                 WHERE length(space_root.owner)=0 AND length(excluded.owner)=32
                   AND NOT EXISTS(SELECT 1 FROM root_events)",
                [owner.as_ref().map_or(&[][..], |p| p.0.as_slice())],
            )? == 1)
        })
    }

    /// Writes a root candidate selected by the executor after authorization.
    pub fn set_root(&self, id: Option<Id>) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Root(id.map(|id| *id.as_bytes()))
        });
        self.write_root(id)
    }

    fn write_root(&self, id: Option<Id>) -> Result<()> {
        self.write_op(|db| {
            let target = id.map(|id| *id.as_bytes());
            let changed = db.execute(
                "UPDATE space_root SET instance=?1 WHERE singleton=1
                 AND (?1 IS NULL OR EXISTS(
                   SELECT 1 FROM instances WHERE id=?1 AND owner IS NULL
                 ))",
                params![target],
            )?;
            if changed != 1 {
                return Err(Error::Format("Root designation refused"));
            }
            Ok(())
        })
    }

    /// Records the event key together with the designation. A delayed
    /// retry must not undo the owner's subsequent choice.
    pub fn root_event(
        &self,
        actor: crate::events::PrincipalId,
        event: &[u8],
        id: Option<Id>,
    ) -> Result<bool> {
        let target = id.map(|id| *id.as_bytes());
        let prior = self.write_op(|db| {
            Ok(db
                .query(
                    "SELECT instance FROM root_events WHERE actor=? AND event=?",
                    params![actor.0, event],
                    |r| r.get::<_, Option<[u8; 32]>>(0),
                )?
                .pop())
        })?;
        if let Some(prior) = prior {
            return Ok(prior == target);
        }
        self.record_space_change(|| {
            crate::space::replay::Mutation::Designate(actor, event.to_vec(), target)
        });
        self.write_root(id)?;
        self.write_op(|db| {
            db.execute(
                "INSERT INTO root_events(actor,event,instance) VALUES(?,?,?)",
                params![actor.0, event, target],
            )?;
            Ok(true)
        })
    }

    /// Keeps a designation on the same instance across plan upgrades.
    pub fn install_root_candidate(&self, instance: Instance) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Candidate(
                *instance.id.as_bytes(),
                instance.plan.0,
                instance.lineage.0,
            )
        });
        self.write_op(|db| {
            if instance.owner.is_some() || instance.id.as_bytes() == &instance.plan.0 {
                return Err(Error::Format("Invalid root candidate"));
            }
            let changed = db.execute(
                "INSERT INTO instances(id,plan,lineage) VALUES(?,?,?)
                 ON CONFLICT(id) DO UPDATE SET plan=excluded.plan
                 WHERE owner IS NULL AND lineage=excluded.lineage",
                params![instance.id.as_bytes(), instance.plan.0, instance.lineage.0],
            )?;
            if changed != 1 {
                return Err(Error::Format("Invalid root candidate"));
            }
            db.execute(
                "UPDATE instances SET plan=? WHERE lineage=? AND plan<>? AND id NOT IN (SELECT id FROM linked_instances)",
                params![instance.plan.0, instance.lineage.0, instance.plan.0],
            )?;
            Ok(())
        })
    }

    // Settlement runs before the sequencer advances the durable head.
    fn instance_batch(&self) -> Result<u64> {
        self.committing_batch
            .get()
            .map_or_else(|| crate::log::meta(self.db(), "batch"), Ok)
    }

    /// Creates the instance and all its checked bindings in the enclosing batch.
    pub fn create_instance(
        &self,
        instance: Instance,
        bindings: &BTreeMap<InputId, Binding>,
    ) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Create(
                *instance.id.as_bytes(),
                instance.plan.0,
                instance.owner.map(|id| *id.as_bytes()),
                instance.lineage.0,
                bindings.iter().map(|(id, b)| (id.0, b.clone())).collect(),
            )
        });
        self.write_op(|db| {
            db.execute(
                "INSERT INTO instances(id,plan,owner,lineage,created_batch) VALUES(?,?,?,?,?)",
                params![
                    instance.id.as_bytes(),
                    instance.plan.0,
                    instance.owner.map(|id| *id.as_bytes()),
                    instance.lineage.0,
                    self.instance_batch()?
                ],
            )?;
            for (input, binding) in bindings {
                handles::admit(db, instance, *input, &binding.source)?;
                db.execute(
                    "INSERT INTO bindings(instance,input,payload) VALUES(?,?,?)",
                    params![instance.id.as_bytes(), input.0, encode(binding)?],
                )?;
            }
            Ok(())
        })
    }

    /// Records that another pattern of the lineage created the instance. It runs
    /// its own plan, and a save moves it to that plan's successor (LIFE-15).
    pub fn create_linked(
        &self,
        instance: Instance,
        bindings: &BTreeMap<InputId, Binding>,
    ) -> Result<()> {
        self.create_instance(instance, bindings)?;
        self.write_op(|db| {
            db.execute(
                "INSERT INTO linked_instances(id) VALUES(?)",
                params![instance.id.as_bytes()],
            )?;
            Ok(())
        })
    }

    /// Replaces a checked input on an existing instance.
    pub fn rebind(&self, instance: Id, input: InputId, binding: &Binding) -> Result<()> {
        if matches!(binding.source, Source::Verb(_)) {
            return Err(Error::Format("Handle rebinding requires a fresh capture"));
        }
        self.record_space_change(|| {
            crate::space::replay::Mutation::Bind(*instance.as_bytes(), input.0, binding.clone())
        });
        self.write_op(|db| {
            let prior = db.query(
                "SELECT payload FROM bindings WHERE instance=? AND input=?",
                params![instance.as_bytes(), input.0],
                |r| r.get::<_, Vec<u8>>(0),
            )?;
            let previous = prior.first().map(|bytes|decode::<Binding>(bytes)).transpose()?;
            if let Source::Instance(edge) = &binding.source {
                if previous.is_some_and(|b| !matches!(b.source, Source::Instance(_))) {
                    return Err(Error::Format("Expected an instance input"));
                }
                let child = stored_instance(db,instance)?.ok_or(Error::Format("Unknown instance"))?;
                if child.owner.is_some() || edge.input != input.0 {
                    return Err(Error::Format("Expected a top-level instance input"));
                }
                handles::admit(db,child,input,&binding.source)?;
                db.execute(
                    "INSERT INTO bindings(instance,input,payload) VALUES(?,?,?) ON CONFLICT(instance,input) DO UPDATE SET payload=excluded.payload",
                    params![instance.as_bytes(), input.0, encode(binding)?],
                )?;
                return Ok(());
            }
            let previous = previous.ok_or(Error::Format("Unknown instance input"))?;
            if matches!(previous.source, Source::Instance(_) | Source::Verb(_)) {
                return Err(Error::Format("Captured input is immutable"));
            }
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
            let previous = values.remove(&owner);
            let next = handler(owner, previous.as_ref().unwrap_or(default))?;
            crate::binding::files::change_values(
                db,
                previous.as_ref().map(|p| &p.value),
                [&next.value],
            )?;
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

    /// Records which installed page pays for a materialized field and the
    /// declaration its next save must compare. All partitions share this row.
    pub fn record_part(
        &self,
        owner: Id,
        site: SiteId,
        lineage: LineageId,
        instance: [u8; 32],
        child: LineageId,
    ) -> Result<()> {
        self.write_op(|db|{
            db.execute("INSERT OR IGNORE INTO part_owners(owner,site,lineage,instance,child) VALUES(?,?,?,?,?)",
                params![owner.as_bytes(),site.0,lineage.0,instance,child.0])?;
            Ok(())
        })
    }

    /// The inverse index of edit histories that must leave with the owner.
    pub fn own_text(&self, owner: Id, field: crate::sequencer::text::Field) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT OR IGNORE INTO owner_text(owner,lineage,relation,row_id) VALUES(?,?,?,?)",
                params![
                    owner.as_bytes(),
                    field.relation.lineage.0,
                    field.relation.relation.0,
                    field.row
                ],
            )?;
            Ok(())
        })
    }

    /// Removes the state and descendant instances of a deleted owner.
    pub fn remove_owned(&self, owner: Id) -> Result<()> {
        self.record_space_change(|| crate::space::replay::Mutation::Remove(*owner.as_bytes()));
        self.write_op(|db| {
            let mut pending = vec![owner];
            while let Some(id) = pending.pop() {
                for payload in db.query(
                    "SELECT payload FROM owner_state WHERE owner=?",
                    [id.as_bytes()],
                    |r| r.get::<_, Vec<u8>>(0),
                )? {
                    let prior: Labeled = decode(&payload)?;
                    crate::binding::files::change_values(db, [&prior.value], [])?;
                }
                for (relation, row) in db.query(
                    "SELECT lineage,relation,row_id FROM owner_text WHERE owner=?",
                    [id.as_bytes()],
                    |r| {
                        Ok((
                            RelationKey {
                                lineage: LineageId(r.get(0)?),
                                relation: commonfabric_core_ir::plan::RelationId(r.get(1)?),
                            },
                            r.get(2)?,
                        ))
                    },
                )? {
                    crate::sequencer::text::remove(db, relation, row)?;
                }
                db.execute("DELETE FROM part_owners WHERE owner=?", [id.as_bytes()])?;
                db.execute("DELETE FROM owner_text WHERE owner=?", [id.as_bytes()])?;
                db.execute("DELETE FROM owner_state WHERE owner=?", [id.as_bytes()])?;
                for child in db.query(
                    "SELECT id FROM instances WHERE owner=?",
                    [id.as_bytes()],
                    |row| row.get::<_, [u8; 32]>(0),
                )? {
                    upgrade::retire(db, Id::from_bytes(child), self.instance_batch()?)?;
                    db.execute("DELETE FROM captured_verbs WHERE child=?", [child])?;
                    db.execute("DELETE FROM bindings WHERE instance=?", [child])?;
                    db.execute("DELETE FROM instance_labels WHERE instance=?", [child])?;
                    db.execute("DELETE FROM linked_instances WHERE id=?", [child])?;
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
    read_window(db, prefix, arguments, ids, |_, row| {
        decode(&row.get::<_, Vec<u8>>(1)?)
    })
}

fn read_window<T>(
    db: &Database,
    prefix: &str,
    arguments: &[&dyn ToSql],
    ids: &[Id],
    value: impl Fn(Id, &rusqlite::Row<'_>) -> Result<T>,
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
            let id = Id::from_bytes(row.get(0)?);
            rows.insert(id, value(id, row)?);
            Ok(true)
        })?;
    }
    Ok(rows)
}

fn stored_instance(db: &Database, id: Id) -> Result<Option<Instance>> {
    Ok(db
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

fn state(db: &Database, key: StateKey<'_>, owners: &[Id]) -> Result<BTreeMap<Id, Labeled>> {
    window(
        db,
        "SELECT owner,payload FROM owner_state WHERE site=? AND lineage=? AND partition=? AND owner",
        params![key.site.0, key.lineage.0, key.partition],
        owners,
    )
}

impl Snapshot<'_> {
    /// Check a retry before admitting another designation batch.
    pub fn root_event_matches(
        &self,
        actor: crate::events::PrincipalId,
        event: &[u8],
        id: Id,
    ) -> Result<Option<bool>> {
        Ok(self
            .db()
            .query(
                "SELECT instance FROM root_events WHERE actor=? AND event=?",
                params![actor.0, event],
                |r| Ok(r.get::<_, Option<[u8; 32]>>(0)? == Some(*id.as_bytes())),
            )?
            .pop())
    }

    /// A designation survives removal as evidence that the root was made.
    pub fn has_root_event(&self) -> Result<bool> {
        Ok(!self
            .db()
            .query("SELECT 1 FROM root_events LIMIT 1", [], |_| Ok(()))?
            .is_empty())
    }

    /// Reads the designation and its instance in the same snapshot.
    pub fn root_instance(&self) -> Result<Option<Instance>> {
        match self
            .db()
            .query(
                "SELECT instance FROM space_root WHERE instance IS NOT NULL",
                [],
                |row| row.get::<_, [u8; 32]>(0),
            )?
            .pop()
        {
            Some(id) => self.instance(Id::from_bytes(id)),
            None => Ok(None),
        }
    }

    /// Returns the installed identity without evaluating any input.
    pub fn instance(&self, id: Id) -> Result<Option<Instance>> {
        let db = self.db();
        if let Some(row) = db.instances.borrow().rows.get(&id) {
            return Ok(Some(*row));
        }
        let row = stored_instance(db, id)?;
        if db.reader_snapshot()
            && let Some(instance) = row
        {
            // A projection can visit the same instances again in a different
            // order. Keep their identities together until the snapshot changes.
            let mut saved = db.instances.borrow_mut();
            if saved.rows.len() == INSTANCE_CACHE_ROWS {
                saved.rows.clear();
            }
            saved.rows.insert(id, instance);
        }
        Ok(row)
    }

    /// Returns which of `ids` are instances of this space.
    pub fn held_instances(&self, ids: &[Id]) -> Result<BTreeSet<Id>> {
        let prefix = "SELECT id FROM instances WHERE id";
        let held = read_window(self.db(), prefix, &[], ids, |_, _| Ok(()))?;
        Ok(held.into_keys().collect())
    }

    /// The physical owners beside the configured instance, including retained
    /// rows of instances that no longer participate in the live directory.
    pub fn other_instance_owners(
        &self,
        lineage: LineageId,
        instance: [u8; 32],
    ) -> Result<BTreeSet<[u8; 32]>> {
        let mut others = BTreeSet::new();
        self.db().scan(
            "SELECT id FROM instances WHERE lineage=? AND owner IS NULL AND id<>?",
            [lineage.0, instance],
            |row| {
                others.insert(row.get(0)?);
                Ok(true)
            },
        )?;
        Ok(others)
    }

    /// Reads the installed inputs of one instance.
    pub fn bindings(&self, id: Id) -> Result<BTreeMap<InputId, Binding>> {
        let db = self.db();
        if let Some((owner, inputs)) = &db.instances.borrow().inputs
            && *owner == id
        {
            crate::binding::check_wanted()?;
            return Ok(inputs.clone());
        }
        let mut bindings = BTreeMap::new();
        let mut bytes = 0usize;
        db.scan(
            "SELECT input,payload FROM bindings WHERE instance=?",
            [id.as_bytes()],
            |row| {
                let payload = row.get::<_, Vec<u8>>(1)?;
                bytes = bytes.saturating_add(payload.len());
                bindings.insert(InputId(row.get(0)?), decode(&payload)?);
                Ok(true)
            },
        )?;
        // Sibling subscriptions often plan the same instance. Retain at
        // most one small input map, regardless of the number of identities.
        if bindings.len() <= 32 && bytes <= 4096 && db.instances.borrow().rows.contains_key(&id) {
            db.instances.borrow_mut().inputs = Some((id, bindings.clone()));
        }
        Ok(bindings)
    }

    /// Reads only materialized state for the supplied owners.
    pub fn owned_state(&self, key: StateKey<'_>, owners: &[Id]) -> Result<BTreeMap<Id, Labeled>> {
        state(self.db(), key, owners)
    }

    /// The application columns that actually have rows. A save compares
    /// their declarations across every reader's partition.
    pub fn stored_parts(&self, lineage: LineageId) -> Result<BTreeSet<LineageId>> {
        self.db()
            .query(
                "SELECT DISTINCT child FROM part_owners WHERE lineage=?",
                [lineage.0],
                |r| Ok(LineageId(r.get(0)?)),
            )
            .map(|parts| parts.into_iter().collect())
    }

    /// Lists the lineages with durable state in a reserved partition.
    pub fn state_lineages(&self, partition: &[u8]) -> Result<Vec<LineageId>> {
        self.db().query(
            "SELECT DISTINCT lineage FROM owner_state WHERE partition=? ORDER BY lineage",
            [partition],
            |r| Ok(LineageId(r.get(0)?)),
        )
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
                "INSERT OR IGNORE INTO pattern_refs(payload) VALUES(?)",
                [&payload],
            )?;
            db.query(
                "SELECT id FROM pattern_refs WHERE payload=?",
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
                "SELECT payload FROM pattern_refs WHERE id=?",
                [slot],
                |row| row.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|bytes| decode(&bytes))
            .transpose()
    }
}

impl PatternReference {
    /// Binds a reviewed action to the entire portable value, including suppliers.
    pub fn digest(&self) -> Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        Ok(Sha256::digest(encode(self)?).into())
    }
}

impl Writer<'_> {
    pub fn pattern_reference(&self, slot: i64) -> Result<Option<PatternReference>> {
        self.db()
            .query("SELECT payload FROM pattern_refs WHERE id=?", [slot], |r| {
                r.get::<_, Vec<u8>>(0)
            })?
            .pop()
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    /// Records an admitted location separately from the interned value.
    pub fn place_pattern(
        &self,
        event: &crate::events::AdmittedEvent,
        slot: i64,
        label: LabelClassId,
    ) -> Result<()> {
        let destination = Id::from_bytes(event.target().instance);
        self.write_op(|db| {
            db.execute(
                "INSERT INTO pattern_gestures VALUES(?,?,?)",
                params![destination.as_bytes(), event.principal().0, event.ingress()],
            )?;
            if db.execute(
                "INSERT INTO pattern_installs SELECT ?,id,? FROM pattern_refs WHERE id=?
                ON CONFLICT(destination) DO UPDATE SET slot=excluded.slot,label=excluded.label",
                params![destination.as_bytes(), label, slot],
            )? != 1
            {
                return Err(Error::Format("Unknown pattern reference"));
            }
            Ok(())
        })
    }

    pub fn label_instance(&self, instance: Id, label: LabelClassId) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Label(*instance.as_bytes(), label)
        });
        self.write_op(|db| {
            db.execute(
                "INSERT INTO instance_labels VALUES(?,?)",
                params![instance.as_bytes(), label],
            )?;
            Ok(())
        })
    }

    /// Registers the first installation or checks an already recognized version.
    pub fn register_pattern(&self, reference: &PatternReference) -> Result<()> {
        let hash = PlanHash(reference.hash);
        if self.current_pattern(reference)? != hash || !self.has_plan(hash)? {
            return Err(Error::Format("Unexpected installed pattern"));
        }
        self.write_op(|db| {
            if db.execute(
                "INSERT OR IGNORE INTO pattern_versions VALUES(?,?,0)",
                params![reference.lineage, reference.hash],
            )? == 1
            {
                self.register_reference_home(reference.home, reference.lineage)?;
            }
            Ok(())
        })
    }

    /// Returns the inputs an upgrade must preserve, including partial bindings.
    pub fn bound_inputs(&self, lineage: LineageId) -> Result<std::collections::BTreeSet<InputId>> {
        let mut inputs = std::collections::BTreeSet::new();
        self.db()
            .scan("SELECT payload FROM pattern_refs", [], |row| {
                let reference: PatternReference = decode(&row.get::<_, Vec<u8>>(0)?)?;
                if reference.lineage == lineage.0 {
                    inputs.extend(reference.inputs.into_keys().map(InputId));
                }
                Ok(true)
            })?;
        Ok(inputs)
    }

    /// A local save need not have a pattern reference registered.
    pub fn registered_pattern(&self, lineage: LineageId) -> Result<bool> {
        Ok(!self
            .db()
            .query(
                "SELECT 1 FROM pattern_versions WHERE lineage=? LIMIT 1",
                [lineage.0],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// Advances only along a host-verified chain of compatible upgrades.
    pub fn advance_pattern(
        &self,
        lineage: LineageId,
        previous: Option<PlanHash>,
        hash: PlanHash,
    ) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Pattern(lineage.0, previous.map(|h| h.0), hash.0)
        });
        self.write_op(|db| {
            let current = db.query(
                "SELECT hash,revision FROM pattern_versions WHERE lineage=? ORDER BY revision DESC LIMIT 1",
                [lineage.0],
                |r|Ok((PlanHash(r.get(0)?),r.get::<_,i64>(1)?)),
            )?.pop();
            if current.map(|v| v.0) != previous || !self.has_plan(hash)? {
                return Err(Error::Format("Unexpected pattern version"));
            }
            db.execute(
                "INSERT INTO pattern_versions VALUES(?,?,?)",
                params![lineage.0,hash.0,current.map_or(0,|v|v.1+1)],
            )?;
            Ok(())
        })
    }
}

const EXISTENCE: &str = "SELECT label FROM instance_labels WHERE instance=?";

impl Store {
    /// Reads the current existence class in one statement on the store's
    /// read connection. This lookup needs no relation layout.
    pub fn instance_label(&self, instance: Id) -> Result<Option<LabelClassId>> {
        if self.copied().is_some() {
            return self.read_accounted(|snapshot| snapshot.instance_label(instance));
        }
        let (label, work) = self.with_reader(|reader| {
            reader.query_metadata(|db| {
                Ok(db
                    .query(EXISTENCE, [instance.as_bytes()], |row| row.get(0))?
                    .pop())
            })
        })?;
        self.add_work(work);
        Ok(label)
    }
}

impl Snapshot<'_> {
    pub fn placed_pattern(&self, destination: Id) -> Result<Option<(i64, LabelClassId)>> {
        Ok(self
            .db()
            .query(
                "SELECT slot,label FROM pattern_installs WHERE destination=?",
                [destination.as_bytes()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .pop())
    }

    pub fn instance_label(&self, instance: Id) -> Result<Option<LabelClassId>> {
        // Keep only the class number. Each reader resolves it against its
        // dictionary and checks its own access to the instance.
        let db = self.db();
        if let Some((id, class)) = db.instances.borrow().existence
            && id == instance
        {
            crate::binding::check_wanted()?;
            return Ok(class);
        }
        let class = db
            .query(EXISTENCE, [instance.as_bytes()], |r| r.get(0))?
            .pop();
        if db.reader_snapshot() {
            db.instances.borrow_mut().existence = Some((instance, class));
        }
        Ok(class)
    }

    pub fn current_pattern(&self, reference: &PatternReference) -> Result<PlanHash> {
        current_pattern(self.db(), reference)
    }
}

impl Writer<'_> {
    pub fn current_pattern(&self, reference: &PatternReference) -> Result<PlanHash> {
        current_pattern(self.db(), reference)
    }
}

/// An unknown version cannot displace a space's current installation.
fn current_pattern(db: &Database, reference: &PatternReference) -> Result<PlanHash> {
    let current = db
        .query(
            "SELECT hash FROM pattern_versions WHERE lineage=? ORDER BY revision DESC LIMIT 1",
            [reference.lineage],
            |r| Ok(PlanHash(r.get(0)?)),
        )?
        .pop();
    if let Some(hash) = current {
        if db
            .query(
                "SELECT 1 FROM pattern_versions WHERE lineage=? AND hash=?",
                params![reference.lineage, reference.hash],
                |_| Ok(()),
            )?
            .is_empty()
        {
            return Err(Error::Format("Pattern requires an upgrade"));
        }
        Ok(hash)
    } else {
        Ok(PlanHash(reference.hash))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_legacy_trigger_does_not_stand_in_for_a_missing_index() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("space");
        let mut store = Store::open(&path)?;
        store.prepare_instances()?;
        rusqlite::Connection::open(&path)?.execute_batch(
            "DROP INDEX instances_lineage;
             CREATE TRIGGER upgrade_instances AFTER INSERT ON instances BEGIN SELECT 1; END",
        )?;
        store.prepare_instances()?;
        let names = store.db().query(
            "SELECT name FROM sqlite_schema WHERE name IN ('instances_lineage','upgrade_instances')",
            [],
            |row| row.get::<_, String>(0),
        )?;
        assert_eq!(names, ["instances_lineage"]);
        Ok(())
    }

    #[test]
    fn migrating_an_owned_instance_leaves_its_creation_batch_unknown() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("space");
        let mut store = Store::open(&path)?;
        store.prepare_instances()?;
        let db = rusqlite::Connection::open(&path)?;
        db.execute_batch(
            "ALTER TABLE linked_instances DROP COLUMN moved_batch;
             ALTER TABLE instances DROP COLUMN created_batch;
             INSERT INTO instances(id,plan,owner,lineage)
             VALUES(zeroblob(32),zeroblob(32),zeroblob(32),zeroblob(32))",
        )?;
        drop(db);
        store.prepare_instances()?;
        assert_eq!(
            store.read(|s| s.row_owned_at(Id::from_bytes([0; 32]), 0))?,
            None
        );
        Ok(())
    }

    #[test]
    fn roots_are_installed_once_no_write_would_change_them() -> Result<()> {
        let owner = Some(crate::events::PrincipalId([1; 32]));
        let mut store = Store::open_in_memory()?;
        store.prepare_instances()?;
        let first = Instance {
            id: Id::from_bytes([2; 32]),
            plan: PlanHash([3; 32]),
            lineage: LineageId([4; 32]),
            owner: None,
        };
        let install = |store: &mut Store, owner, row: Instance| {
            store.write(|w| {
                w.initialize_root(owner)?;
                w.install_root_candidate(row)
            })
        };
        assert!(!store.roots_installed(None, &[])?);
        install(&mut store, None, first)?;
        assert!(store.roots_installed(None, &[first])?);
        // A founder that was unknown before is still recorded.
        assert!(!store.roots_installed(owner, &[first])?);
        install(&mut store, owner, first)?;
        assert!(store.roots_installed(owner, &[first])?);

        let upgraded = Instance {
            plan: PlanHash([5; 32]),
            ..first
        };
        assert!(!store.roots_installed(owner, &[upgraded])?);
        // Installing a second instance moves its whole lineage to the plan.
        let second = Instance {
            id: Id::from_bytes([6; 32]),
            ..upgraded
        };
        assert!(!store.roots_installed(owner, &[first, second])?);
        install(&mut store, owner, second)?;
        assert!(store.roots_installed(owner, &[upgraded, second])?);
        assert!(!store.roots_installed(owner, &[first])?);
        Ok(())
    }

    #[test]
    fn a_stored_row_link_must_consume_the_whole_binding() {
        let binding = Binding {
            source: Source::Reference(Link {
                instance: [1; 32],
                relation: 2,
                row: [3; 32],
                field: 4,
                label: 0,
                supplier: 0,
                writable: false,
            }),
            fields: [(5, 4)].into(),
            allow_skip: false,
        };
        let mut bytes = encode(&binding).unwrap();
        assert_eq!(decode::<Binding>(&bytes).unwrap(), binding);
        assert!(decode::<Binding>(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(decode::<Binding>(&bytes).is_err());

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("space");
        let mut store = Store::open(&path).unwrap();
        store.prepare_instances().unwrap();
        let lineage = LineageId([6; 32]);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute(
            "INSERT INTO instances(id,plan,owner,lineage) VALUES(zeroblob(32),zeroblob(32),NULL,?)",
            [lineage.0],
        )
        .unwrap();
        db.execute("INSERT INTO bindings VALUES(zeroblob(32),1,?)", [bytes])
            .unwrap();
        let fits =
            || store.read(|s| s.retained_bindings_fit(lineage, &Default::default(), |_| Ok(true)));
        assert!(!fits().unwrap());
        db.execute("DROP TABLE bindings", []).unwrap();
        assert!(matches!(fits(), Err(Error::Sqlite(_))));
    }
}
