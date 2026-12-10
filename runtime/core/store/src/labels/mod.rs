//! Transactional storage for one space's CFC dictionary and trusted facts.

use std::{collections::BTreeMap, fmt};

use commonfabric_core_kernel::{
    Atom, Confidentiality, IntegrityAtom, Label, can_access, is_more_restrictive_cnf,
    make_principal,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// Space-local identifiers for the two components of a label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LabelId {
    space: String,
    confidentiality: i64,
    integrity: i64,
}

impl LabelId {
    /// Rebinds the two persisted identifiers to the space holding the row.
    pub fn from_stored(space: &str, confidentiality: i64, integrity: i64) -> Self {
        Self {
            space: space.to_owned(),
            confidentiality,
            integrity,
        }
    }

    /// Returns the immutable component identifiers to persist beside the row.
    pub fn components(&self) -> (i64, i64) {
        (self.confidentiality, self.integrity)
    }
}

/// A policy and trust-state position used to identify the dictionary view.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Position {
    pub policy: i64,
    pub grant: i64,
}

/// Position-bound label meanings and persisted facts for one space.
pub struct Dictionary {
    space: String,
    confidentiality: BTreeMap<i64, Confidentiality>,
    integrity: BTreeMap<i64, Vec<IntegrityAtom>>,
    policies: BTreeMap<String, LabelId>,
    grants: BTreeMap<String, Vec<Atom>>,
    position: Position,
}

type Result<T> = std::result::Result<T, Error>;

/// A storage failure or an invalid dictionary reference.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    InvalidEncoding(serde_json::Error),
    UnknownLabel,
    UnknownPolicy,
    TemporalAtom,
    WrongSpace,
    JournalMismatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "Label storage failed: {error}"),
            Self::InvalidEncoding(error) => write!(f, "Invalid label encoding: {error}"),
            Self::UnknownLabel => f.write_str("Unknown label identifier"),
            Self::UnknownPolicy => f.write_str("Unknown declared label policy"),
            Self::TemporalAtom => f.write_str("Temporal atoms are stored as row metadata"),
            Self::WrongSpace => f.write_str("Label identifier belongs to a different space"),
            Self::JournalMismatch => {
                f.write_str("Label state does not extend the current restore journal")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::InvalidEncoding(error)
    }
}

