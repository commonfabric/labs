//! Durable collection occurrences and state bound to their owners.

use commonfabric_core_ir::identity::{Cause, Id, Partition, SiteId, SpaceIdentity};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

const ORDER_HEAD_BYTES: usize = 8;
const MAX_ORDER_BYTES: usize = 96;

type Result<T> = std::result::Result<T, Error>;

/// A collection operation could not be applied.
#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    Missing,
    Order,
    InvalidIdentity,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(e) => write!(f, "Collection storage failed: {e}"),
            Self::Missing => f.write_str("Unknown collection member or row"),
            Self::Order => f.write_str("Unable to allocate an order key between those occurrences"),
            Self::InvalidIdentity => f.write_str("Invalid stored collection identifier"),
        }
    }
}

impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

/// The independently addressable occurrence of a stored target.
#[derive(Debug, Eq, PartialEq)]
pub struct Member {
    pub occurrence: Id,
    pub target: Id,
    pub order: Vec<u8>,
}

/// The two neighbors that bound a position within one collection.
#[derive(Clone, Copy, Default)]
pub struct Between {
    pub before: Option<Id>,
    pub after: Option<Id>,
}

/// Row or occurrence whose lifetime this state follows.
#[derive(Clone, Copy)]
pub enum StateOwner {
    Row(Id),
    Occurrence(Id),
}

/// Declares that an occurrence or ordinary external reference keeps the row alive.
#[derive(Clone)]
pub struct Collection<'a> {
    space: &'a str,
    id: Id,
}

