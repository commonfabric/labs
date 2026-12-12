//! Durable label classes and policy inputs for a space's SQLite store.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

mod class;
mod codec;
mod plane;

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    path::PathBuf,
};

use commonfabric_core_ir::plan::{CodecError, PolicyDef, PolicyId};
use commonfabric_core_kernel::{
    FactoredLabel, KernelFault, Label, LabelDictionary, LabelId, MemoPosition, TimedLabel,
};
use rusqlite::{params, types::ValueRef};

use crate::{
    LabelClassId, LabelClasses,
    binding::{self, Database, Snapshot, Store, Writer},
};

use self::{
    class::Class,
    codec::{Record, StoredAtom},
    plane::{GrantDelta, GrantRecord, GrantState},
};

pub use self::{
    class::Exchange,
    plane::{ConsumedClaim, Grant, GrantId},
};

/// A failed validation check in one durable record.
#[derive(Debug)]
pub struct DecodeError {
    pub table: &'static str,
    pub id: i64,
    pub offset: usize,
    pub check: &'static str,
    pub plan_check: Option<CodecError>,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` record {} failed {} at byte {}",
            self.table, self.id, self.check, self.offset
        )?;
        if let Some(check) = self.plan_check {
            write!(f, " ({check:?})")?;
        }
        Ok(())
    }
}

impl std::error::Error for DecodeError {}

/// A failed load or write of label metadata.
#[derive(Debug)]
pub enum Error {
    Binding(binding::Error),
    Decode(DecodeError),
    Kernel(KernelFault),
    Write(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Binding(error) => error.fmt(f),
            Self::Decode(error) => error.fmt(f),
            Self::Kernel(error) => error.fmt(f),
            Self::Write(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Binding(error) => Some(error),
            Self::Decode(error) => Some(error),
            Self::Kernel(error) => Some(error),
            Self::Write(_) => None,
        }
    }
}

impl From<binding::Error> for Error {
    fn from(error: binding::Error) -> Self {
        Self::Binding(error)
    }
}

impl From<DecodeError> for Error {
    fn from(error: DecodeError) -> Self {
        Self::Decode(error)
    }
}

impl From<KernelFault> for Error {
    fn from(error: KernelFault) -> Self {
        Self::Kernel(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The space's current declarations in their portable plan representation.
pub type PolicySet = BTreeMap<PolicyId, PolicyDef>;

/// The committed label dictionary and policy state of one space.
#[derive(Default)]
pub struct LabelStore {
    path: Option<PathBuf>,
    dictionary: LabelDictionary,
    classes: Vec<ClassEntry>,
    class_ids: HashMap<LabelId, LabelClassId>,
    shapes: HashMap<FactoredLabel, LabelClassId>,
    atoms: BTreeMap<StoredAtom, u32>,
    policies: PolicySet,
    grant_state: GrantState,
    position: MemoPosition,
}

struct ClassEntry {
    handle: TimedLabel,
    class: Class,
}

impl LabelStore {
    /// Rebuilds the label state from a stable snapshot of the sequencer's store.
    pub fn open(store: &Store) -> Result<Self> {
        let mut reader = store.reader()?;
        let mut rejected = None;
        let mut labels = reader
            .read(|snapshot| binding_result(Self::load(snapshot), &mut rejected))
            .map_err(|error| restore_error(error, rejected))?;
        labels.path = Some(store.path().canonicalize().map_err(binding::Error::from)?);
        Ok(labels)
    }

    /// Rebuilds a read-only label state from the same snapshot as its rows.
    pub fn load(snapshot: &Snapshot<'_>) -> Result<Self> {
        let db = snapshot.db();
        let mut labels = Self::default();
        let mut atoms = Vec::new();
        scan(db, "label_atoms", "atom", |record| {
            let id = check_id(record, atoms.len())?;
            let atom = codec::decode_atom(record)?;
            if labels.atoms.insert(atom.clone(), id).is_some() {
                return Err(record.error(0, "duplicate canonical atom"));
            }
            atoms.push(atom);
            Ok(())
        })?;
        scan(db, "label_dict", "class", |record| {
            let id = check_id(record, labels.classes.len())?;
            let class = codec::decode_class(record, &atoms, &labels.atoms)?;
            let handle = labels
                .dictionary
                .intern(class.label.clone())
                .map_err(|_| record.error(1, "kernel class interning failed"))?;
            if (id == 0) != (handle.class_id() == labels.dictionary.public().class_id()) {
                return Err(record.error(1, "public class must have ID zero"));
            }
            if labels.class_ids.contains_key(&handle.class_id()) {
                return Err(record.error(1, "duplicate canonical class"));
            }
            labels.add_class(id, class, handle);
            Ok(())
        })?;

        scan(db, "policies", "policy", |record| {
            let position = check_position(record, labels.position.policy)?;
            let (id, policy) = codec::decode_policy(record)?;
            labels.policies.insert(id, policy);
            labels.position.policy = position;
            Ok(())
        })?;

        let mut grants = GrantDelta::default();
        scan(db, "grants", "record", |record| {
            let position = check_position(record, labels.position.grants)?;
            let grant = codec::decode_grant(record)?;
            grants
                .stage(&labels.grant_state, grant, |id| {
                    labels.resolve(id).is_some()
                })
                .map_err(|check| record.error(2, check))?;
            labels.position.grants = position;
            Ok(())
        })?;
        grants.apply(&mut labels.grant_state);
        labels.dictionary.advance_positions(labels.position)?;
        Ok(labels)
    }

    /// Returns the kernel dictionary that owns the resolved IDs.
    pub fn dictionary(&self) -> &LabelDictionary {
        &self.dictionary
    }

    /// Returns the durable ID of a local, committed kernel class.
    pub fn class_id(&self, id: LabelId) -> Option<LabelClassId> {
        self.class_ids.get(&id).copied()
    }

    /// Returns the class shape with expiry slots, for comparing or transporting
    /// definitions. Use a bound label for time-dependent decisions.
    pub fn class_shape(&self, id: LabelClassId) -> Option<&FactoredLabel> {
        self.classes
            .get(id as usize)
            .map(|entry| &entry.class.label)
    }

    /// Resolves a class with no unbound expiry slots to a kernel handle.
    pub fn label(&self, id: LabelClassId) -> Option<&TimedLabel> {
        let entry = self.classes.get(id as usize)?;
        (!entry.class.needs_expiry_binding).then_some(&entry.handle)
    }

    /// Binds the expiry stored with a row to its class's expiry slots.
    pub fn bind_expiry(&mut self, id: LabelClassId, deadline: u64) -> Result<TimedLabel> {
        let entry = self
            .classes
            .get(id as usize)
            .filter(|entry| entry.class.needs_expiry_binding)
            .ok_or(Error::Write("class has no expiry slots"))?;
        self.bind_timed_label(id, entry.class.bind_expiry(deadline)?)
    }

    /// Attaches a fully resolved expression to a durable class. The kernel
    /// checks class identity before the expression can enter the live dictionary.
    pub fn bind_timed_label(
        &mut self,
        id: LabelClassId,
        label: FactoredLabel,
    ) -> Result<TimedLabel> {
        let Some(entry) = self.classes.get(id as usize) else {
            return Err(Error::Write("unknown durable class"));
        };
        let mut checker = LabelDictionary::new();
        let class = checker.intern(entry.class.label.clone())?;
        let bound = checker.intern(label.clone())?;
        if class.class_id() != bound.class_id() {
            return Err(Error::Write("bound label does not match durable class"));
        }
        Ok(self.dictionary.intern(label)?)
    }

    /// Returns the currently declared policies.
    pub fn policies(&self) -> &PolicySet {
        &self.policies
    }

    /// Returns an unrevoked grant by ID for evaluation against the current event.
    pub fn grant(&self, id: &GrantId) -> Option<&Grant> {
        self.grant_state.active.get(id)
    }

    /// Returns whether a claim has been consumed at its confidentiality class.
    pub fn is_consumed(&self, claim: &ConsumedClaim) -> bool {
        self.grant_state.claims.contains(claim)
    }

    /// Returns the policy and grant log positions used by kernel memoization.
    pub fn position(&self) -> MemoPosition {
        self.position
    }

    /// Stages label metadata and rows through one writer and publishes the
    /// metadata in memory only after SQLite confirms the commit.
    pub fn write<T>(
        &mut self,
        store: &mut Store,
        write: impl FnOnce(&mut LabelWriteTx<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        let path = store.path().canonicalize().map_err(binding::Error::from)?;
        if self.path.as_ref() != Some(&path) {
            return Err(Error::Write(
                "label state belongs to a different store or read snapshot",
            ));
        }
        let mut rejected = None;
        let result = store.write(|writer| {
            let result = (|| {
                self.check_head(writer.db())?;
                let mut tx = LabelWriteTx {
                    writer,
                    base: self,
                    delta: PendingLabelDelta {
                        position: self.position,
                        ..Default::default()
                    },
                };
                if self.classes.is_empty() {
                    tx.intern_class(Label::default())?;
                }
                let value = write(&mut tx)?;
                Ok((value, tx.delta))
            })();
            binding_result(result, &mut rejected)
        });
        let (value, delta) = result.map_err(|error| restore_error(error, rejected))?;
        self.apply(delta);
        Ok(value)
    }

    fn check_head(&self, db: &Database) -> Result<()> {
        let heads: Vec<[Option<i64>; 4]> = db.query(
            "SELECT (SELECT max(id) FROM label_atoms), (SELECT max(id) FROM label_dict),
                    (SELECT max(id) FROM policies), (SELECT max(id) FROM grants)",
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )?;
        let expected = [
            self.atoms.len().checked_sub(1).map(|id| id as i64),
            self.classes.len().checked_sub(1).map(|id| id as i64),
            Some(self.position.policy as i64).filter(|&id| id > 0),
            Some(self.position.grants as i64).filter(|&id| id > 0),
        ];
        if heads.as_slice() != [expected] {
            return Err(Error::Write(
                "label state is stale; reopen it before writing",
            ));
        }
        Ok(())
    }

    fn add_class(&mut self, id: LabelClassId, class: Class, handle: TimedLabel) {
        self.class_ids.insert(handle.class_id(), id);
        self.shapes.insert(class.label.clone(), id);
        self.classes.push(ClassEntry { handle, class });
    }

    fn apply(&mut self, delta: PendingLabelDelta) {
        for class in delta.classes {
            let id = self.classes.len() as LabelClassId;
            let handle = self
                .dictionary
                .intern(class.label.clone())
                .expect("validated class and ID");
            self.add_class(id, class, handle);
        }
        self.atoms.extend(delta.atoms);
        self.policies.extend(delta.policies);
        delta.grants.apply(&mut self.grant_state);
        self.position = delta.position;
        self.dictionary
            .advance_positions(self.position)
            .expect("monotone log positions");
    }
}

impl LabelClasses for LabelStore {
    fn resolve(&self, id: LabelClassId) -> Option<LabelId> {
        self.classes
            .get(id as usize)
            .map(|entry| entry.handle.class_id())
    }
}

#[derive(Default)]
struct PendingLabelDelta {
    classes: Vec<Class>,
    class_ids: HashMap<FactoredLabel, LabelClassId>,
    atoms: BTreeMap<StoredAtom, u32>,
    policies: PolicySet,
    grants: GrantDelta,
    position: MemoPosition,
}

/// The writer and its unpublished label metadata for one SQLite transaction.
pub struct LabelWriteTx<'batch, 'connection> {
    writer: &'batch Writer<'connection>,
    base: &'batch LabelStore,
    delta: PendingLabelDelta,
}

impl<'batch, 'connection> LabelWriteTx<'batch, 'connection> {
    /// Returns the writer for rows that use these label classes.
    pub fn writer(&self) -> &'batch Writer<'connection> {
        self.writer
    }

    /// Interns a plain label and returns its durable ID for use in this batch.
    pub fn intern_class(&mut self, label: Label) -> Result<LabelClassId> {
        self.intern_factored_class(label, Vec::new())
    }

    /// Interns a label with structured exchange factors. Absolute expiry
    /// bindings belong with the event or row that uses the class.
    pub fn intern_factored_class(
        &mut self,
        label: Label,
        exchanges: Vec<Exchange>,
    ) -> Result<LabelClassId> {
        self.mutate(|base, delta, db| {
            let class = Class::new(label, exchanges)?;
            if let Some(id) = delta.class_ids.get(&class.label) {
                return Ok(*id);
            }
            if let Some(id) = base.shapes.get(&class.label) {
                return Ok(*id);
            }
            let id = next_class_id(base.classes.len(), delta.classes.len())?;
            let bytes = codec::encode_class(&class, |atom| {
                if let Some(&id) = delta.atoms.get(&atom).or_else(|| base.atoms.get(&atom)) {
                    return Ok(id);
                }
                let id = next_class_id(base.atoms.len(), delta.atoms.len())?;
                db.execute(
                    "INSERT INTO label_atoms VALUES (?, ?)",
                    params![id, codec::encode_atom(&atom)?],
                )?;
                delta.atoms.insert(atom, id);
                Ok(id)
            })?;
            db.execute("INSERT INTO label_dict VALUES (?, ?)", params![id, bytes])?;
            delta.class_ids.insert(class.label.clone(), id);
            delta.classes.push(class);
            Ok(id)
        })
    }

    /// Appends the declaration admitted by the policy writer and advances its position.
    pub fn record_policy(&mut self, id: PolicyId, policy: PolicyDef) -> Result<()> {
        self.mutate(|_, delta, db| {
            let position = next_position(delta.position.policy)?;
            let bytes = codec::encode_policy(id, &policy)?;
            db.execute(
                "INSERT INTO policies VALUES (?, ?)",
                params![position, bytes],
            )?;
            delta.policies.insert(id, policy);
            delta.position.policy = position as u64;
            Ok(())
        })
    }

    /// Appends a grant supplied by the trusted policy writer.
    pub fn record_grant(&mut self, grant: Grant) -> Result<()> {
        self.record_grant_entry(GrantRecord::Grant(grant))
    }

    /// Appends a revocation for a currently active grant.
    pub fn record_revocation(&mut self, id: GrantId) -> Result<()> {
        self.record_grant_entry(GrantRecord::Revocation(id))
    }

    /// Claims one use of evidence in its confidentiality class. A duplicate
    /// poisons the transaction even if the caller handles the error.
    pub fn record_consumed_claim(&mut self, claim: ConsumedClaim) -> Result<()> {
        self.record_grant_entry(GrantRecord::ConsumedClaim(claim))
    }

    fn record_grant_entry(&mut self, record: GrantRecord) -> Result<()> {
        self.mutate(|base, delta, db| {
            let position = next_position(delta.position.grants)?;
            let bytes = codec::encode_grant(&record)?;
            let count = base.classes.len() + delta.classes.len();
            delta
                .grants
                .stage(&base.grant_state, record, |id| (id as usize) < count)
                .map_err(Error::Write)?;
            db.execute("INSERT INTO grants VALUES (?, ?)", params![position, bytes])?;
            delta.position.grants = position as u64;
            Ok(())
        })
    }

    /// Routes validation and SQL failures through the same poison mechanism as rows.
    fn mutate<T>(
        &mut self,
        f: impl FnOnce(&LabelStore, &mut PendingLabelDelta, &Database) -> Result<T>,
    ) -> Result<T> {
        let mut rejected = None;
        self.writer
            .write_op(|db| binding_result(f(self.base, &mut self.delta, db), &mut rejected))
            .map_err(|error| restore_error(error, rejected))
    }
}

fn next_class_id(committed: usize, staged: usize) -> Result<u32> {
    u32::try_from(committed + staged).map_err(|_| Error::Write("label IDs exhausted"))
}

fn next_position(current: u64) -> Result<i64> {
    i64::try_from(current + 1).map_err(|_| Error::Write("label log positions exhausted"))
}

fn check_id(record: Record<'_>, expected: usize) -> Result<u32> {
    let id =
        u32::try_from(record.id).map_err(|_| record.error(0, "class or atom ID out of range"))?;
    if id as usize != expected {
        return Err(record.error(0, "noncontiguous class or atom IDs"));
    }
    Ok(id)
}

fn check_position(record: Record<'_>, previous: u64) -> Result<u64> {
    if u64::try_from(record.id) != Ok(previous + 1) {
        return Err(record.error(0, "noncontiguous log position"));
    }
    Ok(previous + 1)
}

/// Decodes directly from the row buffer under the caller's stable snapshot.
fn scan(
    db: &Database,
    table: &'static str,
    column: &'static str,
    mut visit: impl FnMut(Record<'_>) -> Result<()>,
) -> Result<()> {
    let mut rejected = None;
    db.scan(
        &format!("SELECT id, {column} FROM {table} ORDER BY id"),
        [],
        |row| {
            let id = row.get(0)?;
            let result = match row.get_ref(1)? {
                ValueRef::Blob(bytes) => visit(Record { table, id, bytes }),
                _ => Err(Record {
                    table,
                    id,
                    bytes: &[],
                }
                .error(0, "expected a SQLite BLOB")),
            };
            binding_result(result.map(|()| true), &mut rejected)
        },
    )
    .map_err(|error| restore_error(error, rejected))
}

/// Preserves a label error while signaling failure through the binding's
/// transaction and snapshot boundaries.
fn binding_result<T>(result: Result<T>, rejected: &mut Option<Error>) -> binding::Result<T> {
    result.map_err(|error| match error {
        Error::Binding(error) => error,
        error => {
            *rejected = Some(error);
            binding::Error::Format("Label operation rejected")
        }
    })
}

fn restore_error(error: binding::Error, rejected: Option<Error>) -> Error {
    match error {
        binding::Error::Format("Label operation rejected") => rejected.unwrap_or(error.into()),
        error => error.into(),
    }
}