/// Installs label schema tables in the caller's database.
pub fn install_schema(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS crr_confidentiality (
            space TEXT NOT NULL,
            id INTEGER NOT NULL CHECK(id > 0),
            meaning BLOB NOT NULL,
            PRIMARY KEY(space, id), UNIQUE(space, meaning)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_integrity (
            space TEXT NOT NULL,
            id INTEGER NOT NULL CHECK(id > 0),
            meaning BLOB NOT NULL,
            PRIMARY KEY(space, id), UNIQUE(space, meaning)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_declared_policy (
            space TEXT NOT NULL,
            name TEXT NOT NULL,
            confidentiality INTEGER NOT NULL,
            integrity INTEGER NOT NULL,
            PRIMARY KEY(space, name),
            FOREIGN KEY(space, confidentiality) REFERENCES crr_confidentiality(space, id),
            FOREIGN KEY(space, integrity) REFERENCES crr_integrity(space, id)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_view_grant (
            space TEXT NOT NULL,
            id TEXT NOT NULL,
            actor TEXT NOT NULL,
            subject TEXT NOT NULL,
            revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0, 1)),
            PRIMARY KEY(space, id)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_label_position (
            space TEXT PRIMARY KEY NOT NULL,
            policy INTEGER NOT NULL DEFAULT 0 CHECK(policy >= 0),
            grant INTEGER NOT NULL DEFAULT 0 CHECK(grant >= 0)
        ) STRICT, WITHOUT ROWID;
    ",
    )?;
    Ok(())
}

/// Interns immutable atemporal components in the row's own write transaction.
pub fn intern(transaction: &Transaction<'_>, space: &str, label: &Label) -> Result<LabelId> {
    let mut conf = label.confidentiality.clone();
    for clause in &mut conf {
        if clause
            .iter()
            .any(|atom| matches!(atom, Atom::Expires(_) | Atom::Ttl(_)))
        {
            return Err(Error::TemporalAtom);
        }
        clause.sort();
        clause.dedup();
    }
    conf.sort();
    conf.dedup();
    let mut integrity = label.integrity.clone();
    integrity.sort();
    integrity.dedup();
    Ok(LabelId {
        space: space.to_owned(),
        confidentiality: intern_component(
            transaction,
            space,
            "crr_confidentiality",
            &serde_json::to_vec(&conf)?,
        )?,
        integrity: intern_component(
            transaction,
            space,
            "crr_integrity",
            &serde_json::to_vec(&integrity)?,
        )?,
    })
}

fn intern_component(
    transaction: &Transaction<'_>,
    space: &str,
    table: &str,
    meaning: &[u8],
) -> Result<i64> {
    transaction.execute(
        &format!(
            "
        INSERT INTO {table}(space,id,meaning)
        SELECT ?1,COALESCE(MAX(id),0)+1,?2 FROM {table} WHERE space=?1
        ON CONFLICT(space,meaning) DO NOTHING"
        ),
        params![space, meaning],
    )?;
    Ok(transaction.query_row(
        &format!("SELECT id FROM {table} WHERE space=?1 AND meaning=?2"),
        params![space, meaning],
        |row| row.get(0),
    )?)
}

/// Installs a verified declaration referring to immutable space-local meanings.
pub fn declare_policy(
    transaction: &Transaction<'_>,
    space: &str,
    name: &str,
    id: &LabelId,
) -> Result<()> {
    if id.space != space {
        return Err(Error::WrongSpace);
    }
    let present = transaction.query_row(
        "
        SELECT
          EXISTS(SELECT 1 FROM crr_confidentiality WHERE space=? AND id=?)
          AND EXISTS(SELECT 1 FROM crr_integrity WHERE space=? AND id=?)",
        params![space, id.confidentiality, space, id.integrity],
        |r| r.get::<_, bool>(0),
    )?;
    if !present {
        return Err(Error::UnknownLabel);
    }
    transaction.execute(
        "INSERT INTO crr_declared_policy(space,name,confidentiality,integrity) VALUES(?,?,?,?)",
        params![space, name, id.confidentiality, id.integrity],
    )?;
    advance(transaction, space, "policy")
}

/// Persists a display fact already validated by the host's evidence admission.
pub fn grant_display(
    transaction: &Transaction<'_>,
    space: &str,
    id: &str,
    actor: &str,
    subject: &str,
) -> Result<()> {
    transaction.execute(
        "INSERT INTO crr_view_grant(space,id,actor,subject) VALUES(?,?,?,?)",
        params![space, id, actor, subject],
    )?;
    advance(transaction, space, "grant")
}

/// Revokes one admitted display fact.
pub fn revoke_display(transaction: &Transaction<'_>, space: &str, id: &str) -> Result<bool> {
    let changed = transaction.execute(
        "UPDATE crr_view_grant SET revoked=1 WHERE space=? AND id=? AND revoked=0",
        params![space, id],
    )? != 0;
    if changed {
        advance(transaction, space, "grant")?;
    }
    Ok(changed)
}

fn advance(transaction: &Transaction<'_>, space: &str, semantic_clock: &str) -> Result<()> {
    transaction.execute(
        &format!(
            "
        INSERT INTO crr_label_position(space,{semantic_clock}) VALUES(?,1)
        ON CONFLICT(space) DO UPDATE SET {semantic_clock}={semantic_clock}+1"
        ),
        [space],
    )?;
    Ok(())
}

impl Dictionary {
    /// Loads one space's completely resolved dictionary for a caller-held snapshot.
    pub fn load(transaction: &Transaction<'_>, space: &str) -> Result<Self> {
        let position = transaction
            .query_row(
                "SELECT policy,grant FROM crr_label_position WHERE space=?",
                [space],
                |row| {
                    Ok(Position {
                        policy: row.get(0)?,
                        grant: row.get(1)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default();
        let mut policies = BTreeMap::new();
        let mut statement = transaction.prepare(
            "SELECT name,confidentiality,integrity FROM crr_declared_policy WHERE space=?",
        )?;
        for row in statement.query_map([space], |row| {
            Ok((
                row.get(0)?,
                LabelId::from_stored(space, row.get(1)?, row.get(2)?),
            ))
        })? {
            let (policy, id) = row?;
            policies.insert(policy, id);
        }
        let mut grants: BTreeMap<String, Vec<_>> = BTreeMap::new();
        let mut statement = transaction.prepare(
            "SELECT actor,subject FROM crr_view_grant WHERE space=? AND revoked=0 ORDER BY id",
        )?;
        for row in statement.query_map([space], |row| Ok((row.get(0)?, row.get(1)?)))? {
            let (actor, subject) = row?;
            grants
                .entry(actor)
                .or_default()
                .push(Atom::DisplayableToUser(subject));
        }
        let dictionary = Self {
            space: space.to_owned(),
            confidentiality: load_component(transaction, space, "crr_confidentiality", |bytes| {
                serde_json::from_slice(bytes)
            })?,
            integrity: load_component(transaction, space, "crr_integrity", |bytes| {
                serde_json::from_slice(bytes)
            })?,
            policies,
            grants,
            position,
        };
        for id in dictionary.policies.values() {
            dictionary.resolve(id)?;
        }
        Ok(dictionary)
    }

    /// Returns both positions captured by this dictionary.
    pub fn position(&self) -> Position {
        self.position
    }

    /// Resolves both immutable meanings or returns an unknown-label failure.
    pub fn resolve(&self, id: &LabelId) -> Result<Label> {
        if id.space != self.space {
            return Err(Error::WrongSpace);
        }
        Ok(Label {
            confidentiality: self
                .confidentiality
                .get(&id.confidentiality)
                .ok_or(Error::UnknownLabel)?
                .clone(),
            integrity: self
                .integrity
                .get(&id.integrity)
                .ok_or(Error::UnknownLabel)?
                .clone(),
        })
    }

    /// Checks confidentiality flow to the policy's declared label.
    pub fn confidentiality_flows_to(&self, source: &LabelId, target_policy: &str) -> Result<bool> {
        let target = self
            .policies
            .get(target_policy)
            .ok_or(Error::UnknownPolicy)?;
        Ok(is_more_restrictive_cnf(
            &self.resolve(source)?.confidentiality,
            &self.resolve(target)?.confidentiality,
        ))
    }

    /// Checks clearance using the principal and grants at this dictionary position.
    pub fn can_display(
        &self,
        id: &LabelId,
        actor: &str,
        now: u64,
        expires_at: Option<u64>,
    ) -> Result<bool> {
        let mut label = self.resolve(id)?;
        if let Some(expiry) = expires_at {
            label.confidentiality.push(vec![Atom::Expires(expiry)]);
        }
        let mut facts = vec![Atom::User(actor.to_owned())];
        if let Some(grants) = self.grants.get(actor) {
            facts.extend(grants.iter().cloned());
        }
        Ok(can_access(&make_principal(now, &facts), &label))
    }
}

fn load_component<T>(
    transaction: &Transaction<'_>,
    space: &str,
    table: &str,
    decode: impl Fn(&[u8]) -> std::result::Result<T, serde_json::Error>,
) -> Result<BTreeMap<i64, T>> {
    let mut statement =
        transaction.prepare(&format!("SELECT id,meaning FROM {table} WHERE space=?"))?;
    let mut values = BTreeMap::new();
    for row in statement.query_map([space], |row| Ok((row.get(0)?, row.get::<_, Vec<u8>>(1)?)))? {
        let (id, bytes) = row?;
        values.insert(id, decode(&bytes)?);
    }
    Ok(values)
}

#[cfg(test)]
mod tests;

pub mod journal;

/// The single-row disclosure outcome visible at the authorized read boundary.
#[derive(Debug, Eq, PartialEq)]
pub enum Disclosure<T> {
    Visible(T),
    Withheld,
}

/// Returns an authorized value from the same snapshot as its label metadata.
/// A missing row, unresolved label, and denied clearance have one observation.
pub fn read_authorized<T>(
    transaction: &Transaction<'_>,
    space: &str,
    actor: &str,
    now: u64,
    label: Option<(&LabelId, Option<u64>)>,
    read: impl FnOnce() -> Result<T>,
) -> Result<Disclosure<T>> {
    let Some((id, expiry)) = label else {
        return Ok(Disclosure::Withheld);
    };
    let dictionary = Dictionary::load(transaction, space)?;
    match dictionary.can_display(id, actor, now, expiry) {
        Ok(true) => read().map(Disclosure::Visible),
        Ok(false) | Err(Error::UnknownLabel | Error::WrongSpace) => Ok(Disclosure::Withheld),
        Err(error) => Err(error),
    }
}