/// Creates the durable collection tables used by transaction-bound operations.
pub fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS crr_collection_entities (
            space TEXT NOT NULL, id TEXT NOT NULL, owner TEXT, body BLOB NOT NULL,
            PRIMARY KEY(space,id)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_collection_members (
            space TEXT NOT NULL, collection TEXT NOT NULL, id TEXT NOT NULL, target TEXT NOT NULL,
            order_key BLOB NOT NULL,
            PRIMARY KEY(space,id), UNIQUE(space,collection,order_key),
            FOREIGN KEY(space,target) REFERENCES crr_collection_entities(space,id)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS crr_collection_target ON crr_collection_members(space,target);
        CREATE TABLE IF NOT EXISTS crr_collection_references (
            space TEXT NOT NULL, reference TEXT NOT NULL, target TEXT NOT NULL,
            PRIMARY KEY(space,reference),
            FOREIGN KEY(space,target) REFERENCES crr_collection_entities(space,id)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS crr_collection_reference_target ON crr_collection_references(space,target);
        CREATE TABLE IF NOT EXISTS crr_collection_state (
            space TEXT NOT NULL, id TEXT NOT NULL, owner_kind INTEGER NOT NULL CHECK(owner_kind IN (0,1)),
            owner_id TEXT NOT NULL, body BLOB NOT NULL,
            PRIMARY KEY(space,id)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS crr_collection_state_owner
            ON crr_collection_state(space,owner_kind,owner_id);
    ")?;
    Ok(())
}

impl<'a> Collection<'a> {
    /// Binds one collection to the already authorized space.
    pub fn new(space: &'a str, id: Id) -> Self {
        Self { space, id }
    }

    /// Creates a row owned by this collection, before its first occurrence.
    pub fn create_row(&self, tx: &Transaction<'_>, target: Id, body: &[u8]) -> Result<()> {
        tx.execute(
            "INSERT INTO crr_collection_entities VALUES(?,?,?,?)",
            params![self.space, target.to_string(), self.id.to_string(), body],
        )?;
        Ok(())
    }

    /// Appends an occurrence at the collection tail.
    pub fn append(
        &self,
        tx: &Transaction<'_>,
        mint: &SpaceIdentity,
        ingress: u64,
        ordinal: u64,
        target: Id,
    ) -> Result<Id> {
        let last = tx.query_row(
            "SELECT id FROM crr_collection_members WHERE space=? AND collection=? ORDER BY order_key DESC LIMIT 1",
            params![self.space,self.id.to_string()], |row| row.get::<_,String>(0),
        ).optional()?.map(parse).transpose()?;
        self.insert(
            tx,
            mint,
            ingress,
            ordinal,
            target,
            Between {
                before: last,
                after: None,
            },
        )
    }

    /// Inserts an occurrence at a position bounded by neighboring members.
    pub fn insert(
        &self,
        tx: &Transaction<'_>,
        mint: &SpaceIdentity,
        ingress: u64,
        ordinal: u64,
        target: Id,
        between: Between,
    ) -> Result<Id> {
        if !entity_exists(tx, self.space, target)? {
            return Err(Error::Missing);
        }
        let order = self.order(tx, between)?;
        let occurrence = mint.mint(&Cause::Occurrence {
            collection: self.id,
            ingress,
            ordinal,
        });
        tx.execute(
            "INSERT INTO crr_collection_members VALUES(?,?,?,?,?)",
            params![
                self.space,
                self.id.to_string(),
                occurrence.to_string(),
                target.to_string(),
                order
            ],
        )?;
        Ok(occurrence)
    }

    /// Moves an existing occurrence without replacing its identity or state.
    pub fn move_between(&self, tx: &Transaction<'_>, id: Id, between: Between) -> Result<()> {
        if between.before == Some(id) || between.after == Some(id) {
            return Err(Error::Order);
        }
        let key = self.order(tx, between)?;
        let changed = tx.execute(
            "UPDATE crr_collection_members SET order_key=? WHERE space=? AND collection=? AND id=?",
            params![key, self.space, self.id.to_string(), id.to_string()],
        )?;
        if changed == 0 {
            return Err(Error::Missing);
        }
        Ok(())
    }

    /// Removes one occurrence and reclaims its target only if it owns the last reference.
    pub fn remove(&self, tx: &mut Transaction<'_>, id: Id) -> Result<bool> {
        let tx = tx.savepoint()?;
        let target: Option<String> = tx.query_row(
            "DELETE FROM crr_collection_members WHERE space=? AND collection=? AND id=? RETURNING target",
            params![self.space,self.id.to_string(),id.to_string()], |row| row.get(0),
        ).optional()?;
        let Some(target) = target else {
            return Err(Error::Missing);
        };
        tx.execute(
            "DELETE FROM crr_collection_state WHERE space=? AND owner_kind=1 AND owner_id=?",
            params![self.space, id.to_string()],
        )?;
        let deleted = tx.execute(
            "DELETE FROM crr_collection_entities WHERE space=?1 AND id=?2 AND owner=?3
                 AND NOT EXISTS(SELECT 1 FROM crr_collection_members WHERE space=?1 AND target=?2)
                 AND NOT EXISTS(SELECT 1 FROM crr_collection_references WHERE space=?1 AND target=?2)",
            params![self.space,target,self.id.to_string()],
        )? != 0;
        if deleted {
            tx.execute(
                "DELETE FROM crr_collection_state WHERE space=? AND owner_kind=0 AND owner_id=?",
                params![self.space, target],
            )?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Reads only a window of occurrence references from the order index.
    pub fn members(&self, tx: &Transaction<'_>, limit: u32) -> Result<Vec<Member>> {
        let mut sql = tx.prepare(
            "SELECT id,target,order_key FROM crr_collection_members
             WHERE space=? AND collection=? ORDER BY order_key LIMIT ?",
        )?;
        let mut rows = sql.query(params![self.space, self.id.to_string(), limit])?;
        let mut members = vec![];
        while let Some(row) = rows.next()? {
            members.push(Member {
                occurrence: parse(row.get(0)?)?,
                target: parse(row.get(1)?)?,
                order: row.get(2)?,
            });
        }
        Ok(members)
    }

    fn order(&self, tx: &Transaction<'_>, between: Between) -> Result<Vec<u8>> {
        let seek = |id: Id| -> Result<Vec<u8>> {
            tx.query_row("SELECT order_key FROM crr_collection_members WHERE space=? AND collection=? AND id=?",
                params![self.space,self.id.to_string(),id.to_string()], |row| row.get(0))
                .optional()?.ok_or(Error::Missing)
        };
        let low = between.before.map(seek).transpose()?;
        let high = between.after.map(seek).transpose()?;
        let key = order_key(low.as_deref(), high.as_deref())?;
        let occupied = tx.query_row("SELECT 1 FROM crr_collection_members WHERE space=? AND collection=? AND order_key=?",
             params![self.space,self.id.to_string(),key], |row| row.get::<_,i64>(0)).optional()?.is_some();
        if occupied {
            return Err(Error::Order);
        }
        Ok(key)
    }
}

/// Records a reference that outlives any one collection occurrence.
pub fn pin_reference(tx: &Transaction<'_>, space: &str, reference: Id, target: Id) -> Result<()> {
    if !entity_exists(tx, space, target)? {
        return Err(Error::Missing);
    }
    tx.execute(
        "INSERT INTO crr_collection_references VALUES(?,?,?)",
        params![space, reference.to_string(), target.to_string()],
    )?;
    Ok(())
}

/// Stores the first authored state or updates its existing immutable owner slot.
pub fn put_owned_state(
    tx: &Transaction<'_>,
    space: &str,
    mint: &SpaceIdentity,
    owner: StateOwner,
    site: SiteId,
    user: Option<&[u16]>,
    body: &[u8],
) -> Result<Id> {
    let (kind, owner) = match owner {
        StateOwner::Row(row) => {
            if !entity_exists(tx, space, row)? {
                return Err(Error::Missing);
            }
            (0, row)
        }
        StateOwner::Occurrence(occurrence) => {
            let exists = tx
                .query_row(
                    "SELECT 1 FROM crr_collection_members WHERE space=? AND id=?",
                    params![space, occurrence.to_string()],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .is_some();
            if !exists {
                return Err(Error::Missing);
            }
            (1, occurrence)
        }
    };
    let partition = user.map_or(Partition::Space, Partition::User);
    let state = mint.mint(&Cause::State {
        owner,
        site,
        partition,
    });
    let changed = tx.execute(
        "INSERT INTO crr_collection_state VALUES(?,?,?,?,?)
        ON CONFLICT(space,id) DO UPDATE SET body=excluded.body
        WHERE owner_kind=excluded.owner_kind AND owner_id=excluded.owner_id",
        params![space, state.to_string(), kind, owner.to_string(), body],
    )?;
    if changed != 1 {
        return Err(Error::InvalidIdentity);
    }
    Ok(state)
}

/// Reads an existing state record or leaves the caller to use declared defaults.
pub fn owned_state(tx: &Transaction<'_>, space: &str, id: Id) -> Result<Option<Vec<u8>>> {
    Ok(tx
        .query_row(
            "SELECT body FROM crr_collection_state WHERE space=? AND id=?",
            params![space, id.to_string()],
            |row| row.get(0),
        )
        .optional()?)
}

fn entity_exists(tx: &Transaction<'_>, space: &str, id: Id) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_collection_entities WHERE space=? AND id=?)",
        params![space, id.to_string()],
        |row| row.get(0),
    )?)
}

fn parse(text: String) -> Result<Id> {
    text.parse().map_err(|_| Error::InvalidIdentity)
}

fn order_key(lower: Option<&[u8]>, mut upper: Option<&[u8]>) -> Result<Vec<u8>> {
    if matches!((lower,upper), (Some(lower),Some(upper)) if lower >= upper) {
        return Err(Error::Order);
    }
    let head = |key: &[u8]| {
        key.get(..ORDER_HEAD_BYTES)?
            .try_into()
            .ok()
            .map(u64::from_be_bytes)
    };
    let chosen = match (lower, upper) {
        (None, None) => Some(1_u64 << 63),
        (Some(left), None) => head(left).and_then(|head| head.checked_add(1)),
        (None, Some(right)) => head(right).and_then(|head| head.checked_sub(1)),
        (Some(left), Some(right)) => head(left)
            .zip(head(right))
            .and_then(|(low, high)| (high.saturating_sub(low) > 1).then(|| low + (high - low) / 2)),
    };
    if let Some(head) = chosen {
        return Ok(head.to_be_bytes().to_vec());
    }
    let upper_bound = upper;
    let mut key = Vec::new();
    for index in 0..MAX_ORDER_BYTES {
        let low = lower
            .and_then(|bytes| bytes.get(index))
            .copied()
            .unwrap_or(0);
        let high = upper
            .and_then(|bytes| bytes.get(index))
            .copied()
            .unwrap_or(255);
        if high.saturating_sub(low) > 1 {
            key.push(low + (high - low) / 2);
            key.resize(key.len().max(ORDER_HEAD_BYTES), 0);
            if lower.is_none_or(|lower| lower < key.as_slice())
                && upper_bound.is_none_or(|upper| key.as_slice() < upper)
            {
                return Ok(key);
            }
            return Err(Error::Order);
        }
        if high > low {
            upper = None;
        }
        key.push(low);
    }
    Err(Error::Order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn created(mint: &SpaceIdentity, ingress: u64) -> Id {
        mint.mint(&Cause::Created {
            ingress,
            site: SiteId([7; 32]),
            ordinal: 0,
        })
    }

    #[test]
    fn duplicates_reorder_and_owned_state_have_independent_identity() {
        let mint = SpaceIdentity::new(&[11; 32]);
        let list = Collection::new("main", created(&mint, 1));
        let foreign = Collection::new("main", created(&mint, 2));
        let target = created(&mint, 3);
        let other = created(&mint, 4);
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        install_schema(&db).unwrap();
        let mut tx = db.transaction().unwrap();
        list.create_row(&tx, target, b"own").unwrap();
        foreign.create_row(&tx, other, b"external").unwrap();
        let a = list.append(&tx, &mint, 5, 0, target).unwrap();
        let b = list.append(&tx, &mint, 5, 1, target).unwrap();
        let x = list
            .insert(
                &tx,
                &mint,
                5,
                2,
                other,
                Between {
                    before: Some(a),
                    after: Some(b),
                },
            )
            .unwrap();
        assert_ne!(a, b);
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM crr_collection_state", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
        let state = put_owned_state(
            &tx,
            "main",
            &mint,
            StateOwner::Occurrence(b),
            SiteId([3; 32]),
            Some(&[97]),
            b"open",
        )
        .unwrap();
        let row_state = put_owned_state(
            &tx,
            "main",
            &mint,
            StateOwner::Row(target),
            SiteId([3; 32]),
            Some(&[97]),
            b"owned",
        )
        .unwrap();
        let before = list.members(&tx, 3).unwrap();
        assert_eq!(
            before.iter().map(|m| m.occurrence).collect::<Vec<_>>(),
            [a, x, b]
        );
        list.move_between(
            &tx,
            b,
            Between {
                before: None,
                after: Some(a),
            },
        )
        .unwrap();
        let after = list.members(&tx, 3).unwrap();
        assert_eq!(
            after.iter().map(|m| m.occurrence).collect::<Vec<_>>(),
            [b, a, x]
        );
        assert_eq!(&after[1..], &before[..2]);
        assert_eq!(
            owned_state(&tx, "main", state).unwrap(),
            Some(b"open".to_vec())
        );
        assert!(!list.remove(&mut tx, a).unwrap());
        assert!(entity_exists(&tx, "main", target).unwrap());
        assert!(list.remove(&mut tx, b).unwrap());
        assert_eq!(owned_state(&tx, "main", state).unwrap(), None);
        assert_eq!(owned_state(&tx, "main", row_state).unwrap(), None);
        assert!(!list.remove(&mut tx, x).unwrap());
        assert!(entity_exists(&tx, "main", other).unwrap());
        assert!(matches!(
            list.move_between(&tx, x, Between::default()),
            Err(Error::Missing)
        ));
    }

    #[test]
    fn registered_references_prevent_owned_row_reclamation() {
        let mint = SpaceIdentity::new(&[19; 32]);
        let list = Collection::new("space", created(&mint, 1));
        let target = created(&mint, 2);
        let mut db = Connection::open_in_memory().unwrap();
        install_schema(&db).unwrap();
        let mut tx = db.transaction().unwrap();
        list.create_row(&tx, target, b"protected").unwrap();
        let member = list.append(&tx, &mint, 3, 0, target).unwrap();
        pin_reference(&tx, "space", created(&mint, 7), target).unwrap();
        assert!(!list.remove(&mut tx, member).unwrap());
        assert!(entity_exists(&tx, "space", target).unwrap());
    }

    #[test]
    fn user_state_survives_reopen_and_is_collected_with_its_row() {
        let directory =
            std::env::temp_dir().join(format!("row-collection-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let scratch = Cleanup(directory);
        let path = scratch.0.join("collection.sqlite");
        let mint = SpaceIdentity::new(&[23; 32]);
        let list = Collection::new("space", created(&mint, 1));
        let row = created(&mint, 2);
        let site = SiteId([4; 32]);
        let (member, alice_state, bob_state) = {
            let mut db = Connection::open(&path).unwrap();
            install_schema(&db).unwrap();
            let tx = db.transaction().unwrap();
            list.create_row(&tx, row, b"row").unwrap();
            let member = list.append(&tx, &mint, 3, 0, row).unwrap();
            let bob_state = mint.mint(&Cause::State {
                owner: row,
                site,
                partition: Partition::User(&[98]),
            });
            assert_eq!(owned_state(&tx, "space", bob_state).unwrap(), None);
            let alice_state = put_owned_state(
                &tx,
                "space",
                &mint,
                StateOwner::Row(row),
                site,
                Some(&[97]),
                b"Alice",
            )
            .unwrap();
            tx.commit().unwrap();
            (member, alice_state, bob_state)
        };
        let mut db = Connection::open(path).unwrap();
        install_schema(&db).unwrap();
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            owned_state(&tx, "space", alice_state).unwrap().as_deref(),
            Some(b"Alice".as_slice())
        );
        assert_eq!(owned_state(&tx, "space", bob_state).unwrap(), None);
        assert_eq!(owned_state(&tx, "other-space", alice_state).unwrap(), None);
        assert!(list.remove(&mut tx, member).unwrap());
        assert_eq!(owned_state(&tx, "space", alice_state).unwrap(), None);
        assert!(matches!(
            put_owned_state(
                &tx,
                "space",
                &mint,
                StateOwner::Row(row),
                site,
                Some(&[97]),
                b"new"
            ),
            Err(Error::Missing)
        ));
    }

    #[test]
    fn ten_thousand_appends_keep_fixed_width_order_keys_and_indexed_windows() {
        let mint = SpaceIdentity::new(&[21; 32]);
        let list = Collection::new("space", created(&mint, 1));
        let target = created(&mint, 2);
        let mut db = Connection::open_in_memory().unwrap();
        install_schema(&db).unwrap();
        let tx = db.transaction().unwrap();
        list.create_row(&tx, target, b"public").unwrap();
        for n in 0..10_000 {
            list.append(&tx, &mint, n + 3, 0, target).unwrap();
        }
        let members = list.members(&tx, 50).unwrap();
        assert_eq!(members.len(), 50);
        assert!(
            members
                .iter()
                .all(|member| member.order.len() == ORDER_HEAD_BYTES)
        );
        assert!(members.windows(2).all(|w| w[0].order < w[1].order));
        let max: i64 = tx.query_row("SELECT MAX(length(order_key)) FROM crr_collection_members WHERE space=? AND collection=?",
            params!["space",list.id.to_string()],|r|r.get(0)).unwrap();
        assert_eq!(max, ORDER_HEAD_BYTES as i64);
    }
}
