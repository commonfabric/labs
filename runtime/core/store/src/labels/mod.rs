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
    sync::Arc,
};

use commonfabric_core_ir::plan::{
    AtomParameter, CodecError, IntegrityExpr, LineageId, PolicyDef, PolicyId, atom_kind,
};
use commonfabric_core_kernel::{
    Atom, Clearance, FactoredLabel, KernelFault, Label, LabelDictionary, LabelId, MemoPosition,
    Recipient, TimedLabel, decisions::can_update_store_label,
};
use rusqlite::{params, types::ValueRef};

use crate::{
    LabelClassId, LabelClasses,
    binding::{
        self, Database, DatabaseIdentity, ReferenceLabels, Row, RowLabels, Snapshot, Store, Writer,
    },
    schema::{Index, RelationKey},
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
    pub field: Option<String>,
    pub detail: Option<String>,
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
        if let Some(field) = &self.field {
            write!(f, " in `{field}`")?;
        }
        if let Some(detail) = &self.detail {
            write!(f, ": {detail}")?;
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

/// A declaration's permanent ID within its owning plan lineage.
pub type PolicyKey = (LineageId, PolicyId);

/// A writer floor can gain requirements but cannot lose them (§8.12.4.1).
/// Keep disjunctions intact. An alternative is not itself a requirement.
pub(crate) fn retains_floor(current: &IntegrityExpr, proposed: &IntegrityExpr) -> bool {
    fn conjuncts(expr: &IntegrityExpr) -> Vec<&IntegrityExpr> {
        let mut result = Vec::new();
        let mut pending = vec![expr];
        while let Some(term) = pending.pop() {
            match term {
                IntegrityExpr::None => (),
                IntegrityExpr::All { terms } => pending.extend(terms),
                _ => result.push(term),
            }
        }
        result
    }
    let required = conjuncts(proposed);
    conjuncts(current).iter().all(|term| {
        required.iter().any(|next| match (next, term) {
            (IntegrityExpr::Atom { atom: next }, IntegrityExpr::Atom { atom: term }) => {
                next.implies(term)
            }
            _ => next == term,
        })
    })
}

/// Store declarations carry requirements separately from value evidence.
/// Changes to unresolved guards or writer authority need a policy transition.
fn policy_label(policy: &PolicyDef) -> Result<Label> {
    let mut label = Label::default();
    for clause in &policy.confidentiality.clauses {
        let mut atoms = Vec::new();
        for atom in &clause.alternatives {
            if !atom.guards.is_empty() || !atom.evidence.is_empty() {
                return Err(Error::Write("Unresolved policy constraints"));
            }
            atoms.push(match (atom.kind, atom.parameters.as_slice()) {
                (atom_kind::CAVEAT, _) if clause.alternatives.len() == 1 => atom
                    .caveat()
                    .and_then(|(kind, source)| Atom::caveat(kind, source))
                    .ok_or(Error::Write("Invalid caveat"))?,
                (atom_kind::EXPIRES, [AtomParameter::Time { ticks }])
                    if clause.alternatives.len() == 1 =>
                {
                    Atom::Expires(
                        (*ticks)
                            .try_into()
                            .map_err(|_| Error::Write("Invalid policy expiry"))?,
                    )
                }
                (kind, [AtomParameter::Principal { value }]) => {
                    let name = String::from_utf16(&value.to_utf16())
                        .map_err(|_| Error::Write("Invalid policy principal"))?;
                    match kind {
                        atom_kind::USER => Atom::User(name),
                        atom_kind::SERVICE => Atom::Service(name),
                        atom_kind::DISPLAYABLE_TO_USER => Atom::DisplayableToUser(name),
                        _ => return Err(Error::Write("Unsupported policy principal")),
                    }
                }
                _ => return Err(Error::Write("Unresolved policy atom")),
            });
        }
        if atoms.is_empty() {
            return Err(Error::Write("Empty policy clause"));
        }
        label.confidentiality.push(atoms);
    }
    Ok(label)
}

/// The space's current declarations keyed by plan lineage and policy ID.
pub type PolicySet = BTreeMap<PolicyKey, PolicyDef>;

pub(crate) use codec::encode_policy;

pub(crate) fn decode_policy(bytes: &[u8]) -> Result<(PolicyKey, PolicyDef)> {
    codec::decode_policy(Record {
        table: "branch",
        id: 0,
        bytes,
    })
}

/// The slot occupied by a label in a stored row.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum LabelPosition {
    RowDeclared,
    RowDerived,
    RowIntegrity,
    RowExistence,
    RowLink,
    Field(u32),
    RefLink(u32),
    RefSupplier(u32),
    RefRequirement(u32),
    Visibility(Index),
}

impl LabelPosition {
    fn class(self, row: &Row) -> Option<LabelClassId> {
        Some(match self {
            Self::RowDeclared => row.labels.declared,
            Self::RowDerived => row.labels.derived,
            Self::RowIntegrity => row.labels.integrity,
            Self::RowExistence => row.labels.existence,
            Self::RowLink => row.labels.link,
            Self::Field(field) => *row.field_labels.get(&field)?,
            Self::RefLink(field) => row.reference_labels.get(&field)?.link,
            Self::RefSupplier(field) => row.reference_labels.get(&field)?.supplier,
            Self::RefRequirement(field) => row.reference_labels.get(&field)?.requirement,
            Self::Visibility(index) => *row.visibility.get(&index)?,
        })
    }

    pub(crate) fn encode(self) -> i64 {
        let (tag, id) = match self {
            Self::RowDeclared => (0, 0),
            Self::RowDerived => (1, 0),
            Self::RowIntegrity => (2, 0),
            Self::RowExistence => (3, 0),
            Self::RowLink => (4, 0),
            Self::Field(field) => (5, field),
            Self::RefLink(field) => (6, field),
            Self::RefSupplier(field) => (7, field),
            Self::RefRequirement(field) => (8, field),
            Self::Visibility(Index::Owner) => (9, 0),
            Self::Visibility(Index::Declared(index)) => (10, index),
            Self::Visibility(Index::Inverse(field)) => (11, field),
        };
        (tag << 32) | i64::from(id)
    }

    /// Reports whether an encoded slot still holds the same label after a row
    /// moves from `previous` to `schema`. An index can keep its number and
    /// cover other fields.
    pub(crate) fn kept(
        position: i64,
        previous: &crate::schema::Schema,
        schema: &crate::schema::Schema,
    ) -> bool {
        let id = position as u32;
        let index = |index| {
            let name = crate::schema::index_name(index);
            let next = schema.indexes.get(&name);
            next.is_some() && next == previous.indexes.get(&name)
        };
        match position >> 32 {
            5 => schema.fields.contains_key(&id),
            6..=8 => schema.fields.get(&id).is_some_and(|field| field.reference),
            10 => index(Index::Declared(id)),
            11 => index(Index::Inverse(id)),
            _ => true,
        }
    }
}

// Each ID is an integer primary key. A scalar subquery takes the last
// key in one seek and returns NULL for an empty table.
const LABEL_HEADS: &str = "SELECT
    (SELECT id FROM label_atoms ORDER BY id DESC),
    (SELECT id FROM label_dict ORDER BY id DESC),
    (SELECT id FROM policies ORDER BY id DESC),
    (SELECT id FROM grants ORDER BY id DESC)";

fn read_heads(row: &rusqlite::Row<'_>) -> rusqlite::Result<[Option<u64>; 4]> {
    Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
}

/// Atom and class IDs start at zero. Policy and grant positions start at one.
fn label_heads(atoms: usize, classes: usize, position: MemoPosition) -> [Option<u64>; 4] {
    [
        (atoms as u64).checked_sub(1),
        (classes as u64).checked_sub(1),
        Some(position.policy).filter(|&id| id > 0),
        Some(position.grants).filter(|&id| id > 0),
    ]
}

/// The decoded records of the label tables, which only grow. A connection keeps
/// them, so the next load reads just the records that follow.
///
/// Only committed reader snapshots publish this immutable prefix. Writer
/// transactions can still roll back and must never advance a reader's cursor.
/// Provisional classes stay in the [`LabelStore`] that staged them.
#[derive(Default)]
pub(crate) struct LabelCache {
    version: Option<(i64, u64)>,
    writer: Option<binding::WriterMark>,
    identity: Option<DatabaseIdentity>,
    atoms: Vec<StoredAtom>,
    atom_ids: Arc<BTreeMap<StoredAtom, u32>>,
    classes: Vec<Arc<Class>>,
    shapes: Shapes,
    policies: Arc<PolicySet>,
    grants: Arc<GrantState>,
    position: MemoPosition,
}

impl LabelCache {
    /// Checks the saved prefix and advances its read mark when the writer
    /// confirms that a local commit left all four tables unchanged.
    fn validate(
        &mut self,
        db: &binding::ReadOnlyDb<'_>,
        identity: DatabaseIdentity,
        version: Option<(i64, u64)>,
        writer: Option<(&Snapshot<'_>, &Store)>,
    ) -> Result<bool> {
        if self.identity != Some(identity) {
            return Ok(false);
        }
        // Within one writer epoch a different SQLite version means another
        // connection wrote the file. It may have replaced a record in place.
        if let (Some((old, before)), Some((data, epoch))) = (self.version, version)
            && before == epoch
        {
            return Ok(old == data);
        }
        // Even a growing table can have a rewritten class in its prefix.
        // Only the writer can rule out an external commit after a local one.
        let changed = matches!((self.version, version),
            (Some((old, _)), Some((data, _))) if old != data);
        if changed {
            let (Some((snapshot, store)), Some(mark)) = (writer, &self.writer) else {
                return Ok(false);
            };
            if !snapshot.writer_unchanged(store, mark)? {
                return Ok(false);
            }
        }
        let heads = db.query(LABEL_HEADS, [], read_heads)?[0];
        let kept = label_heads(self.atoms.len(), self.classes.len(), self.position);
        if changed && kept == heads {
            self.version = version;
        }
        Ok(kept.iter().zip(&heads).all(|(kept, head)| kept <= head))
    }
}

/// The class of each committed label. A projection shares this table while the
/// store that it came from can still add classes.
pub type Shapes = Arc<HashMap<FactoredLabel, LabelClassId>>;

/// The committed label dictionary and policy state of one space.
#[derive(Default)]
pub struct LabelStore {
    path: Option<PathBuf>,
    writer: Option<binding::WriterMark>,
    identity: Option<DatabaseIdentity>,
    dictionary: LabelDictionary,
    classes: Vec<ClassEntry>,
    class_ids: HashMap<LabelId, LabelClassId>,
    shapes: Shapes,
    atoms: Arc<BTreeMap<StoredAtom, u32>>,
    policies: Arc<PolicySet>,
    grant_state: Arc<GrantState>,
    position: MemoPosition,
}

struct ClassEntry {
    handle: TimedLabel,
    class: Arc<Class>,
}

impl LabelStore {
    /// Rebuilds the label state from a stable snapshot of the sequencer's store.
    pub fn open(store: &Store) -> Result<Self> {
        let writer = store.writer_mark()?;
        let mut rejected = None;
        let mut labels = store
            .read(|snapshot| binding_result(Self::load_with_writer(snapshot, store), &mut rejected))
            .map_err(|error| restore_error(error, rejected))?;
        if labels.identity != Some(store.db().identity()?) {
            return Err(Error::Write(
                "label snapshot belongs to a different database",
            ));
        }
        labels.path = Some(store.path().to_owned());
        labels.writer = writer;
        Ok(labels)
    }

    /// Checks the database identity and lengths of the four label tables.
    /// Only [`Self::current_for_event`] checks for replacements in place.
    /// A restore changes the database generation even when every table has
    /// the same length. A read-only dictionary can have provisional classes.
    pub fn current_at(&self, snapshot: &Snapshot<'_>) -> bool {
        self.path.is_some() && self.check_head(snapshot.db()).is_ok()
    }

    /// Checks the same heads for an event that holds the writer. Only the
    /// writer can distinguish its own commit from a later external change.
    pub fn current_for_event(&self, snapshot: &Snapshot<'_>, store: &Store) -> bool {
        if !self.current_at(snapshot) {
            return false;
        }
        let db = snapshot.db();
        if !self
            .writer
            .as_ref()
            .is_some_and(|mark| snapshot.writer_unchanged(store, mark).unwrap_or(false))
        {
            db.labels.take();
            return false;
        }
        let mut kept = db.labels.borrow_mut();
        if let Some(version) = db.snapshot_version()
            && let Some((_, before)) = kept.version
            && before != version.1
            && kept.identity == self.identity
            && kept.atoms.len() == self.atoms.len()
            && kept.classes.len() == self.classes.len()
            && kept.position == self.position
        {
            kept.version = Some(version);
        }
        true
    }

    /// Rebuilds a read-only label state from the same snapshot as its rows.
    /// A changed SQLite data version requires a full read without the writer.
    pub fn load(snapshot: &Snapshot<'_>) -> Result<Self> {
        Self::load_cached(&snapshot.db().read_only(), Some(snapshot), None)
    }

    /// Loads the snapshot's committed labels. The writer can distinguish
    /// its own commits from changes on another SQLite connection.
    pub fn load_with_writer(snapshot: &Snapshot<'_>, store: &Store) -> Result<Self> {
        Self::load_cached(&snapshot.db().read_only(), Some(snapshot), Some(store))
    }

    pub(crate) fn load_for_writer(store: &Store) -> Result<Self> {
        let mut labels = Self::load_db(&store.db())?;
        labels.path = Some(store.path().to_owned());
        Ok(labels)
    }

    pub(crate) fn load_db(db: &binding::ReadOnlyDb<'_>) -> Result<Self> {
        Self::load_cached(db, None, None)
    }

    fn load_cached(
        db: &binding::ReadOnlyDb<'_>,
        snapshot: Option<&Snapshot<'_>>,
        store: Option<&Store>,
    ) -> Result<Self> {
        let reader = snapshot.map(Snapshot::db);
        let identity = db.identity()?;
        let version = reader.and_then(Database::snapshot_version);
        let cache = reader.map(|db| &db.labels);
        // A load that fails leaves nothing behind.
        let mut kept = cache.map(|cache| cache.take()).unwrap_or_default();
        if !kept.validate(db, identity, version, snapshot.zip(store))? {
            kept = LabelCache::default();
        }
        if let Some(store) = store {
            kept.writer = store.writer_mark()?;
        }
        let mut labels = Self {
            identity: Some(identity),
            shapes: kept.shapes,
            atoms: kept.atom_ids,
            policies: kept.policies,
            grant_state: kept.grants,
            position: kept.position,
            ..Self::default()
        };
        // Handles belong to one dictionary, and a caller can add labels to its own.
        for (id, class) in kept.classes.iter().enumerate() {
            let handle = labels.dictionary.intern(class.label.clone())?;
            labels
                .class_ids
                .insert(handle.class_id(), id as LabelClassId);
            labels.classes.push(ClassEntry {
                handle,
                class: class.clone(),
            });
        }
        // At the same committed read mark each table ends at its saved
        // prefix. The dictionary above still gives this load its own handles.
        if version.is_none() || version != kept.version {
            labels.read_suffix(db, &mut kept.atoms, &mut kept.classes)?;
        }
        if let Some(cache) = cache {
            cache.replace(LabelCache {
                version,
                identity: Some(identity),
                shapes: labels.shapes.clone(),
                atom_ids: labels.atoms.clone(),
                policies: labels.policies.clone(),
                grants: labels.grant_state.clone(),
                position: labels.position,
                ..kept
            });
        }
        labels.dictionary.advance_positions(labels.position)?;
        Ok(labels)
    }

    fn read_suffix(
        &mut self,
        db: &binding::ReadOnlyDb<'_>,
        atoms: &mut Vec<StoredAtom>,
        classes: &mut Vec<Arc<Class>>,
    ) -> Result<()> {
        let last = atoms.len().checked_sub(1);
        scan_after(db, "label_atoms", "atom", last, |record| {
            let id = check_id(record, atoms.len())?;
            let atom = codec::decode_atom(record)?;
            let ids = Arc::make_mut(&mut self.atoms);
            if ids.insert(atom.clone(), id).is_some() {
                return Err(record.error(0, "duplicate canonical atom"));
            }
            atoms.push(atom);
            Ok(())
        })?;
        let last = classes.len().checked_sub(1);
        scan_after(db, "label_dict", "class", last, |record| {
            let id = check_id(record, self.classes.len())?;
            let class = codec::decode_class(record, atoms, &self.atoms)?;
            let handle = self
                .dictionary
                .intern(class.label.clone())
                .map_err(|_| record.error(1, "kernel class interning failed"))?;
            if (id == 0) != (handle.class_id() == self.dictionary.public().class_id()) {
                return Err(record.error(1, "public class must have ID zero"));
            }
            if self.class_ids.contains_key(&handle.class_id()) {
                return Err(record.error(1, "duplicate canonical class"));
            }
            let class = Arc::new(class);
            classes.push(class.clone());
            self.add_class(id, class, handle);
            Ok(())
        })?;

        let after = |position: u64| (position != 0).then_some(position as usize);
        let last = after(self.position.policy);
        scan_after(db, "policies", "policy", last, |record| {
            let position = check_position(record, self.position.policy)?;
            let (id, policy) = codec::decode_policy(record)?;
            Arc::make_mut(&mut self.policies).insert(id, policy);
            self.position.policy = position;
            Ok(())
        })?;

        let mut grants = GrantDelta::default();
        let start = self.position.grants;
        scan_after(db, "grants", "record", after(start), |record| {
            let position = check_position(record, self.position.grants)?;
            let grant = codec::decode_grant(record)?;
            grants
                .stage(&self.grant_state, grant, |class| self.class_shape(class))
                .map_err(|failure| codec::grant_replay_error(record, failure))?;
            self.position.grants = position;
            Ok(())
        })?;
        if start != self.position.grants {
            grants.apply(Arc::make_mut(&mut self.grant_state));
        }
        Ok(())
    }

    /// Returns the kernel dictionary that owns the resolved IDs.
    pub fn dictionary(&self) -> &LabelDictionary {
        &self.dictionary
    }

    /// Reserves the same class numbers during preparation as the batch writer.
    pub fn next_class(&self, staged: usize) -> Result<LabelClassId> {
        next_class_id(self.classes.len().max(1), staged)
    }

    /// Stages metadata in the sequencer transaction. The caller discards this
    /// snapshot and reopens the dictionary after the batch becomes durable.
    pub(crate) fn batch_writer<'a, 'db>(
        &'a self,
        writer: &'a Writer<'db>,
    ) -> Result<LabelWriteTx<'a, 'db>> {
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
        Ok(tx)
    }

    /// Allocates a provisional class on a read snapshot used for batch evaluation.
    /// Later events in the batch can resolve the same class before it commits.
    pub fn stage_class(&mut self, label: &FactoredLabel) -> Result<LabelClassId> {
        if let Some(id) = self.find_class(label) {
            return Ok(id);
        }
        if self.path.is_some() || self.classes.is_empty() {
            return Err(Error::Write("Expected a batch label snapshot"));
        }
        let id = self.next_class(0)?;
        let class = Class::from_label(label);
        let handle = self.dictionary.intern(class.label.clone())?;
        self.add_class(id, Arc::new(class), handle);
        Ok(id)
    }

    /// Installs accepted classes after the plane writer has used its snapshot.
    pub(crate) fn commit_classes(
        writer: &Writer<'_>,
        classes: &[(LabelClassId, FactoredLabel)],
    ) -> Result<()> {
        let base = Self::load_db(&writer.db().read_only())?;
        let mut tx = base.batch_writer(writer)?;
        for (id, shape) in classes {
            if tx.intern_class_shape(shape)? != *id {
                return Err(Error::Write("Batch label class changed"));
            }
        }
        Ok(())
    }

    /// Persists a verified single-use claim in the caller's sequencer batch.
    /// Reopen this snapshot after commit to observe the new grant position.
    pub fn consume_in_batch(&self, writer: &Writer<'_>, claim: ConsumedClaim) -> Result<()> {
        self.batch_writer(writer)?.record_consumed_claim(claim)
    }

    /// Returns the durable ID of a local, committed kernel class.
    pub fn class_id(&self, id: LabelId) -> Option<LabelClassId> {
        self.class_ids.get(&id).copied()
    }

    /// Looks up a previously interned shape from an independent execution dictionary.
    pub fn find_class(&self, label: &FactoredLabel) -> Option<LabelClassId> {
        self.shapes.get(label).copied()
    }

    /// Returns the table that `find_class` reads.
    pub fn shapes(&self) -> Shapes {
        self.shapes.clone()
    }

    /// Returns the class shape with expiry slots, for comparing or transporting
    /// definitions. Use a bound label for time-dependent decisions.
    pub fn class_shape(&self, id: LabelClassId) -> Option<&FactoredLabel> {
        self.classes
            .get(id as usize)
            .map(|entry| &entry.class.label)
    }

    /// Whether a value of this class can be read by everyone. Its author does not
    /// matter.
    pub fn is_public(&self, id: LabelClassId) -> bool {
        self.class_shape(id).is_some_and(FactoredLabel::is_public)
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
        if entry.class.label != label.class_shape() {
            return Err(Error::Write("bound label does not match durable class"));
        }
        Ok(self.dictionary.intern(label)?)
    }

    /// Resolves the label at a row position with bindings from its read snapshot.
    pub fn row_label(
        &mut self,
        snapshot: &Snapshot<'_>,
        relation: RelationKey,
        row: &Row,
        position: LabelPosition,
    ) -> Result<TimedLabel> {
        let db = snapshot.db().read_only();
        if self.identity != Some(db.identity()?) {
            return Err(Error::Write("row snapshot belongs to a different database"));
        }
        let id = position
            .class(row)
            .ok_or(Error::Write("row has no label at this position"))?;
        if let Some(handle) = self.label(id) {
            return Ok(handle.clone());
        }
        let bindings: Vec<Vec<u8>> = db.query(
            "SELECT binding FROM label_deadlines
             WHERE lineage = ? AND relation = ? AND row_id = ? AND class = ?
               AND position IN (?, -1) ORDER BY position DESC LIMIT 1",
            params![
                relation.lineage.0,
                relation.relation.0,
                row.id,
                id,
                position.encode()
            ],
            |row| row.get(0),
        )?;
        if let [bytes] = bindings.as_slice() {
            let record = Record {
                table: "label_deadlines",
                id: i64::from(id),
                bytes,
            };
            let label = codec::decode_deadlines(record)?;
            if self.class_shape(id) != Some(&label.class_shape()) {
                return Err(record.error(2, "deadline binding does not match durable class"));
            }
            return self.bind_timed_label(id, label);
        }
        let deadline = row
            .expiry
            .and_then(|value| u64::try_from(value.0).ok())
            .ok_or(Error::Write("row is missing its label deadline"))?;
        self.bind_expiry(id, deadline)
    }

    /// Joins two handles owned by the store's kernel dictionary.
    pub fn join(&mut self, left: &TimedLabel, right: &TimedLabel) -> Result<TimedLabel> {
        Ok(self.dictionary.join_ids(left, right)?)
    }

    /// The label of a stored value reached through a link or row.
    pub fn passed_on(&mut self, value: &TimedLabel, through: &TimedLabel) -> Result<TimedLabel> {
        let by = self.dictionary.observed(through)?;
        Ok(self
            .dictionary
            .passed_on(&[value], commonfabric_core_kernel::LedBy::Data(&by))?)
    }

    /// Checks writer-fit with the store's kernel dictionary and memo position.
    pub fn can_write(&mut self, source: &TimedLabel, destination: &TimedLabel) -> Result<bool> {
        Ok(self.dictionary.can_write_ids(source, destination)?)
    }

    /// Checks whether a request of this person may carry the value to a service.
    pub fn may_send(
        &mut self,
        asking: &Clearance,
        value: &TimedLabel,
        to: Recipient,
    ) -> commonfabric_core_kernel::Checked {
        self.dictionary.may_send(asking, value, to)
    }

    /// Returns the currently declared policies.
    pub fn policies(&self) -> &PolicySet {
        &self.policies
    }

    /// The grant log is create-only and each ID can be revoked once.
    /// Only consumed claims can advance the log without changing this pair.
    pub fn grant_revision(&self) -> (usize, usize) {
        (
            self.grant_state.active.len(),
            self.grant_state.revoked.len(),
        )
    }

    /// Returns an unrevoked grant by ID for evaluation against the current event.
    pub fn grant(&self, id: &GrantId) -> Option<&Grant> {
        self.grant_state.active.get(id)
    }

    /// Returns whether a claim has been consumed at its confidentiality class.
    pub fn is_consumed(&self, claim: &ConsumedClaim) -> bool {
        self.class_shape(claim.class)
            .is_some_and(|class| self.grant_state.is_consumed(claim, class))
    }

    /// Returns the policy and grant log positions used by kernel memoization.
    pub fn position(&self) -> MemoPosition {
        self.position
    }

    /// Returns the requested classes in input order. Known shapes require
    /// only a head check against the exclusive writer's current dictionary.
    pub fn intern_labels(
        &mut self,
        store: &mut Store,
        labels: &[Label],
    ) -> Result<Vec<LabelClassId>> {
        let shapes = labels
            .iter()
            .cloned()
            .map(|label| single_deadline(label, vec![]))
            .collect::<Result<Vec<_>>>()?;
        if let Some(ids) = shapes
            .iter()
            .map(|shape| self.find_class(shape))
            .collect::<Option<Vec<_>>>()
        {
            if self.path.as_deref() != Some(store.path()) {
                return Err(Error::Write(
                    "label state belongs to a different store or read snapshot",
                ));
            }
            let mut rejected = None;
            store
                .read(|snapshot| binding_result(self.check_head(snapshot.db()), &mut rejected))
                .map_err(|error| restore_error(error, rejected))?;
            return Ok(ids);
        }
        self.write(store, |tx| {
            labels.iter().cloned().map(|l| tx.intern_class(l)).collect()
        })
    }

    /// Stages label metadata and rows through one writer and publishes the
    /// metadata in memory only after SQLite confirms the commit.
    pub fn write<T>(
        &mut self,
        store: &mut Store,
        write: impl FnOnce(&mut LabelWriteTx<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        let path = store.path().to_owned();
        if self.path.as_ref() != Some(&path) {
            return Err(Error::Write(
                "label state belongs to a different store or read snapshot",
            ));
        }
        let mut rejected = None;
        let result = store.write(|writer| {
            let result = (|| {
                let mut tx = self.batch_writer(writer)?;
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
        let identity = db.identity()?;
        if self
            .identity
            .is_none_or(|stored| stored.instance_id != identity.instance_id)
        {
            return Err(Error::Write("label state belongs to a different database"));
        }
        let heads = db.query(LABEL_HEADS, [], read_heads)?;
        let expected = label_heads(self.atoms.len(), self.classes.len(), self.position);
        if self.identity != Some(identity) || heads.as_slice() != [expected] {
            return Err(Error::Write(
                "label state is stale; reopen it before writing",
            ));
        }
        Ok(())
    }

    fn add_class(&mut self, id: LabelClassId, class: Arc<Class>, handle: TimedLabel) {
        self.class_ids.insert(handle.class_id(), id);
        Arc::make_mut(&mut self.shapes).insert(class.label.clone(), id);
        self.classes.push(ClassEntry { handle, class });
    }

    fn apply(&mut self, delta: PendingLabelDelta) {
        for class in delta.classes {
            let id = self.classes.len() as LabelClassId;
            let handle = self
                .dictionary
                .intern(class.label.clone())
                .expect("validated class and ID");
            self.add_class(id, Arc::new(class), handle);
        }
        if !delta.atoms.is_empty() {
            Arc::make_mut(&mut self.atoms).extend(delta.atoms);
        }
        if !delta.policies.is_empty() {
            Arc::make_mut(&mut self.policies).extend(delta.policies);
        }
        if delta.position.grants != self.position.grants {
            delta.grants.apply(Arc::make_mut(&mut self.grant_state));
        }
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

impl LabelWriteTx<'_, '_> {
    /// Inserts a row whose timed labels all use the row's scalar expiry.
    /// A row with existing exact bindings requires an explicit replacement.
    pub fn upsert_row(&mut self, relation: RelationKey, row: &Row) -> Result<()> {
        self.upsert_with_bindings(relation, row, None)
    }

    /// Inserts a row and replaces its exact bindings with the bindings supplied.
    /// Timed labels at positions without a binding use the row's scalar expiry.
    pub fn upsert_row_with_deadlines(
        &mut self,
        relation: RelationKey,
        row: &Row,
        bindings: &[(LabelPosition, FactoredLabel)],
    ) -> Result<()> {
        self.upsert_with_bindings(relation, row, Some(bindings))
    }

    fn upsert_with_bindings(
        &mut self,
        relation: RelationKey,
        row: &Row,
        bindings: Option<&[(LabelPosition, FactoredLabel)]>,
    ) -> Result<()> {
        let writer = self.writer;
        self.mutate(|base, delta, db| {
            let mut by_position = BTreeMap::new();
            for (position, label) in bindings.unwrap_or_default() {
                if by_position.insert(*position, label).is_some() {
                    return Err(Error::Write("duplicate deadline binding for row label position"));
                }
            }
            let mut exact = Vec::new();
            for (position, id) in row_label_positions(row) {
                let class = delta.class(base, id)?;
                if let Some(label) = by_position.remove(&position) {
                    if !class.needs_expiry_binding || class.label != label.class_shape() {
                        return Err(Error::Write("deadline binding does not match a timed row label"));
                    }
                    exact.push((position.encode(), id, codec::encode_deadlines(label)?));
                } else if class.needs_expiry_binding && row.expiry.is_none_or(|expiry| expiry.0 < 0) {
                    return Err(Error::Write("row is missing its label deadline"));
                }
            }
            if !by_position.is_empty() {
                return Err(Error::Write("row has no label at a deadline binding position"));
            }
            if bindings.is_none() && !db.query(
                "SELECT 1 FROM label_deadlines WHERE lineage = ? AND relation = ? AND row_id = ? LIMIT 1",
                params![relation.lineage.0, relation.relation.0, row.id],
                |_| Ok(()),
            )?.is_empty() {
                return Err(Error::Write(
                    "replacement requires explicit deadline bindings",
                ));
            }
            writer.upsert(relation, row)?;
            for (position, id, bytes) in exact {
                db.execute(
                    "INSERT INTO label_deadlines (lineage, relation, row_id, class, position, binding)
                     VALUES (?, ?, ?, ?, ?, ?)",
                    params![relation.lineage.0, relation.relation.0, row.id, id, position, bytes],
                )?;
            }
            Ok(())
        })
    }

    /// Deletes a row and its exact deadline bindings in the same batch.
    pub fn delete_row(&mut self, relation: RelationKey, id: &[u8; 32]) -> Result<bool> {
        let writer = self.writer;
        self.mutate(|base, delta, _| {
            if let Some(row) = writer.get(relation, id)? {
                for (_, class) in row_label_positions(&row) {
                    delta.class(base, class)?;
                }
            }
            Ok(())
        })?;
        Ok(writer.delete(relation, id)?)
    }

    /// Interns a plain label and returns its durable ID for use in this batch.
    pub fn intern_class(&mut self, label: Label) -> Result<LabelClassId> {
        self.intern_factored_class(label, Vec::new())
    }

    /// Interns the class of a label whose expiry slots share one deadline.
    pub fn intern_factored_class(
        &mut self,
        label: Label,
        exchanges: Vec<Exchange>,
    ) -> Result<LabelClassId> {
        let label = self.mutate(|_, _, _| single_deadline(label, exchanges))?;
        self.intern_class_shape(&label)
    }

    /// Interns a resolved kernel label's shape. The row supplies its deadline bindings.
    pub fn intern_class_shape(&mut self, label: &FactoredLabel) -> Result<LabelClassId> {
        self.mutate(|base, delta, db| {
            let class = Class::from_label(label);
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
    pub fn record_policy(&mut self, key: PolicyKey, policy: PolicyDef) -> Result<()> {
        self.mutate(|base, delta, db| {
            if let Some(prior) = delta.policies.get(&key).or_else(|| base.policies.get(&key))
                && prior != &policy
                && (!retains_floor(&prior.integrity, &policy.integrity)
                    || prior.authorship != policy.authorship
                    || prior.represented_principal != policy.represented_principal
                    || prior.authorized_writers != policy.authorized_writers
                    || !can_update_store_label(&policy_label(prior)?, &policy_label(&policy)?))
            {
                return Err(Error::Write("Non-monotone store policy"));
            }
            let position = next_position(delta.position.policy)?;
            let bytes = codec::encode_policy(key, &policy)?;
            db.execute(
                "INSERT INTO policies VALUES (?, ?)",
                params![position, bytes],
            )?;
            delta.policies.insert(key, policy);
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
            let classes = &delta.classes;
            delta
                .grants
                .stage(&base.grant_state, record, |id| {
                    class_entry(base, classes, id).map(|class| &class.label)
                })
                .map_err(|error| Error::Write(error.check()))?;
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

impl PendingLabelDelta {
    fn class<'a>(&'a self, base: &'a LabelStore, id: LabelClassId) -> Result<&'a Class> {
        class_entry(base, &self.classes, id).ok_or(Error::Write("unknown durable row label class"))
    }
}

fn class_entry<'a>(
    base: &'a LabelStore,
    staged: &'a [Class],
    id: LabelClassId,
) -> Option<&'a Class> {
    let index = id as usize;
    if let Some(entry) = base.classes.get(index) {
        Some(&entry.class)
    } else {
        staged.get(index - base.classes.len())
    }
}

/// Deletes the deadline bindings of slots that a new layout removes or
/// redefines. They must stay until the layout is current.
pub(crate) fn retire_bindings(
    db: &Database,
    relation: RelationKey,
    previous: &crate::schema::Schema,
    schema: &crate::schema::Schema,
) -> crate::binding::Result<()> {
    let positions = db.query(
        "SELECT DISTINCT position FROM label_deadlines WHERE lineage = ? AND relation = ?",
        params![relation.lineage.0, relation.relation.0],
        |row| row.get::<_, i64>(0),
    )?;
    for position in positions {
        if !LabelPosition::kept(position, previous, schema) {
            db.execute(
                "DELETE FROM label_deadlines WHERE lineage = ? AND relation = ? AND position = ?",
                params![relation.lineage.0, relation.relation.0, position],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn row_label_positions(
    row: &Row,
) -> impl Iterator<Item = (LabelPosition, LabelClassId)> + '_ {
    use LabelPosition::*;
    let RowLabels {
        declared,
        derived,
        integrity,
        existence,
        link,
    } = row.labels;
    [
        (RowDeclared, declared),
        (RowDerived, derived),
        (RowIntegrity, integrity),
        (RowExistence, existence),
        (RowLink, link),
    ]
    .into_iter()
    .chain(
        row.field_labels
            .iter()
            .map(|(&field, &class)| (Field(field), class)),
    )
    .chain(row.reference_labels.iter().flat_map(
        |(
            &field,
            &ReferenceLabels {
                link,
                supplier,
                requirement,
            },
        )| {
            [
                (RefLink(field), link),
                (RefSupplier(field), supplier),
                (RefRequirement(field), requirement),
            ]
        },
    ))
    .chain(
        row.visibility
            .iter()
            .map(|(&index, &class)| (Visibility(index), class)),
    )
}

fn single_deadline(label: Label, exchanges: Vec<Exchange>) -> Result<FactoredLabel> {
    let label = class::factored(label, exchanges)?;
    let independent = {
        let mut deadlines = class::deadlines(&label);
        deadlines
            .next()
            .is_some_and(|first| deadlines.any(|deadline| deadline != first))
    };
    if independent {
        return Err(Error::Write(
            "independent deadlines require exact row bindings",
        ));
    }
    Ok(label)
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

/// Decodes the records after ID `last` directly from the row buffer under the
/// caller's stable snapshot. Without one it reads every record, so that the
/// caller also finds an ID that is too small.
fn scan_after(
    db: &binding::ReadOnlyDb<'_>,
    table: &'static str,
    column: &'static str,
    last: Option<usize>,
    mut visit: impl FnMut(Record<'_>) -> Result<()>,
) -> Result<()> {
    let first = last.map_or(i64::MIN, |last| last as i64 + 1);
    let mut rejected = None;
    db.scan(
        &format!("SELECT id, {column} FROM {table} WHERE id >= ? ORDER BY id"),
        [first],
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

#[test]
fn already_interned_labels_need_no_writer_transaction() -> Result<()> {
    let mut store = Store::open_in_memory()?;
    let mut classes = LabelStore::open(&store)?;
    let requested = [Label::default(), Label::default()];
    let ids = classes.intern_labels(&mut store, &requested)?;
    store.take_work();
    assert_eq!(classes.intern_labels(&mut store, &requested)?, ids);
    let work = store.take_work();
    assert_eq!((work.transactions, work.syncs), (0, 0));
    Ok(())
}
