//! Native administration of the reserved space instance (LIFE-63 through LIFE-72).
//! The space writer serializes the condition, the installing batch and publication
//! of its receipt.

#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, btree_map::Entry},
    sync::Arc,
};

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{
    bundle::{SourceBundle, content_hash},
    identity::Id,
    plan::{
        ExecutablePlan, InputDef, InputId, InputKind, InterfaceId, LineageId, PlanHash, RefKind,
        SiteId, SubPlanTarget, TypeDef, TypeId, VectorSource, decode_executable, encode_executable,
        executable_hash, executable_lineage,
    },
};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use commonfabric_core_store::space::writer_audit::{SaveApproval, WriterChanges};
use commonfabric_core_store::{
    binding::{
        self, Error, Row, SourceFiles, SourceInstall, SourcePlan, Store, StoredSourceBundle, Writer,
    },
    events::{Admission, AdmittedEvent, EventTarget},
    history::{self, Branch, BranchEvent, HOST, MergeReport, RecoveryReport, UndoReport},
    instances::{Binding, Instance, Labeled, Source, mint_instance},
    log::{self, EventOutcome, LoggedArgument, RefusalReason},
    schema::{
        RelationKey, Value,
        outcome::{Disposition, Limit, Reason, ReasonClass, Unsupported},
    },
    sequencer::{BatchLimits, DeriveHook, EventOverlay, QueuedEvent, RowId, Sequencer},
    signers::{self, SignedBy},
    space::Provenance,
};
use commonfabric_core_verify::{
    PlanRejection, PlanSchema, VerifiedPlan,
    upgrade::{
        Change as SchemaEdit, ConsumerContract, LabelBasis, LockSnapshot, LockUpgradeInput,
        RowWork, SchemaChange, UpgradeCheckInput, UpgradePlan, UpgradeRejection,
        compare::{Difference, Linked, loosened},
        verify_upgrade,
    },
    verify_plan,
};

use super::{
    PrincipalId, Role, Session, SpaceInstance, SpaceVerbId, projection, recompile::RECOMPILES,
    transaction::Invocation,
};
use crate::upgrade::can_upgrade_plan;
use commonfabric_core_store::space::AdminChange;

mod created;
use created::Created;
pub use created::{CreatedPlans, CreatedRefusal, CreatedSources, HeldBack};

type Hash = [u8; 32];
pub(super) const SAVE_HANDLER: u32 = 0;
const DESIGNATE_ROOT_HANDLER: u32 = u32::MAX;
const INVALID: Error = Error::Format("Inconsistent space administration journal");
const REHEARSAL: &[u8] = b"CF/branch/save/1";

#[derive(Debug)]
pub enum AdminError {
    Refused(ReasonClass),
    Denied(Reason),
    Save(SaveRefusal),
    Store(Error),
    History(history::Error),
}

impl std::fmt::Display for AdminError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(class) => f.write_str(class.name()),
            Self::Denied(reason) => f.write_str(reason.class().name()),
            Self::Save(refusal) => {
                let reason = match refusal {
                    SaveRefusal::TooLarge => Limit::CommitPages.name(),
                    _ => refusal.class().name(),
                };
                write!(f, "Save refused ({reason})")
            }
            Self::Store(error) => error.fmt(f),
            Self::History(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for AdminError {}

impl From<Reason> for AdminError {
    fn from(reason: Reason) -> Self {
        match reason.class() {
            class @ (ReasonClass::Role(_) | ReasonClass::NotFound) if reason.detail().is_none() => {
                Self::Refused(class)
            }
            _ => Self::Denied(reason),
        }
    }
}

impl From<ReasonClass> for AdminError {
    fn from(reason: ReasonClass) -> Self {
        Self::Refused(reason)
    }
}

impl From<Error> for AdminError {
    fn from(error: Error) -> Self {
        Self::Store(error)
    }
}

impl From<commonfabric_core_store::labels::Error> for AdminError {
    fn from(error: commonfabric_core_store::labels::Error) -> Self {
        if let commonfabric_core_store::labels::Error::Binding(error) = error {
            return Self::Store(error);
        }
        eprintln!("Cannot store the label of a space operation: {error}");
        Self::Store(Error::Format("space operation label"))
    }
}

impl From<history::Error> for AdminError {
    fn from(error: history::Error) -> Self {
        Self::History(error)
    }
}

type Result<T> = std::result::Result<T, AdminError>;

/// Refuses a request that needs the declarations of a stored plan whose form
/// this build no longer decodes.
fn undecodable(error: Error) -> AdminError {
    match error {
        Error::Plan(_) => ReasonClass::Unavailable.into(),
        error => AdminError::Store(error),
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SaveCondition {
    #[default]
    None,
    Absent,
    Revision(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct SaveRequest<'a> {
    pub client_event_id: &'a [u8],
    pub expected_plan_hash: Option<PlanHash>,
    pub condition: SaveCondition,
    pub check: bool,
    pub branch: Option<u64>,
    pub now_ms: i64,
}

/// What this compiler makes of the source that a space has installed (LIFE-96).
#[derive(Clone, Copy)]
pub struct Recompiled<'a> {
    /// The hash of the installed version's bundle.
    pub bundle: Hash,

    pub plan: &'a VerifiedPlan<'a>,

    /// The plans that it links, in any order.
    pub imports: &'a [SourcePlan<'a>],
}

/// Verified compiler output in dependency order, with the root last.
/// The host decodes the previous lock from the named bundle. A stale
/// snapshot cannot stand in for the current lock at the writer.
pub struct CompiledSave<'a> {
    pub plans: &'a [SourcePlan<'a>],
    pub files: &'a SourceFiles,
    pub compiler_version: &'a str,
    pub lock: &'a LockSnapshot<'a>,
    pub previous_lock: Option<(Option<Hash>, &'a LockSnapshot<'a>)>,

    pub recompiled: Option<Recompiled<'a>>,

    /// What the comparison of the created patterns needs besides `plans`.
    pub created: CreatedSources<'a>,

    /// Additional contracts supplied by the host. The writer derives local
    /// contracts directly from the durable bindings in its snapshot.
    pub consumers: &'a [ConsumerContract<'a>],
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveRefusal {
    Compile,
    Claim {
        actual: PlanHash,
    },
    Condition {
        present_revision: Option<u64>,
    },
    Upgrade(UpgradeRejection),
    MigrationRequired,
    /// Instances that the pattern created run `plan`. They cannot take the new
    /// version of their own pattern.
    Created {
        plan: PlanHash,
        reason: CreatedRefusal,
    },

    /// The compiler loosened this and the source did not. An owner, the source, or
    /// both state that no runtime update may (LIFE-91).
    HeldBack {
        difference: Difference,
        by_owner: bool,
        by_source: bool,
    },

    /// The installation did not fit in one commit (STORE-83).
    TooLarge,
}

impl SaveRefusal {
    pub fn class(self) -> ReasonClass {
        match self {
            Self::Condition { .. } => ReasonClass::Guard,
            Self::TooLarge => ReasonClass::Budget,
            _ => ReasonClass::Invalid,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct SaveCheck {
    pub diagnostics: Vec<String>,

    /// Holds the changes alone where the comparison refuses the plan.
    pub comparison: UpgradePlan,

    pub refusal: Option<SaveRefusal>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Saved {
    /// The effective owner on a save or apply, or the active lineage follow's issuer.
    /// A server recompile names `HOST`. At position zero the founder stands
    /// for configured plans.
    pub actor: PrincipalId,
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    pub revision: u64,
    pub bundle_id: Option<Hash>,
    /// Main batch, or the one-based position in the branch log.
    pub position: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum SaveResult {
    Saved {
        saved: Saved,
        /// Created instances have another version, or their tables another
        /// layout, even if the installed pattern has the same plan as before.
        moved: bool,
        /// Empty where an earlier delivery made the save.
        comparison: UpgradePlan,
    },
    Checked(SaveCheck),
    Rehearsed(Saved, UpgradePlan),
}

#[derive(Debug, Eq, PartialEq)]
pub struct LineageView {
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    pub revision: u64,
    pub has_bundle: bool,
    pub bundle_id: Option<Hash>,
    pub succession: Vec<Replaced>,

    /// An owner states that no runtime update may loosen it (LIFE-91).
    pub never_relax: bool,
}

/// The replacement of one plan of a lineage by the next (LIFE-62).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Replaced {
    pub predecessor: PlanHash,
    pub successor: PlanHash,
    pub same_bundle: bool,

    /// Whether the server compiled the successor from the predecessor's bundle
    /// (LIFE-90). Two releases with one bundle do not show that.
    pub by_host: bool,
}

impl Replaced {
    /// The link as the view of the lineages gives it: both hashes, and a byte
    /// that is two for a plan that the server compiled, one for another plan
    /// with the same bundle, and otherwise zero.
    pub fn encode(&self) -> [u8; 65] {
        let mut link = [0; 65];
        link[..32].copy_from_slice(&self.predecessor.0);
        link[32..64].copy_from_slice(&self.successor.0);
        link[64] = if self.by_host {
            2
        } else {
            self.same_bundle.into()
        };
        link
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstanceView {
    pub instance_id: Id,
    pub lineage: LineageId,
    pub owning_row: Option<Id>,
    pub created_by: PrincipalId,
    pub delegate: Option<PrincipalId>,
    pub created_at_position: u64,
    pub is_root: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryView {
    pub position: u64,
    pub time_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BranchView {
    pub branch_id: u64,
    pub base_batch: u64,
    pub created_by: PrincipalId,
    pub event_count: usize,
    pub recorded_effects_count: usize,
}

type PlanHistory = BTreeMap<LineageId, Vec<(u64, Option<Saved>)>>;
type BindingHistory = BTreeMap<(Id, InputId), Vec<(u64, PrincipalId)>>;

/// The plans that the lineages of a space have had.
#[derive(Clone)]
pub struct Code(pub(super) Arc<PlanHistory>);

impl PartialEq for Code {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

/// What the events of the space have installed and created. A copy for a read
/// shares the maps that grow with the space. A change during the read copies the
/// map that it touches once.
#[derive(Default)]
pub(super) struct Administration {
    pub(super) versions: Arc<PlanHistory>,
    receipts: HashMap<(PrincipalId, Hash), std::result::Result<Saved, SaveRefusal>>,
    creations: HashMap<(PrincipalId, Hash), (InstanceView, u64)>,
    pub(super) instances: Arc<BTreeMap<Id, InstanceView>>,
    binders: Arc<BindingHistory>,
    removed: Arc<HashMap<Id, std::ops::Range<u64>>>,
    // The lineages whose plans no runtime update may loosen, by an owner's
    // statement. Removing an instance ends none, because anyone who made an
    // instance can remove it.
    never_relax: BTreeSet<LineageId>,
    root_made: bool,
    root: Option<Id>,
    branches: BTreeMap<u64, PrincipalId>,
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    // The last principal authorizes a merge. The original sender owns
    // the signed retry key even when another owner admits the install.
    Install(
        LineageId,
        PlanHash,
        Option<Hash>,
        Option<Hash>,
        Option<PrincipalId>,
    ),
    Guard(LineageId, Hash, Option<u64>),
    Create(
        Id,
        LineageId,
        bool,
        Option<PrincipalId>,
        Option<(Hash, u64)>,
    ),
    Bind(Id, InputId),
    Remove(Id),
    Forget(LineageId),
    RuntimeUpdates(LineageId, bool),
}

#[derive(Clone, Copy)]
struct Pending {
    actor: PrincipalId,
    batch: u64,
    ingress: u64,
    change: Change,
}

impl Administration {
    pub(super) fn removed_instance(&self, id: Id) -> bool {
        self.removed.contains_key(&id)
    }

    /// The state for a read. It lacks the receipts of saves and creations, which
    /// only a repeated event looks up.
    pub(super) fn reading_copy(&self) -> Self {
        Self {
            versions: self.versions.clone(),
            receipts: Default::default(),
            creations: Default::default(),
            instances: self.instances.clone(),
            binders: self.binders.clone(),
            removed: self.removed.clone(),
            never_relax: self.never_relax.clone(),
            root_made: self.root_made,
            root: self.root,
            branches: self.branches.clone(),
        }
    }

    // Once the first managed update replaces the configured head, neither
    // source history nor the active plan identifies the old head reliably.
    // Keep its exact prefix with that update, including plan-only installs.
    fn configured_prefix(&self, lineage: LineageId) -> Option<Value> {
        if self.current(lineage)?.position != 0 {
            return None;
        }
        let entries = self.versions[&lineage].iter().map(|(_, saved)| {
            let saved = saved.as_ref()?;
            let mut bytes = saved.plan_hash.0.to_vec();
            if let Some(bundle) = saved.bundle_id {
                bytes.extend(bundle);
            }
            Some(Value::Bytes(bytes))
        });
        Some(Value::Array(entries.collect()))
    }

    // Releases and forget operations have no source save receipt to carry
    // the configured prefix. A position-zero row has no retry identity.
    fn configured_entry(
        &self,
        lineage: LineageId,
    ) -> Option<commonfabric_core_store::kept::Element> {
        let prefix = self.configured_prefix(lineage)?;
        let mut row = projection::row(content_hash(&lineage.0), 0, Value::Ref(lineage.0));
        row.fields.insert(4, prefix);
        Some(row)
    }

    pub(super) fn retain_configured(
        &self,
        writer: &Writer<'_>,
        lineage: LineageId,
    ) -> binding::Result<()> {
        if let Some(row) = self.configured_entry(lineage) {
            commonfabric_core_store::kept::SaveReceipt::new(&row)?.append(writer)?;
        }
        Ok(())
    }

    pub(super) fn current(&self, lineage: LineageId) -> Option<Saved> {
        self.versions.get(&lineage)?.last()?.1
    }

    /// Whether an editor who read `revision` knows the source that runs. What
    /// the host has installed since then has the same source (LIFE-90).
    fn holds_revision(&self, lineage: LineageId, revision: u64) -> bool {
        self.newest_first(lineage)
            .find(|saved| saved.actor != HOST || saved.revision <= revision)
            .is_some_and(|saved| saved.revision == revision)
    }

    /// The versions of `lineage` since it was last installed, newest first.
    pub(super) fn newest_first(&self, lineage: LineageId) -> impl Iterator<Item = Saved> + '_ {
        let versions = self.versions.get(&lineage).into_iter().flatten();
        // An entry without a version is a removal.
        versions.rev().map_while(|(_, saved)| *saved)
    }

    pub(super) fn running(&self) -> impl Iterator<Item = Saved> + '_ {
        self.versions
            .values()
            .filter_map(|versions| versions.last()?.1)
    }

    fn version_at(&self, lineage: LineageId, base: u64) -> Option<Saved> {
        let versions = self.versions.get(&lineage)?;
        let visible = versions.partition_point(|(position, _)| *position <= base);
        versions[..visible].last()?.1
    }

    pub(super) fn next_revision(&self, lineage: LineageId) -> binding::Result<u64> {
        self.versions
            .get(&lineage)
            .and_then(|versions| versions.iter().rev().find_map(|v| v.1))
            .map_or(0, |s| s.revision)
            .checked_add(1)
            .ok_or(INVALID)
    }

    pub(super) fn applied_release(
        &mut self,
        actor: PrincipalId,
        lineage: LineageId,
        plan: PlanHash,
        bundle: Option<Hash>,
        batch: u64,
    ) -> binding::Result<()> {
        self.apply(Pending {
            actor,
            batch,
            ingress: 0,
            change: Change::Install(lineage, plan, bundle, None, None),
        })
    }

    // Replay keeps refused guards but drops successful save keys below the floor.
    pub(super) fn retain_receipts(&mut self, floor: u64) {
        self.receipts.retain(|_, result| match result {
            Ok(saved) => saved.position >= floor,
            Err(_) => true,
        });
    }

    fn apply(&mut self, p: Pending) -> binding::Result<()> {
        self.apply_at(p, None)
    }

    fn apply_at(&mut self, p: Pending, recorded: Option<u64>) -> binding::Result<()> {
        let actor = p.actor;
        match p.change {
            Change::Install(lineage, plan_hash, bundle_id, event, merger) => {
                // A shortened restore can omit an earlier source-only save.
                // Never reuse a revision already returned to an editor.
                let next = self.next_revision(lineage)?;
                let revision = recorded.unwrap_or(next);
                if revision < next {
                    return Err(INVALID);
                }
                let saved = Saved {
                    actor: merger.unwrap_or(actor),
                    lineage,
                    plan_hash,
                    bundle_id,
                    revision,
                    position: p.batch,
                };
                Arc::make_mut(&mut self.versions)
                    .entry(lineage)
                    .or_default()
                    .push((p.batch, Some(saved)));
                if let Some(key) = event {
                    self.receipts.insert((actor, key), Ok(saved));
                }
            }
            Change::Guard(lineage, event, configured) => {
                let present_revision =
                    configured.or_else(|| self.current(lineage).map(|s| s.revision));
                self.receipts.insert(
                    (actor, event),
                    Err(SaveRefusal::Condition { present_revision }),
                );
            }
            Change::Create(instance_id, lineage, is_root, delegate, operation) => {
                if is_root && self.root_made {
                    return Err(INVALID);
                }
                self.root_made |= is_root;
                if is_root {
                    self.root = Some(instance_id);
                }
                Arc::make_mut(&mut self.instances).insert(
                    instance_id,
                    InstanceView {
                        instance_id,
                        lineage,
                        owning_row: None,
                        created_by: actor,
                        delegate,
                        created_at_position: p.batch,
                        is_root,
                    },
                );
                if let Some((key, position)) = operation {
                    self.creations
                        .insert((actor, key), (self.instances[&instance_id], position));
                }
            }
            Change::Bind(id, input) => {
                Arc::make_mut(&mut self.binders)
                    .entry((id, input))
                    .or_default()
                    .push((p.batch, actor));
            }
            Change::Remove(id) => {
                // On reopen, removals replay before configured genesis instances
                // are adopted. Those instances have no creation record.
                let created = Arc::make_mut(&mut self.instances)
                    .remove(&id)
                    .map_or(0, |i| i.created_at_position);
                Arc::make_mut(&mut self.removed).insert(id, created..p.batch);
                // Branches based before removal still need the binding history.
            }
            Change::Forget(lineage) => {
                self.receipts
                    .retain(|_, result| !matches!(result, Ok(saved) if saved.lineage==lineage));
                Arc::make_mut(&mut self.versions)
                    .entry(lineage)
                    .or_default()
                    .push((p.batch, None));
                self.never_relax.remove(&lineage);
            }
            Change::RuntimeUpdates(lineage, true) => {
                self.never_relax.insert(lineage);
            }
            Change::RuntimeUpdates(lineage, false) => {
                self.never_relax.remove(&lineage);
            }
        }
        Ok(())
    }
}

fn recorded_approval(
    row: &commonfabric_core_store::kept::Element,
) -> binding::Result<Option<SaveApproval>> {
    match row.fields.get(&7) {
        None => Ok(None),
        Some(Value::Bytes(bytes)) => Ok(Some(SaveApproval::decode(bytes)?)),
        _ => Err(INVALID),
    }
}

// A plan-only install can change the active head without appending to
// source history. It can also reuse a bundle from an earlier version.
fn configured_history(
    store: &Store,
    lineage: LineageId,
    active: Option<PlanHash>,
) -> binding::Result<Vec<(PlanHash, Option<Hash>)>> {
    let mut versions: Vec<_> = store
        .succession_history(lineage)?
        .into_iter()
        .map(|(h, b)| (h, Some(b)))
        .collect();
    if let Some(hash) = active
        && versions.last().is_none_or(|(h, _)| *h != hash)
    {
        versions.push((hash, store.source_bundle_hash(hash)?));
    }
    Ok(versions)
}

struct SaveIdentity {
    actor: PrincipalId,
    lineage: LineageId,
    key: [u8; 32],
    hash: PlanHash,
    bundle: [u8; 32],
    ingress: u64,
}

impl SaveIdentity {
    fn read(row: &commonfabric_core_store::kept::Element) -> binding::Result<Self> {
        let Some(Value::Bytes(data)) = row.fields.get(&1) else {
            return Err(INVALID);
        };
        let mut data = data.as_slice();
        let mut take = || {
            let (v, rest) = data.split_first_chunk::<32>().ok_or(INVALID)?;
            data = rest;
            Ok::<_, Error>(*v)
        };
        let actor = PrincipalId(take()?);
        let lineage = LineageId(take()?);
        let key = take()?;
        let hash = PlanHash(take()?);
        let bundle = take()?;
        let ingress = u64::from_le_bytes(data.try_into().map_err(|_| INVALID)?);
        Ok(Self {
            actor,
            lineage,
            key,
            hash,
            bundle,
            ingress,
        })
    }
}

/// The role that changes something in a space. A writer changes what is their
/// own.
fn role_over(own: bool) -> Role {
    if own { Role::Writer } else { Role::Owner }
}

fn principal(value: &Value) -> binding::Result<PrincipalId> {
    match value {
        Value::Bytes(bytes) => Ok(PrincipalId(
            bytes.as_slice().try_into().map_err(|_| INVALID)?,
        )),
        _ => Err(INVALID),
    }
}

impl Administration {
    fn adopt_prefix(
        &mut self,
        founder: PrincipalId,
        lineage: LineageId,
        prefix: &Value,
    ) -> binding::Result<()> {
        let Value::Array(entries) = prefix else {
            return Err(INVALID);
        };
        if entries.is_empty() || self.versions.contains_key(&lineage) {
            return Err(INVALID);
        }
        for entry in entries {
            let Some(Value::Bytes(bytes)) = entry else {
                return Err(INVALID);
            };
            let (hash, tail) = bytes.split_first_chunk::<32>().ok_or(INVALID)?;
            let bundle = if tail.is_empty() {
                None
            } else {
                Some(tail.try_into().map_err(|_| INVALID)?)
            };
            self.applied_release(founder, lineage, PlanHash(*hash), bundle, 0)?;
        }
        Ok(())
    }

    // Use the same managed history when a source worker takes over a
    // configured space. Legacy receipts have no writer approval field.
    fn replay(&mut self, store: &Store, founder: PrincipalId) -> binding::Result<bool> {
        let mut deleted = false;
        let mut changes = Vec::new();
        let (head, floor) = store.read(|s| Ok((s.image_positions()?, log::history_floor(s)?)))?;
        for (batch, actor, c) in store.admin_changes(0)? {
            let change = match c {
                AdminChange::Instantiate {
                    id,
                    lineage,
                    root,
                    delegate,
                } => Change::Create(Id::from_bytes(id), LineageId(lineage), root, delegate, None),
                AdminChange::Bind { instance, input } => {
                    Change::Bind(Id::from_bytes(instance), InputId(input))
                }
                AdminChange::Remove(id) => Change::Remove(Id::from_bytes(id)),
                AdminChange::Forget(id) => Change::Forget(LineageId(id)),
                AdminChange::Branch { id, .. } => {
                    self.branches.insert(id, actor);
                    continue;
                }
                AdminChange::Merge(id) | AdminChange::Discard(id) => {
                    self.branches.remove(&id);
                    continue;
                }
                AdminChange::Delete => {
                    deleted = true;
                    continue;
                }
                AdminChange::Install {
                    lineage,
                    plan,
                    bundle,
                    ..
                } => Change::Install(LineageId(lineage), PlanHash(plan), bundle, None, None),
            };
            changes.push((
                Pending {
                    actor,
                    batch,
                    change,
                    ingress: 0,
                },
                None,
            ));
        }
        for row in projection::load(store, projection::SAVES)?.into_values() {
            let batch = row.position;
            if batch == 0
                && let Some(Value::Ref(lineage)) = row.fields.get(&1)
            {
                self.adopt_prefix(
                    founder,
                    LineageId(*lineage),
                    row.fields.get(&4).ok_or(INVALID)?,
                )?;
                continue;
            }
            let SaveIdentity {
                actor,
                lineage,
                key,
                hash,
                bundle,
                ingress,
            } = SaveIdentity::read(&row)?;
            if batch > head.batch {
                continue;
            }
            if batch >= floor && store.read(|s| s.event_batch(ingress, actor))? != Some(batch) {
                continue;
            }
            if let Some(prefix) = row.fields.get(&4) {
                self.adopt_prefix(founder, lineage, prefix)?;
            }
            let change = if hash.0 == [0; 32] {
                let revision = match row.fields.get(&6) {
                    Some(Value::Bytes(bytes)) => Some(u64::from_le_bytes(
                        bytes.as_slice().try_into().map_err(|_| INVALID)?,
                    )),
                    None => None,
                    _ => return Err(INVALID),
                };
                Change::Guard(lineage, key, revision)
            } else {
                let merger = row.fields.get(&5).map(principal).transpose()?;
                Change::Install(
                    lineage,
                    hash,
                    Some(bundle),
                    (batch >= floor).then_some(key),
                    merger,
                )
            };
            let recorded = recorded_approval(&row)?.map(|a| a.revision);
            changes.push((
                Pending {
                    actor,
                    batch,
                    change,
                    ingress,
                },
                recorded,
            ));
        }
        for row in projection::load(store, projection::NEVER_RELAX)?.into_values() {
            if row.position <= head.batch {
                let pending = Pending {
                    actor: founder,
                    batch: row.position,
                    change: Change::RuntimeUpdates(LineageId(*row.id.as_bytes()), true),
                    ingress: 0,
                };
                changes.push((pending, None));
            }
        }
        changes.sort_by_key(|(p, _)| (p.batch, p.ingress));
        for (p, revision) in changes {
            self.apply_at(p, revision)?;
        }
        Ok(deleted)
    }
}

impl SpaceInstance {
    pub(super) fn open_admin(&mut self) -> binding::Result<()> {
        self.metadata.deleted |= self.admin.replay(&self.store, self.founder)?;
        if self.deleted() {
            return Ok(());
        }
        self.store.prepare_instances()?;
        // Adopt a store populated before its first administration turn.
        let mut held = BTreeMap::new();
        let mut uninstalled = BTreeMap::<_, Vec<_>>::new();
        for (hash, lineage) in self.store.retained_lineages()? {
            if self.admin.versions.contains_key(&lineage) {
                continue;
            }
            let active = self.store.active_plan(lineage)?;
            if active.is_some_and(|head| head != hash) {
                continue;
            }
            let bundle = self.store.source_bundle_hash(hash)?;
            if active.is_none() && bundle.is_none() {
                uninstalled.entry(lineage).or_default().push(hash);
                continue;
            }
            let versions = configured_history(&self.store, lineage, active)?;
            if !versions.is_empty() {
                held.insert(lineage, versions);
            }
        }
        for (lineage, plans) in uninstalled {
            if let Entry::Vacant(entry) = held.entry(lineage)
                && let Some(hash) = self.store.first_decodable(&plans)?
            {
                entry.insert(vec![(hash, None)]);
            }
        }
        for (lineage, versions) in held {
            for (hash, bundle) in versions {
                let p = Pending {
                    actor: self.founder,
                    ingress: 0,
                    batch: 0,
                    change: Change::Install(lineage, hash, bundle, None, None),
                };
                self.admin.apply(p)?;
            }
        }
        // Configured applications and an existing designation are genesis
        // instances. An explicit removal takes precedence on every reopen.
        let founder = self.store.root_founder()?.unwrap_or(self.founder);
        let configured = self
            .admin
            .versions
            .keys()
            .map(|&lineage| self.store.configured_instance(lineage))
            .collect::<binding::Result<Vec<_>>>()?;
        let (root, designated, mut instances) = self.store.read(|s| {
            let mut instances = Vec::new();
            for &id in &configured {
                if let Some(instance) = s.instance(id)? {
                    instances.push(instance);
                }
            }
            Ok((s.root_instance()?, s.has_root_event()?, instances))
        })?;
        if let Some(root) = root {
            if let Some(existing) = Arc::make_mut(&mut self.admin.instances).get_mut(&root.id) {
                existing.is_root = true;
                self.admin.root_made = true;
                self.admin.root = Some(root.id);
            }
            instances.push(root);
        }
        for instance in instances {
            if self.admin.instances.contains_key(&instance.id)
                || self.admin.removed.contains_key(&instance.id)
            {
                continue;
            }
            let p = Pending {
                actor: founder,
                ingress: 0,
                batch: 0,
                change: Change::Create(
                    instance.id,
                    instance.lineage,
                    Some(instance) == root,
                    None,
                    None,
                ),
            };
            self.admin.apply(p)?;
        }
        self.admin.root_made |= designated;
        Ok(())
    }

    /// The host applies this live directory check before resolving a
    /// top-level instance through a retained physical record.
    pub fn live_instance(&self, id: Id) -> bool {
        !self.fenced && !self.deleted() && self.admin.instances.contains_key(&id)
    }

    /// Whether the space has ever made its root. It makes one at most.
    pub fn root_made(&self) -> bool {
        self.admin.root_made
    }

    /// The root that the space made, also after its removal. A removed root
    /// that was designated after its creation is unknown after a restart.
    pub fn made_root(&self) -> Option<Id> {
        self.admin.root
    }

    /// Whether an event removed this top-level instance. An instance that is
    /// neither live nor removed has a record that this space could not adopt.
    pub fn removed_instance(&self, id: Id) -> bool {
        self.admin.removed_instance(id)
    }

    /// Enumerates the top-level instances that events have removed.
    pub fn removed_instances(&self) -> impl Iterator<Item = Id> + '_ {
        self.admin.removed.keys().copied()
    }

    /// Checks top-level membership at a main-line batch. Callers still check
    /// current authority and any branch-local removals.
    pub fn instance_at(&self, id: Id, batch: u64) -> bool {
        !self.fenced
            && !self.deleted()
            && (self
                .admin
                .instances
                .get(&id)
                .is_some_and(|i| i.created_at_position <= batch)
                || self
                    .admin
                    .removed
                    .get(&id)
                    .is_some_and(|life| life.contains(&batch)))
    }

    /// The host binds this principal when it evaluates owner-only writes.
    pub fn instance_creator(&self, id: Id) -> Option<PrincipalId> {
        self.live_instance(id)
            .then(|| self.admin.instances[&id].created_by)
    }

    pub(super) fn admission(&mut self, actor: PrincipalId) -> binding::Result<AdmittedEvent> {
        let target = EventTarget {
            instance: content_hash(super::SPACE_INSTANCE.as_bytes()),
            handler: SAVE_HANDLER,
            owning_row: None,
        };
        match self.reserve()?.admit(actor, target, None, 0, 0)? {
            Some(Admission::New(event)) => Ok(event),
            _ => Err(INVALID),
        }
    }

    fn next_batch(&self) -> binding::Result<u64> {
        self.store
            .read(|s| s.image_positions()?.batch.checked_add(1).ok_or(INVALID))
    }

    fn save_entry(
        admin: &Administration,
        p: Pending,
        lock: &[u8],
        imports: &[SourcePlan],
        approval: Option<SaveApproval>,
    ) -> binding::Result<commonfabric_core_store::kept::SaveReceipt> {
        let (lineage, hash, bundle, key) = match p.change {
            Change::Install(l, h, Some(b), Some(k), _) => (l, h.0, b, k),
            Change::Guard(l, k, _) => (l, [0; 32], [0; 32], k),
            _ => return Err(INVALID),
        };
        let mut bytes = [p.actor.0, lineage.0, key, hash, bundle].concat();
        bytes.extend(p.ingress.to_le_bytes());
        let id = content_hash(&p.batch.to_le_bytes());
        let mut row = projection::row(id, p.batch, Value::Bytes(bytes));
        row.fields.insert(2, Value::Bytes(lock.to_vec()));
        let mut hashes = Vec::new();
        for import in imports {
            hashes.extend(executable_hash(import.plan)?.0)
        }
        row.fields.insert(3, Value::Bytes(hashes));
        if let Change::Install(.., merger) = p.change {
            row.fields
                .insert(7, Value::Bytes(approval.ok_or(INVALID)?.encode()?));
            if let Some(prefix) = admin.configured_prefix(lineage) {
                row.fields.insert(4, prefix);
            }
            if let Some(owner) = merger {
                row.fields.insert(5, Value::Bytes(owner.0.to_vec()));
            }
        }
        // A configured plan may have no managed predecessor at replay.
        if let Change::Guard(.., Some(revision)) = p.change {
            row.fields
                .insert(6, Value::Bytes(revision.to_le_bytes().to_vec()));
        }
        commonfabric_core_store::kept::SaveReceipt::new(&row)
    }

    /// A standalone source worker uses the same private projection and
    /// replay format. Its eight-byte ingress is outside the 16-byte
    /// minimum for a client retry key.
    pub fn worker_save_receipt(
        store: &Store,
        admission: &AdmittedEvent,
        plans: &[SourcePlan],
        files: &SourceFiles,
        source: &commonfabric_core_store::binding::SourceBundleRecord,
        changes: WriterChanges,
    ) -> binding::Result<commonfabric_core_store::kept::SaveReceipt> {
        let (root, imports) = plans.split_last().ok_or(INVALID)?;
        let lineage = root.plan.header.lineage;
        let active = store.active_plan(lineage)?;
        // Source edits can share an executable. Only the first managed
        // edit has to reconstruct the configured prefix from the catalog.
        let mut base = Administration::default();
        let founder = store
            .space_genesis()?
            .map_or(admission.principal(), |g| g.first_owner);
        if base.replay(store, founder)? {
            return Err(INVALID);
        }
        if !base.versions.contains_key(&lineage) {
            for (hash, bundle) in configured_history(store, lineage, active)? {
                base.applied_release(founder, lineage, hash, bundle, 0)?;
            }
        } else if base.current(lineage).map(|s| s.plan_hash) != active {
            return Err(INVALID);
        }
        let revision = base.next_revision(lineage)?;
        let approval = SaveApproval {
            prior: active.map(|h| h.0),
            revision,
            provenance: None,
            changes,
        };
        let p = Pending {
            actor: admission.principal(),
            batch: store.read(|s| s.image_positions()?.batch.checked_add(1).ok_or(INVALID))?,
            ingress: admission.ingress(),
            change: Change::Install(
                root.plan.header.lineage,
                executable_hash(root.plan)?,
                Some(source.bundle_hash),
                Some(content_hash(&admission.ingress().to_le_bytes())),
                None,
            ),
        };
        Self::save_entry(&base, p, &files.lock, imports, Some(approval))
    }

    /// Read worker approvals from a trusted local image without a directory session.
    pub fn worker_approvals(store: &Store) -> binding::Result<Vec<(Saved, SaveApproval)>> {
        let mut result = vec![];
        for row in projection::load(store, projection::SAVES)?.into_values() {
            let Some(approval) = recorded_approval(&row)? else {
                continue;
            };
            let identity = SaveIdentity::read(&row)?;
            let saved = Saved {
                actor: identity.actor,
                lineage: identity.lineage,
                plan_hash: identity.hash,
                bundle_id: Some(identity.bundle),
                revision: approval.revision,
                position: row.position,
            };
            result.push((saved, approval));
        }
        result.sort_by_key(|(saved, _)| saved.position);
        Ok(result)
    }

    /// An absent field identifies a save from before writer records.
    pub fn save_approval(&self, actor: PrincipalId, saved: Saved) -> Result<Option<SaveApproval>> {
        self.owner(actor)?;
        let Some(row) = projection::get(
            &self.store,
            projection::SAVES,
            content_hash(&saved.position.to_le_bytes()),
        )?
        else {
            return Ok(None);
        };
        let identity = SaveIdentity::read(&row)?;
        if identity.lineage != saved.lineage
            || identity.hash != saved.plan_hash
            || Some(identity.bundle) != saved.bundle_id
            || row.position != saved.position
        {
            return Err(INVALID.into());
        }
        Ok(recorded_approval(&row)?)
    }

    /// A later edit can reuse the executable hash with different source.
    /// Return the lock and dependencies at the original save position.
    pub fn save_files(&self, actor: PrincipalId, saved: Saved) -> Result<(Vec<u8>, Vec<[u8; 32]>)> {
        self.owner(actor)?;
        if let Some(files) = self.release_files(saved)? {
            return Ok(files);
        }
        let row = projection::get(
            &self.store,
            projection::SAVES,
            content_hash(&saved.position.to_le_bytes()),
        )?
        .ok_or(INVALID)?;
        let (Some(Value::Bytes(lock)), Some(Value::Bytes(hashes))) =
            (row.fields.get(&2), row.fields.get(&3))
        else {
            return Err(INVALID.into());
        };
        Ok((lock.clone(), hashes.as_chunks::<32>().0.to_vec()))
    }

    fn write_admin(
        &mut self,
        call: Invocation,
        change: Change,
        write: impl FnOnce(&Writer<'_>) -> binding::Result<()>,
    ) -> Result<()> {
        let pending = Pending {
            actor: call.entry.principal(),
            batch: self.next_batch()?,
            ingress: call.entry.ingress(),
            change,
        };
        let (record, result) = match change {
            Change::Create(id, l, root, delegate, _) => (
                AdminChange::Instantiate {
                    id: *id.as_bytes(),
                    lineage: l.0,
                    root,
                    delegate,
                },
                Value::Bytes(id.as_bytes().to_vec()),
            ),
            Change::Bind(id, input) => (
                AdminChange::Bind {
                    instance: *id.as_bytes(),
                    input: input.0,
                },
                Value::Unit,
            ),
            Change::Remove(id) => (AdminChange::Remove(*id.as_bytes()), Value::Unit),
            Change::Forget(l) => (AdminChange::Forget(l.0), Value::Unit),
            _ => return Err(INVALID.into()),
        };
        call.commit(&mut self.store, |tx| {
            write(tx.writer)?;
            tx.record_admin(record)?;
            Ok(result)
        })?;
        self.admin.apply(pending)?;
        Ok(())
    }

    /// The index of the last installation of `plan` and its predecessors,
    /// newest first (LIFE-62, LIFE-100). Saves and releases that a follow
    /// installed share this order. Forgetting a lineage ends its history.
    pub fn versions_before(
        &self,
        lineage: LineageId,
        plan: PlanHash,
    ) -> Option<(usize, impl Iterator<Item = PlanHash> + '_)> {
        let versions = self.admin.versions.get(&lineage)?;
        let index = versions
            .iter()
            .rposition(|(_, saved)| saved.is_some_and(|s| s.plan_hash == plan))?;
        let earlier = versions[..index]
            .iter()
            .rev()
            .map_while(|(_, saved)| saved.map(|s| s.plan_hash));
        Some((index, earlier))
    }

    /// Managed changes of executable in revision order for each lineage.
    /// Configured plans can supply a predecessor but carry no owner admission.
    /// Forgetting a lineage breaks the predecessor link.
    pub fn installations(&self, actor: PrincipalId) -> Result<Vec<(PlanHash, Saved)>> {
        self.owner(actor)?;
        Ok(self.replacements().collect())
    }

    /// Each managed version that replaced another plan, after the hash of that
    /// plan.
    pub(super) fn replacements(&self) -> impl Iterator<Item = (PlanHash, Saved)> + '_ {
        let pairs = self.admin.versions.values().flat_map(|v| v.windows(2));
        pairs.filter_map(|pair| match pair {
            [(_, Some(prior)), (_, Some(saved))]
                if saved.position != 0 && prior.plan_hash != saved.plan_hash =>
            {
                Some((prior.plan_hash, *saved))
            }
            _ => None,
        })
    }

    /// An owner states this for the space, including every rehearsal (LIFE-91).
    pub fn runtime_update_statements(&self, actor: PrincipalId) -> Result<&BTreeSet<LineageId>> {
        self.require(actor, Role::Reader)?;
        Ok(&self.admin.never_relax)
    }

    pub fn lineages(&self, actor: PrincipalId) -> Result<Vec<LineageView>> {
        self.owner(actor)?;
        Ok(self
            .admin
            .versions
            .iter()
            .filter_map(|(&lineage, versions)| {
                let s = self.admin.current(lineage)?;
                let mut succession = Vec::new();
                let mut last: Option<Saved> = None;
                for &(_, version) in versions {
                    if let (Some(old), Some(new)) = (last, version) {
                        if old.plan_hash != new.plan_hash {
                            let same_bundle =
                                old.bundle_id.is_some() && old.bundle_id == new.bundle_id;
                            succession.push(Replaced {
                                predecessor: old.plan_hash,
                                successor: new.plan_hash,
                                same_bundle,
                                by_host: same_bundle && new.actor == HOST,
                            });
                        }
                    } else {
                        succession.clear();
                    }
                    last = version;
                }
                Some(LineageView {
                    lineage,
                    plan_hash: s.plan_hash,
                    revision: s.revision,
                    has_bundle: s.bundle_id.is_some(),
                    bundle_id: s.bundle_id,
                    succession,
                    never_relax: self.admin.never_relax.contains(&lineage),
                })
            })
            .collect())
    }

    /// Finds the revision that supplies a plan or one of its imports.
    /// The session provides its effective role and the visibility of each
    /// instance, including its existence label (LABEL-96).
    /// An owner can read an unused lineage.
    pub fn readable_revision(
        &self,
        role: Role,
        plan: PlanHash,
        mut visible: impl FnMut(Id) -> Option<PlanHash>,
    ) -> binding::Result<Option<Saved>> {
        if self.fenced || self.deleted() || !role.can_read() {
            return Ok(None);
        }
        let head = self.admin.running().find(|s| s.plan_hash == plan);
        let head = if let Some(saved) = head {
            saved
        } else {
            let Some(bytes) = self.executable_bytes(plan)? else {
                return Ok(None);
            };
            if content_hash(&bytes) != plan.0 {
                return Err(INVALID);
            }
            let Some(saved) = self.admin.current(executable_lineage(&bytes)?) else {
                return Ok(None);
            };
            saved
        };
        let versions = || self.admin.newest_first(head.lineage);
        let mut instances = self
            .admin
            .instances
            .values()
            .filter(|i| i.lineage == head.lineage)
            .filter_map(|i| visible(i.instance_id).map(|hash| (hash, i)));
        if let Some(saved) = versions().find(|s| s.plan_hash == plan) {
            let readable =
                role.is_owner() && saved == head || instances.any(|(hash, _)| hash == plan);
            return Ok(readable.then_some(saved));
        }
        // Several revisions may import the same declaration. Check visibility
        // once per instance and return the newest readable installation.
        let mut visible_plans = Vec::new();
        for saved in versions() {
            let imports = self.lineage_imports(saved)?;
            let linked = if saved.position == 0 {
                saved.bundle_id.is_some()
                    && saved.bundle_id == self.store.source_bundle_hash(plan)?
            } else {
                imports.contains(&plan.0)
            };
            if !linked {
                continue;
            }
            if role.is_owner() && saved == head {
                return Ok(Some(saved));
            }
            for (hash, instance) in instances.by_ref() {
                let position = self
                    .store
                    .read(|s| s.last_move(instance.instance_id))?
                    .unwrap_or(instance.created_at_position);
                visible_plans.push((hash, position));
            }
            for &(hash, position) in &visible_plans {
                if hash == saved.plan_hash {
                    return Ok(Some(saved));
                }
                // A created instance and its dependencies come from the
                // installation that last moved it, or the one that created it.
                if self.admin.version_at(saved.lineage, position) == Some(saved)
                    && (imports.contains(&hash.0)
                        || (saved.position == 0
                            && self.store.source_bundle_hash(hash)? == saved.bundle_id))
                {
                    return Ok(Some(saved));
                }
            }
        }
        Ok(None)
    }

    /// Reads the current bundle for an administrative operation on the lineage.
    pub fn source(
        &self,
        actor: PrincipalId,
        lineage: LineageId,
    ) -> Result<(Saved, StoredSourceBundle)> {
        let role = self.require_role(actor)?;
        let saved = self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        let saved = self
            .readable_revision(role, saved.plan_hash, |_| None)?
            .ok_or(ReasonClass::NotFound)?;
        let bundle = saved.bundle_id.ok_or(ReasonClass::NotFound)?;
        let source = self.saved_source(saved.plan_hash, bundle)?.ok_or(INVALID)?;
        Ok((saved, source))
    }

    /// The source from which `plan` was saved as the bundle `id`, if the space
    /// still has it. A release and a later save can run one plan from different
    /// sources. The caller checks who may read it.
    pub fn saved_source(
        &self,
        plan: PlanHash,
        id: Hash,
    ) -> binding::Result<Option<StoredSourceBundle>> {
        let saved = |b: &StoredSourceBundle| b.bundle_hash == id;
        Ok(match self.installed_source(plan)?.filter(saved) {
            Some(source) => Some(source),
            None => self.store.source_bundle(plan)?.filter(saved),
        })
    }

    /// Enumerates handler destinations for a host-triggered change.
    pub fn rule_instances(&self) -> impl Iterator<Item = InstanceView> + '_ {
        self.admin
            .instances
            .values()
            .copied()
            .filter(|i| self.live_instance(i.instance_id))
    }

    pub fn instances(&self, actor: PrincipalId) -> Result<Vec<InstanceView>> {
        self.owner(actor)?;
        Ok(self.admin.instances.values().copied().collect())
    }

    /// Lists the retained batches. Reads only the header of each, not its
    /// inputs or changes.
    pub fn history(&self, actor: PrincipalId) -> Result<Vec<HistoryView>> {
        self.owner(actor)?;
        Ok(self.store.read(|s| {
            let head = s.image_positions()?;
            (log::history_floor(s)?.max(1)..=head.batch)
                .map(|position| {
                    Ok(HistoryView {
                        position,
                        time_ms: log::batch_time(s, position)?,
                    })
                })
                .collect()
        })?)
    }

    /// Loads a managed installation's exact dependency list for comparison.
    /// Configured roots may have only the hashes in their subplan declarations.
    pub fn schema_imports(
        &self,
        saved: Saved,
        root: &ExecutablePlan,
    ) -> binding::Result<Vec<(PlanHash, ExecutablePlan)>> {
        let hashes = self.lineage_imports(saved)?;
        if hashes.is_empty() {
            return self.referenced_imports(root, &[]);
        }
        hashes
            .into_iter()
            .map(|hash| {
                let hash = PlanHash(hash);
                Ok((hash, self.plan(hash)?))
            })
            .collect()
    }

    /// Reads a stored plan for a request that needs its declarations.
    fn known_plan(&self, hash: PlanHash) -> Result<ExecutablePlan> {
        self.plan(hash).map_err(undecodable)
    }

    pub fn plan(&self, hash: PlanHash) -> binding::Result<ExecutablePlan> {
        self.created_plans().plan(hash)
    }

    fn referenced_imports(
        &self,
        root: &ExecutablePlan,
        candidates: &[SourcePlan<'_>],
    ) -> binding::Result<Vec<(PlanHash, ExecutablePlan)>> {
        self.created_plans().referenced_imports(root, candidates)
    }
}

impl CreatedPlans<'_> {
    // A root-only rehearsal can reuse some dependencies from the candidate
    // and others from retained storage. Resolve each by its own identity.
    fn referenced_imports(
        &self,
        root: &ExecutablePlan,
        candidates: &[SourcePlan<'_>],
    ) -> binding::Result<Vec<(PlanHash, ExecutablePlan)>> {
        let mut available = BTreeMap::new();
        for source in candidates {
            available.insert(executable_hash(source.plan)?, source.plan);
        }
        let mut ordered = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut stack = vec![];
        let push = |stack: &mut Vec<_>, plan: &ExecutablePlan| {
            for sub in plan.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target {
                    stack.push((hash, None));
                }
            }
        };
        push(&mut stack, root);
        while let Some((hash, pending)) = stack.pop() {
            if let Some(plan) = pending {
                ordered.push((hash, plan));
            } else if seen.insert(hash) {
                let plan = match available.get(&hash) {
                    Some(plan) => (*plan).clone(),
                    None => self.plan(hash)?,
                };
                let index = stack.len();
                push(&mut stack, &plan);
                stack.insert(index, (hash, Some(plan)));
            }
        }
        Ok(ordered)
    }

    fn plan(&self, hash: PlanHash) -> binding::Result<ExecutablePlan> {
        let bytes = self
            .store
            .read(|s| super::following::executable_bytes(s, hash))?
            .ok_or(INVALID)?;
        if content_hash(&bytes) != hash.0 {
            return Err(INVALID);
        }
        Ok(decode_executable(&bytes)?)
    }
}

// The verified session can expire while the host checks a large plan.
// Recheck it under the writer after comparison, before reserving ingress.
pub(super) struct SaveAuthority<F> {
    /// The bundle that the server itself compiled again. No principal saves
    /// then, so no role is checked, and a followed lineage stays followed.
    pub host: Option<Hash>,
    pub merger_provenance: Option<Provenance>,
    pub merger: Option<PrincipalId>,
    pub current: F,
}

impl SpaceInstance {
    /// Lets an asynchronous host answer a retry before scheduling compilation.
    /// The writer repeats the lookup when it receives the finished compile.
    pub fn saved_receipt(&self, actor: PrincipalId, event: &[u8]) -> Result<Option<Saved>> {
        self.owner(actor)?;
        self.admin
            .receipts
            .get(&(actor, content_hash(event)))
            .copied()
            .transpose()
            .map_err(AdminError::Save)
    }

    /// The plan's hash and the source of the version of `lineage` that was
    /// current at batch `base`, where the plan is known to come from the source.
    pub fn compiled_version(
        &self,
        lineage: LineageId,
        base: u64,
    ) -> binding::Result<Option<(PlanHash, StoredSourceBundle)>> {
        let Some(saved) = self.admin.version_at(lineage, base) else {
            return Ok(None);
        };
        let Some(bundle) = saved.bundle_id else {
            return Ok(None);
        };
        if !self.compiled_from_bundle(saved)? {
            return Ok(None);
        }
        let source = self.saved_source(saved.plan_hash, bundle)?;
        Ok(source.map(|source| (saved.plan_hash, source)))
    }

    /// Returns true if a server compiled this version's plan from its bundle.
    /// A save did, and leaves a receipt that names both. A release brings the
    /// two separately, so a server has to compile its bundle first (LIFE-97).
    fn compiled_from_bundle(&self, saved: Saved) -> binding::Result<bool> {
        if self.compared_release(&saved)? {
            return Ok(true);
        }
        let id = content_hash(&saved.position.to_le_bytes());
        let Some(row) = projection::get(&self.store, projection::SAVES, id)? else {
            return Ok(false);
        };
        let receipt = SaveIdentity::read(&row)?;
        Ok(receipt.lineage == saved.lineage
            && receipt.hash == saved.plan_hash
            && Some(receipt.bundle) == saved.bundle_id)
    }

    /// Restores the exact lock and linked hashes from a private installation.
    pub fn branch_installation(
        &self,
        actor: PrincipalId,
        id: u64,
        key: &[u8],
    ) -> Result<Option<Installation>> {
        self.owner(actor)?;
        let branch = self.open_branch(actor, id)?;
        Ok(branch_installation_receipt(branch.events(), actor, key)?)
    }

    /// The compile hook runs once for a fresh request. A check never opens
    /// the sequencer, whose writer epoch would itself be a durable change.
    pub fn save<'a>(
        &mut self,
        session: Session,
        request: SaveRequest<'_>,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<SaveResult> {
        self.save_as(
            session.principal,
            request,
            None,
            None,
            SaveAuthority {
                host: None,
                merger_provenance: None,
                merger: None,
                current: || true,
            },
            compile,
        )
    }

    /// Drains a queue turn under one exclusive borrow. The store requires
    /// one source installation per durable batch. Each following guard
    /// observes the preceding decision, including source-only edits.
    pub fn save_batch<'a, 'b, F>(
        &mut self,
        requests: impl IntoIterator<Item = (Session, SaveRequest<'b>, F)>,
    ) -> Vec<Result<SaveResult>>
    where
        F: FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    {
        requests
            .into_iter()
            .map(|(actor, request, compile)| self.save(actor, request, compile))
            .collect()
    }

    /// The socket has verified the signature over this installation request.
    pub fn save_authenticated<'a>(
        &mut self,
        session: Session,
        request: SaveRequest<'_>,
        signer: Option<SignedBy>,
        provenance: Option<Provenance>,
        current: impl FnOnce() -> bool,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<SaveResult> {
        self.save_as(
            session.principal,
            request,
            signer.map(Box::new),
            provenance,
            SaveAuthority {
                host: None,
                merger_provenance: None,
                merger: None,
                current,
            },
            compile,
        )
    }

    pub(super) fn save_as<'a>(
        &mut self,
        actor: PrincipalId,
        request: SaveRequest<'_>,
        signer: Option<Box<SignedBy>>,
        provenance: Option<Provenance>,
        authority: SaveAuthority<impl FnOnce() -> bool>,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<SaveResult> {
        let host = authority.host;
        if host.is_none() {
            self.owner(actor)?;
        }
        if !(16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&request.client_event_id.len()) {
            return Err(ReasonClass::Invalid.into());
        }
        let key = content_hash(request.client_event_id);
        let branch = request
            .branch
            .map(|id| self.open_branch(actor, id))
            .transpose()?;
        if !request.check && host.is_none() {
            if let Some(branch) = &branch {
                if let Some((index, event)) =
                    branch_save(branch.events(), actor, request.client_event_id)
                {
                    let (saved, ..) = rehearsal(event, index).map_err(undecodable)?;
                    return Ok(SaveResult::Saved {
                        saved,
                        moved: false,
                        comparison: Default::default(),
                    });
                }
            } else if let Some(saved) = self.saved_receipt(actor, request.client_event_id)? {
                return Ok(SaveResult::Saved {
                    saved,
                    moved: false,
                    comparison: Default::default(),
                });
            }
        }
        let compiled = match compile() {
            Ok(c) => c,
            Err(diagnostics) => {
                return Ok(SaveResult::Checked(SaveCheck {
                    diagnostics,
                    comparison: Default::default(),
                    refusal: Some(SaveRefusal::Compile),
                }));
            }
        };
        let (root, imports) = compiled.plans.split_last().ok_or(ReasonClass::Invalid)?;
        if compiled.compiler_version.is_empty()
            || compiled.plans.iter().any(|item| {
                item.export.is_empty() || !compiled.files.modules.contains_key(item.entry)
            })
            || imports.iter().any(|item| {
                verify_plan(item.plan)
                    .and_then(|plan| plan.admit_new())
                    .is_err()
            })
        {
            return Err(ReasonClass::Invalid.into());
        }
        let candidate = verify_plan(root.plan).map_err(|_| ReasonClass::Invalid)?;
        candidate.admit_new().map_err(|_| ReasonClass::Invalid)?;
        let lineage = candidate.header.lineage;
        if !request.check && host.is_none() && self.store.is_lineage_followed(lineage.0)? {
            return Err(ReasonClass::Guard.into());
        }
        let plan_hash = candidate.hash();
        // Replay admits the signed save under the sender's current role
        // (LIFE-22, LIFE-23). The merging owner approves the exact successor.
        if host.is_none()
            && !can_upgrade_plan(
                self.store.members(),
                authority.merger.unwrap_or(actor),
                self.space_id(),
                lineage,
                &candidate,
            )
        {
            return Err(ReasonClass::Role(Role::Owner).into());
        }
        let source = compiled.files.record(compiled.compiler_version)?;
        if host.is_some_and(|bundle| bundle != source.bundle_hash) {
            return Err(ReasonClass::Invalid.into());
        }
        let claim = request
            .expected_plan_hash
            .filter(|h| *h != plan_hash)
            .map(|_| SaveRefusal::Claim { actual: plan_hash });
        if !request.check
            && let Some(reason) = claim
        {
            return Err(AdminError::Save(reason));
        }

        let base = branch.as_ref().map_or(u64::MAX, Branch::base_batch);
        let mut previous = None;
        let mut revision = 0;
        if let Some(versions) = self.admin.versions.get(&lineage) {
            for &(_, version) in versions
                .iter()
                .take_while(|(position, _)| *position <= base)
            {
                previous = version;
                if let Some(v) = version {
                    revision = v.revision;
                }
            }
        }
        let mut private = None;
        let mut peers = BTreeMap::<LineageId, (Saved, PrivatePlan<'_>)>::new();
        let mut removed = Vec::new();
        if let Some(branch) = &branch {
            let instance = reserved_instance(&self.store)?;
            for (index, event) in branch.events().iter().enumerate() {
                if event.target == b"cf-space/remove" {
                    let [arg] = event.arguments.as_slice() else {
                        return Err(INVALID.into());
                    };
                    removed.push(arg.value.as_slice().try_into().map_err(|_| INVALID)?);
                }
                let Some(BranchInstallation {
                    saved,
                    plan,
                    executable,
                    ..
                }) = decode_branch_installation(instance, event, index, |peer| {
                    peers
                        .get(&peer)
                        .map(|(saved, _)| *saved)
                        .or_else(|| self.admin.version_at(peer, base))
                        .map_or(0, |saved| saved.revision)
                })?
                else {
                    continue;
                };
                peers.insert(saved.lineage, (saved, executable));
                if saved.lineage == lineage {
                    previous = Some(saved);
                    revision = saved.revision;
                    private = Some(plan);
                }
            }
        }
        let current = match (private, previous) {
            (Some(plan), _) => Some(plan),
            (_, Some(saved)) => Some(self.known_plan(saved.plan_hash)?),
            _ => None,
        };
        let prior = current
            .as_ref()
            .zip(previous)
            .map(|(plan, saved)| -> Result<_> {
                // Read the closure at the chosen revision, including a branch's
                // frozen base. A stored schema grants no execution authority.
                let dependencies = match peers.get(&lineage) {
                    None => self.schema_imports(saved, plan).map_err(undecodable)?,
                    Some((_, private)) if private.imports.is_empty() => self
                        .referenced_imports(plan, imports)
                        .map_err(undecodable)?,
                    Some((_, private)) => private
                        .imports
                        .iter()
                        .map(|arg| {
                            Ok((
                                PlanHash(content_hash(&arg.value)),
                                decode_executable(&arg.value)?,
                            ))
                        })
                        .collect::<binding::Result<Vec<_>>>()
                        .map_err(undecodable)?,
                };
                PlanSchema::stored_bundle(plan, saved.plan_hash, &dependencies).map_err(|reason| {
                    match reason {
                        PlanRejection::HashMismatch => INVALID.into(),
                        // This build refuses the declarations themselves.
                        _ => ReasonClass::Unavailable.into(),
                    }
                })
            })
            .transpose()?;
        let verified = prior.as_ref().unwrap_or(&candidate);
        let prior_lock = match previous {
            None => Some(compiled.lock),
            Some(saved) => compiled
                .previous_lock
                .filter(|(bundle, _)| *bundle == saved.bundle_id)
                .map(|(_, lock)| lock),
        };
        let broken_binding = |plan: &VerifiedPlan<'_>| {
            if branch.is_none() {
                let gone = |id| self.removed_instance(id);
                let moves = crate::upgrade::Moves::installed(verified, plan);
                let broken = crate::upgrade::broken_binding(&self.store, &gone, &moves)?;
                return Ok(broken.map(|broken| broken.reason));
            }
            crate::upgrade::broken_branch_binding(self, base, &removed, verified, plan, |peer| {
                peers
                    .get(&peer)
                    .map(|(saved, bytes)| (saved.plan_hash, Some(*bytes)))
                    .or_else(|| Some((self.admin.version_at(peer, base)?.plan_hash, None)))
            })
        };
        let update = match (compiled.recompiled, previous) {
            (Some(update), Some(saved))
                if host.is_none()
                    && saved.bundle_id == Some(update.bundle)
                    && !peers.contains_key(&lineage)
                    && self.compiled_from_bundle(saved)? =>
            {
                Some((saved, update))
            }
            _ => None,
        };
        // A label that only the compiler loosened is no refusal, where the
        // recompiled plan could itself be installed (LIFE-96, §8.15.12.1).
        let labels = match update {
            Some((_, update)) if broken_binding(update.plan)?.is_none() => {
                LabelBasis::Recompiled(update.plan)
            }
            _ => LabelBasis::Installed,
        };
        let comparison = prior_lock
            .ok_or(UpgradeRejection::InvalidLock)
            .and_then(|lock| {
                let mut input = UpgradeCheckInput::new(
                    verified,
                    &candidate,
                    LockUpgradeInput {
                        current: lock,
                        candidate: compiled.lock,
                    },
                );
                input.consumers = compiled.consumers;
                input.labels = labels;
                verify_upgrade(&input)
            });
        let broken = if comparison.is_err() || prior.is_none() || branch.is_none() {
            // `created_upgrades` checks the bindings of the space itself.
            None
        } else {
            broken_binding(&candidate)?
        };
        // A save on a branch leaves the created patterns to its merge.
        let mut created = Ok(Created::default());
        if comparison.is_ok()
            && branch.is_none()
            && let (Some(previous), Some(prior)) = (previous, &current)
        {
            let versions = crate::upgrade::Versions {
                old: verified,
                new: &candidate,
            };
            let candidates = imports
                .iter()
                .map(|item| verify_plan(item.plan).map_err(|_| INVALID))
                .collect::<binding::Result<Vec<_>>>()?;
            created = self.created_plans().created_upgrades(
                &compiled,
                &|id| self.removed_instance(id),
                || {
                    let imports = self.schema_imports(previous, prior)?;
                    Ok(imports.into_iter().map(|(hash, _)| hash).collect())
                },
                versions,
                labels,
                &candidates,
            )?;
        }
        let comparison = broken.map_or(comparison, Err);
        let (mut comparison, mut refusal) = match comparison {
            Ok(report) => (report, None),
            Err(reason) => {
                // The comparator stops before emitting a missing-default
                // field. Include that declaration in the refused preview.
                use commonfabric_core_verify::upgrade::Target;
                let mut report = UpgradePlan::default();
                if let UpgradeRejection::MissingDefault(target @ Target::Field(relation, field)) =
                    reason
                {
                    let slot = &candidate.relations[&relation].fields[&field];
                    report.changes.push(SchemaChange {
                        target,
                        change: SchemaEdit::AddedField {
                            default: slot.default,
                            floor: slot.floor,
                        },
                    });
                }
                (report, Some(SaveRefusal::Upgrade(reason)))
            }
        };
        // A host installs the result of recompiling the stored source itself.
        // A save can take back what that compile loosens (LIFE-91).
        let runtime = if host.is_some() {
            previous.map(|saved| (saved, root.plan, imports))
        } else {
            update.map(|(saved, update)| (saved, update.plan.executable(), update.imports))
        };
        if refusal.is_none()
            && let Some((saved, next, linked)) = runtime
        {
            let mut held = self.held_back(saved, verified, next, linked)?;
            if host.is_none() && !held.is_empty() {
                let left = self.held_back(saved, verified, root.plan, imports)?;
                held.retain(|difference| left.contains(difference));
            }
            if let Some(first) = held.first() {
                let by_owner = self.admin.never_relax.contains(&lineage);
                let by_source = !by_owner
                    || self
                        .loosened(saved, verified, (next, linked), false)?
                        .contains(first);
                refusal = Some(SaveRefusal::HeldBack {
                    difference: first.1,
                    by_owner,
                    by_source,
                });
            }
        }
        // A source installation can only apply changes that need no
        // per-row migration. Never bypass the migration engine's floors.
        let changes = &comparison.changes;
        if changes
            .iter()
            .any(|c| c.row_work() != RowWork::NoRowRewrite)
            || (refusal.is_none()
                && branch.is_none()
                && changes
                    .iter()
                    .any(|c| matches!(c.change, SchemaEdit::AddedField { .. }))
                && self.store.read(|s| s.needs_column_migration(root.plan))?)
        {
            refusal = Some(SaveRefusal::MigrationRequired);
        }
        // The comparison of the plans can accept what the tables cannot hold.
        if refusal.is_none() && previous.is_some() {
            use commonfabric_core_verify::upgrade::Target;
            let earlier = branch.is_some().then(|| verified.executable());
            let field = (self.store).read(|s| binding::changed_type(s, earlier, root.plan))?;
            refusal = field.map(|(relation, field)| {
                let target = Target::Field(relation, field);
                SaveRefusal::Upgrade(UpgradeRejection::IncompatibleTypeWithoutMigration(target))
            });
        }
        let mut upgrades = Vec::new();
        match created {
            Ok(created) => {
                upgrades = created.upgrades;
                for target in created.open_to_reader {
                    if !comparison.open_to_reader.contains(&target) {
                        comparison.open_to_reader.push(target);
                    }
                }
                // Two patterns that share a list report its changes twice.
                for (all, more) in [
                    (&mut comparison.changes, created.changes),
                    (&mut comparison.by_runtime, created.by_runtime),
                ] {
                    let known = all.len();
                    for change in more {
                        if !all[..known].contains(&change) {
                            all.push(change);
                        }
                    }
                }
            }
            Err(reason) => {
                comparison = UpgradePlan::default();
                refusal.get_or_insert(reason);
            }
        }
        let present_revision = previous.map(|s| s.revision);
        let matches = match request.condition {
            SaveCondition::None => true,
            SaveCondition::Absent => previous.is_none(),
            SaveCondition::Revision(expected) if branch.is_none() && host.is_none() => {
                self.admin.holds_revision(lineage, expected)
            }
            SaveCondition::Revision(expected) => present_revision == Some(expected),
        };
        if !matches {
            refusal = Some(SaveRefusal::Condition { present_revision });
        }
        if !(authority.current)() {
            return Err(ReasonClass::ENDED.into());
        }
        let merger = authority.merger;
        if request.check {
            return Ok(SaveResult::Checked(SaveCheck {
                diagnostics: compiled.diagnostics,
                comparison,
                refusal: claim.or(refusal),
            }));
        }
        if let Some(reason) = refusal {
            if !matches && branch.is_none() {
                let mut call =
                    self.handler_invocation(actor, SAVE_HANDLER, None, key, request.now_ms)?;
                call.set_proof(signer, provenance);
                let p = Pending {
                    actor,
                    batch: self.next_batch()?,
                    ingress: call.entry.ingress(),
                    change: Change::Guard(
                        lineage,
                        key,
                        previous.filter(|v| v.position == 0).map(|v| v.revision),
                    ),
                };
                let receipt = Self::save_entry(&self.admin, p, &[], &[], None)?;
                Sequencer::open(&mut self.store, Default::default())?.submit_space(
                    &call.event(None),
                    EventOverlay::new(EventOutcome::Refused(RefusalReason::from(
                        ReasonClass::Guard,
                    ))),
                    commonfabric_core_store::sequencer::BatchOptions {
                        write_plane: Some(Box::new(move |writer, _| receipt.append(writer))),
                        ..Default::default()
                    },
                    |_| unreachable!(),
                )?;
                self.admin.apply(p)?;
            }
            return Err(AdminError::Save(reason));
        }
        let revision = revision.checked_add(1).ok_or(INVALID)?;
        let admission = self.admission(actor)?;
        if let Some(mut branch) = branch {
            let saved = Saved {
                actor,
                lineage,
                plan_hash,
                revision,
                bundle_id: Some(source.bundle_hash),
                position: branch.events().len() as u64 + 1,
            };
            let bundle = SourceBundle {
                entry: compiled.files.entry.clone(),
                modules: compiled
                    .files
                    .modules
                    .iter()
                    .map(|(path, text)| {
                        Ok((
                            path.clone(),
                            commonfabric_core_ir::bundle::source_text(path, text)
                                .map_err(|_| ReasonClass::Invalid)?,
                        ))
                    })
                    .collect::<Result<_>>()?,
                lock: Some(compiled.files.lock.clone()),
                debug_hash: None,
            };
            let condition = match request.condition {
                SaveCondition::None => vec![],
                SaveCondition::Absent => vec![0],
                SaveCondition::Revision(n) => n.to_le_bytes().to_vec(),
            };
            let mut args: Vec<_> = [
                encode_executable(root.plan).map_err(Error::from)?,
                bundle.encode().map_err(Error::from)?,
                condition,
                request.client_event_id.to_vec(),
            ]
            .into_iter()
            .map(|value| LoggedArgument { value, label: 0 })
            .collect();
            for import in imports {
                args.push(LoggedArgument {
                    value: encode_executable(import.plan).map_err(Error::from)?,
                    label: 0,
                });
            }
            let mut event = admission.queue(plan_hash.0, args, None, request.now_ms, [0; 32]);
            event.target = REHEARSAL.to_vec();
            let mut receipt = revision.to_le_bytes().to_vec();
            for import in imports {
                receipt.extend(executable_hash(import.plan).map_err(Error::from)?.0);
            }
            branch.record_with_signer(
                &mut self.store,
                event,
                EventOverlay::new(EventOutcome::Accepted(receipt)),
                signer.map(|s| *s),
                provenance,
            )?;
            return Ok(SaveResult::Rehearsed(saved, comparison));
        }
        let pending = Pending {
            actor,
            batch: self.next_batch()?,
            ingress: admission.ingress(),
            change: Change::Install(
                lineage,
                plan_hash,
                Some(source.bundle_hash),
                Some(key),
                merger,
            ),
        };
        let approval = SaveApproval {
            prior: previous.map(|saved| saved.plan_hash.0),
            revision,
            provenance: if merger.is_some() {
                authority.merger_provenance
            } else {
                provenance.clone()
            },
            changes: crate::upgrade::record_writer_changes(&comparison.changes),
        };
        let moved = !upgrades.is_empty();
        let receipt = Self::save_entry(
            &self.admin,
            pending,
            &compiled.files.lock,
            imports,
            Some(approval),
        )?;
        {
            let mut sequencer = Sequencer::open(&mut self.store, BatchLimits::default())?;
            let time = request.now_ms.max(sequencer.coarse_time_ms());
            let install = SourceInstall::with_receipt(
                admission,
                time,
                compiled.plans,
                &source,
                compiled.files,
                Some(receipt),
            )?
            .with_created(upgrades);
            let report = sequencer.save_source_with_provenance(
                install.with_signer(signer),
                None,
                provenance,
            )?;
            // The sequencer records an oversized commit as refused and rolls
            // its installation back.
            if !matches!(report.outcomes.as_slice(), [(_, outcome)] if outcome.applied()) {
                return Err(AdminError::Save(SaveRefusal::TooLarge));
            }
        }
        self.admin.apply(pending)?;
        let saved = self.admin.current(lineage).ok_or(INVALID)?;
        Ok(SaveResult::Saved {
            saved,
            moved,
            comparison,
        })
    }
}

/// Immutable metadata of an accepted installation.
pub struct Installation {
    pub saved: Saved,
    pub lock: Vec<u8>,
    pub imports: Vec<Hash>,
}

/// Matches a branch invocation against its exact target, actor and retry key.
pub fn branch_invocation<'a>(
    events: &'a [BranchEvent],
    actor: PrincipalId,
    target: &[u8],
    key: &[u8],
) -> Option<&'a commonfabric_core_store::schema::outcome::Outcome> {
    events.iter().find_map(|event| {
        if event.principal == actor.0
            && event.target == target
            && let EventOutcome::Invocation { receipt, .. } = &event.logged.outcome
            && receipt.event.as_deref() == Some(key)
        {
            Some(receipt.as_ref())
        } else {
            None
        }
    })
}

/// Matches a private installation by its original actor and retry key.
pub fn branch_save<'a>(
    events: &'a [BranchEvent],
    actor: PrincipalId,
    key: &[u8],
) -> Option<(usize, &'a BranchEvent)> {
    events.iter().enumerate().find(|(_, e)| {
        e.target == REHEARSAL
            && e.principal == actor.0
            && e.arguments.get(3).is_some_and(|arg| arg.value == key)
    })
}

/// Recovers the original lock and imports from an authorized branch journal.
pub fn branch_installation_receipt(
    events: &[BranchEvent],
    actor: PrincipalId,
    key: &[u8],
) -> binding::Result<Option<Installation>> {
    branch_save(events, actor, key)
        .map(|(index, event)| rehearsal_details(event, index).map(|(receipt, _)| receipt))
        .transpose()
}

/// The genesis site for the fixed space interface.
pub const SPACE_LINEAGE: LineageId = LineageId(*b"commonfabric-space-instance-v001");

/// Mints the reserved space address used by directory events.
pub fn reserved_instance(store: &Store) -> binding::Result<Id> {
    Ok(mint_instance(
        &store.space_identity()?,
        0,
        SiteId(SPACE_LINEAGE.0),
        1,
    ))
}

/// Executable bytes scoped to one branch installation. Followed imports
/// are journaled in dependency order after the signed Apply arguments.
#[derive(Clone, Copy)]
pub struct PrivatePlan<'a> {
    pub root: &'a [u8],
    pub imports: &'a [LoggedArgument],
}

/// The executable and lock installed by a private source save or release.
pub struct BranchInstallation<'a> {
    pub executable: PrivatePlan<'a>,
    pub saved: Saved,
    pub plan: ExecutablePlan,
    pub lock: Vec<u8>,
}

/// Decodes one installation in journal order. Release events advance the
/// revision visible immediately before the event.
pub fn decode_branch_installation(
    instance: Id,
    event: &BranchEvent,
    index: usize,
    revision: impl FnOnce(LineageId) -> u64,
) -> Result<Option<BranchInstallation<'_>>> {
    branch_installation(instance, event, index, revision).map_err(undecodable)
}

fn branch_installation(
    instance: Id,
    event: &BranchEvent,
    index: usize,
    revision: impl FnOnce(LineageId) -> u64,
) -> binding::Result<Option<BranchInstallation<'_>>> {
    if event.target == REHEARSAL {
        let (receipt, plan) = rehearsal_details(event, index)?;
        return Ok(Some(BranchInstallation {
            saved: receipt.saved,
            executable: PrivatePlan {
                root: &event.arguments[0].value,
                imports: &event.arguments[4..],
            },
            plan,
            lock: receipt.lock,
        }));
    }
    let apply = EventTarget {
        instance: *instance.as_bytes(),
        handler: super::following::Verb::Apply as u32,
        owning_row: None,
    };
    if !event.outcome.applied() || event.target != apply.encode() {
        return Ok(None);
    }
    let [code, lock, _, _, _, _, imports @ ..] = event.arguments.as_slice() else {
        return Err(INVALID);
    };
    let (plan, hash) = commonfabric_core_ir::plan::decode_hashed_executable(&code.value)
        .map_err(|error| Error::Plan(error.rule))?;
    if hash.0 != event.plan_hash {
        return Err(INVALID);
    }
    let lineage = plan.header.lineage;
    let saved = Saved {
        actor: PrincipalId(event.principal),
        lineage,
        revision: revision(lineage).checked_add(1).ok_or(INVALID)?,
        plan_hash: hash,
        bundle_id: None,
        position: index as u64 + 1,
    };
    Ok(Some(BranchInstallation {
        saved,
        plan,
        lock: lock.value.clone(),
        executable: PrivatePlan {
            root: &code.value,
            imports,
        },
    }))
}

pub fn rehearsal(event: &BranchEvent, index: usize) -> binding::Result<(Saved, ExecutablePlan)> {
    let (installation, plan) = rehearsal_details(event, index)?;
    Ok((installation.saved, plan))
}

fn rehearsal_details(
    event: &BranchEvent,
    index: usize,
) -> binding::Result<(Installation, ExecutablePlan)> {
    let [plan, bundle, _, _, dependencies @ ..] = event.arguments.as_slice() else {
        return Err(INVALID);
    };
    let EventOutcome::Accepted(bytes) = &event.logged.outcome else {
        return Err(INVALID);
    };
    let plan = decode_executable(&plan.value)?;
    let bundle = SourceBundle::decode(&bundle.value)?;
    let (revision, imports) = bytes.split_first_chunk::<8>().ok_or(INVALID)?;
    let (imports, rest) = imports.as_chunks::<32>();
    if !rest.is_empty()
        || (!dependencies.is_empty()
            && !dependencies
                .iter()
                .map(|arg| content_hash(&arg.value))
                .eq(imports.iter().copied()))
    {
        return Err(INVALID);
    }
    let saved = Saved {
        actor: PrincipalId(event.principal),
        lineage: plan.header.lineage,
        plan_hash: PlanHash(event.plan_hash),
        revision: u64::from_le_bytes(*revision),
        bundle_id: Some(bundle.hash()?.0),
        position: index as u64 + 1,
    };
    Ok((
        Installation {
            saved,
            lock: bundle.lock.ok_or(INVALID)?,
            imports: imports.to_vec(),
        },
        plan,
    ))
}

/// The directory binds singleton state to the instance's own column. A
/// stored text also has a private read handle for the same writable field.
fn private_column(plan: &ExecutablePlan, slot: &InputDef) -> bool {
    use commonfabric_core_ir::plan::StorageClass;
    match plan.types[slot.ty.0 as usize] {
        TypeDef::Reference {
            kind: RefKind::Writable { .. },
        } => true,
        TypeDef::Reference {
            kind: RefKind::FieldRef { row_type, field },
        } => {
            plan.relations.values().any(|r| {
                r.row_type == row_type
                    && r.fields
                        .get(&field)
                        .is_some_and(|f| f.storage == StorageClass::CollaborativeText)
            }) && plan.inputs.values().any(|other| {
                matches!(
                    plan.types[other.ty.0 as usize],
                    TypeDef::Reference { kind: RefKind::Writable { row_type: r, field: f } }
                        if r == row_type && f == field
                )
            })
        }
        _ => false,
    }
}

/// Principal bindings use the canonical ASCII DID in both storage forms.
pub fn binding_principal(value: &Value) -> Option<MlDsa65Did> {
    let (Value::Text(bytes) | Value::Opaque(bytes)) = value else {
        return None;
    };
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn compatible_value(types: &[TypeDef], ty: TypeId, value: &Value) -> bool {
    let mut ty = &types[ty.0 as usize];
    if let TypeDef::Optional { value } = ty {
        ty = &types[value.0 as usize];
    }
    let member = |ty: TypeId, value: Option<&Value>| match value {
        Some(value) => compatible_value(types, ty, value),
        None => matches!(types[ty.0 as usize], TypeDef::Optional { .. }),
    };
    match (ty, value) {
        (TypeDef::Principal, value) => binding_principal(value).is_some(),
        (TypeDef::Unit | TypeDef::Null, Value::Unit)
        | (TypeDef::Bool, Value::Bool(_))
        | (TypeDef::Number, Value::Number(_))
        | (TypeDef::Int | TypeDef::Time | TypeDef::Date, Value::Int(_))
        | (TypeDef::String, Value::Text(_))
        | (TypeDef::Opaque, Value::Opaque(_))
        | (TypeDef::Blob, Value::Blob(_))
        | (TypeDef::Bytes, Value::Bytes(_)) => true,
        (TypeDef::Record { fields }, Value::Record(values)) => {
            values.keys().all(|id| fields.contains_key(id))
                && fields.iter().all(|(id, field)| match values.get(id) {
                    None if field.optional => true,
                    value => member(field.ty, value),
                })
        }
        (TypeDef::Union { cases }, Value::Union(tag, payload)) => cases
            .get(tag)
            .is_some_and(|&ty| member(ty, payload.as_deref())),
        // A caller supplies numbers. Another origin needs the effect that
        // produced the vector.
        (
            TypeDef::Vector {
                source: VectorSource::Numbers,
            },
            Value::Vector(components),
        ) => components
            .iter()
            .all(|&bits| f32::from_bits(bits).is_finite()),
        (TypeDef::Array { element }, Value::Array(items)) => {
            items.iter().all(|item| member(*element, item.as_ref()))
        }
        (TypeDef::Enum { cases }, Value::Enum(case)) => cases.contains_key(case),
        (TypeDef::Decimal { scale }, Value::Decimal { scale: actual, .. }) => scale == actual,
        _ => false,
    }
}

/// Returns the form in which a row keeps a value that a caller supplies, or
/// nothing when the type does not accept the value. An identity arrives as
/// text or as bytes and is kept as bytes.
pub fn stored_value(plan: &ExecutablePlan, ty: TypeId, value: &Value) -> Option<Value> {
    if !compatible_value(&plan.types, ty, value) {
        return None;
    }
    let public = LabelDictionary::new().public();
    let value = crate::client::decode_field(plan, ty, value.clone(), &public).ok()?;
    crate::client::encode_field(plan, ty, &value).ok()
}

/// Resolve the interface of a required or optional instance slot.
/// Optionality changes whether the handle may be absent.
pub fn instance_interface(plan: &ExecutablePlan, slot: &InputDef) -> Option<InterfaceId> {
    let ty = match plan.types[slot.ty.0 as usize] {
        TypeDef::Optional { value } => value,
        _ => slot.ty,
    };
    match plan.types[ty.0 as usize] {
        TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } => Some(interface),
        _ => None,
    }
}

fn instance_binding(
    plan: &ExecutablePlan,
    hash: PlanHash,
    id: InputId,
    slot: &InputDef,
    binding: &Binding,
) -> bool {
    matches!(&binding.source, Source::Instance(edge)
        if instance_interface(plan,slot).is_some_and(|i| i.0 == edge.interface)
            && edge.consumer == hash.0 && edge.input == id.0)
}

/// Bindings supplied by the executor have passed the source's type, label
/// and capability checks. This entry point verifies the destination slot.
pub(crate) fn compatible(plan: &ExecutablePlan, slot: &InputDef, binding: &Binding) -> bool {
    match (&slot.kind, &binding.source) {
        (InputKind::Value, Source::Value(value)) => {
            stored_value(plan, slot.ty, &value.value).is_some()
        }
        (InputKind::Reference { reads, writes }, Source::Reference(link)) => {
            (writes.is_empty() || link.writable)
                && reads
                    .iter()
                    .chain(writes)
                    .all(|f| binding.fields.contains_key(&f.0))
        }
        (
            InputKind::Query { parameters },
            Source::Query {
                parameters: captured,
                ..
            },
        ) => parameters.iter().all(|p| !captured.contains_key(&p.id.0)),
        _ => false,
    }
}

/// Initial browser state checked against the installed plan by the host.
pub struct InitialState {
    pub external: Vec<commonfabric_core_store::instances::ExternalInstance>,
    pub descriptor: Option<Vec<u8>>,
    pub members: Vec<InputId>,
    pub rows: Vec<(RelationKey, Row)>,
}

/// A single instance request at the directory's current writer position.
pub struct Creation<'a> {
    pub session: Session,
    pub lineage: LineageId,
    pub bindings: &'a BTreeMap<InputId, Binding>,
    pub is_root: bool,
    pub now_ms: i64,
    pub operation: Option<(&'a [u8], u64)>,
}

impl SpaceInstance {
    /// Creates a top-level instance with the caller as its recorded creator.
    pub fn instantiate(
        &mut self,
        session: Session,
        lineage: LineageId,
        bindings: &BTreeMap<InputId, Binding>,
        is_root: bool,
        now_ms: i64,
    ) -> Result<InstanceView> {
        self.instantiate_event(session, lineage, bindings, is_root, now_ms, None)
    }

    /// Returns the original creation even if a later turn removed the instance.
    pub fn creation_receipt(
        &self,
        actor: PrincipalId,
        event: &[u8],
    ) -> Option<(InstanceView, u64)> {
        self.admin
            .creations
            .get(&(actor, content_hash(event)))
            .copied()
    }

    /// Couples a directory event and its publication position to the minted ID.
    pub fn instantiate_event(
        &mut self,
        session: Session,
        lineage: LineageId,
        bindings: &BTreeMap<InputId, Binding>,
        is_root: bool,
        now_ms: i64,
        operation: Option<(&[u8], u64)>,
    ) -> Result<InstanceView> {
        self.instantiate_with(
            Creation {
                session,
                lineage,
                bindings,
                is_root,
                now_ms,
                operation,
            },
            |_, _| Ok(None),
        )
    }

    /// Returns the current installation for checking typed creation arguments.
    pub fn creation_plan(
        &self,
        actor: PrincipalId,
        lineage: LineageId,
    ) -> Result<(PlanHash, ExecutablePlan)> {
        self.require(actor, Role::Writer)?;
        let hash = self
            .admin
            .current(lineage)
            .ok_or(ReasonClass::NotFound)?
            .plan_hash;
        Ok((hash, self.known_plan(hash)?))
    }

    /// Validates authority and inputs before preparing state for the minted ID.
    /// Rows and their descriptor commit with the root and its receipt.
    pub fn instantiate_with(
        &mut self,
        creation: Creation<'_>,
        prepare: impl FnOnce(&mut Store, Instance) -> Result<Option<InitialState>>,
    ) -> Result<InstanceView> {
        self.instantiate_resolved(creation, &Default::default(), None, prepare)
    }

    /// RULING-PENDING(IDENT-26) Reserve a durable class before admitting
    /// the metadata write. A failed reservation cannot publish an object.
    pub fn admin_class(&mut self, label: commonfabric_core_kernel::Label) -> Result<u32> {
        use commonfabric_core_store::labels::LabelStore;
        let mut classes = LabelStore::open(&self.store)?;
        Ok(classes.write(&mut self.store, |tx| tx.intern_class(label))?)
    }

    /// The source compiler identifies derived inputs that the host resolves at
    /// execution. A caller cannot replace one with a creation argument.
    pub fn instantiate_resolved(
        &mut self,
        creation: Creation<'_>,
        derived: &std::collections::BTreeSet<InputId>,
        existence: Option<u32>,
        prepare: impl FnOnce(&mut Store, Instance) -> Result<Option<InitialState>>,
    ) -> Result<InstanceView> {
        self.instantiate_at(creation, derived, existence, None, prepare)
    }

    /// Installs the root at the address that the creating event committed.
    pub fn instantiate_space_root(
        &mut self,
        creation: Creation<'_>,
        id: Id,
        derived: &std::collections::BTreeSet<InputId>,
        existence: u32,
        prepare: impl FnOnce(&mut Store, Instance) -> Result<Option<InitialState>>,
    ) -> Result<InstanceView> {
        if !creation.is_root {
            return Err(ReasonClass::Invalid.into());
        }
        self.instantiate_at(creation, derived, Some(existence), Some(id), prepare)
    }

    fn instantiate_at(
        &mut self,
        creation: Creation<'_>,
        derived: &std::collections::BTreeSet<InputId>,
        existence: Option<u32>,
        reserved: Option<Id>,
        prepare: impl FnOnce(&mut Store, Instance) -> Result<Option<InitialState>>,
    ) -> Result<InstanceView> {
        let Creation {
            session,
            lineage,
            bindings,
            is_root,
            now_ms,
            operation,
        } = creation;
        let actor = session.principal;
        self.require(actor, if is_root { Role::Owner } else { Role::Writer })?;
        if let Some((event, _)) = operation
            && let Some((instance, _)) = self.creation_receipt(actor, event)
        {
            return Ok(instance);
        }
        if is_root
            && (self.metadata.root_lineage != Some(lineage)
                || self.admin.root_made
                || self.store.read(|s| s.root_instance())?.is_some())
        {
            return Err(ReasonClass::Guard.into());
        }
        let saved = self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        let plan = self.plan(saved.plan_hash)?;
        if bindings
            .keys()
            .any(|key| !plan.inputs.contains_key(key) || derived.contains(key))
        {
            return Err(ReasonClass::Invalid.into());
        }
        let mut members = Vec::new();
        for (&id, slot) in &plan.inputs {
            let ty = &plan.types[slot.ty.0 as usize];
            match bindings.get(&id) {
                Some(value)
                    if compatible(&plan, slot, value)
                        || instance_binding(&plan, saved.plan_hash, id, slot, value) => {}
                Some(Binding {
                    source: Source::Instance(edge),
                    ..
                }) if matches!(ty,
                    TypeDef::Reference{kind:RefKind::Collection{row_type}}
                    if edge.interface==row_type.0 && edge.consumer==saved.plan_hash.0 && edge.provider==edge.consumer && edge.input==id.0 && edge.label==0) =>
                    {}
                None if derived.contains(&id) => {}
                None if slot.wish.is_some()
                    || slot.default.is_some()
                    || matches!(ty, TypeDef::Optional { .. })
                    || operation.is_some() && private_column(&plan, slot) => {}
                // The root installer can supply a private member collection.
                None if is_root
                    && matches!(
                        ty,
                        TypeDef::Reference {
                            kind: RefKind::Members { .. }
                        }
                    ) =>
                {
                    members.push(id)
                }
                _ => return Err(ReasonClass::Invalid.into()),
            }
        }
        let call = self.invocation(
            actor,
            SpaceVerbId::Instantiate,
            operation.map(|v| v.0),
            lineage.0,
            now_ms,
        )?;
        let id = match reserved {
            Some(id) => id,
            None => mint_instance(
                &self.store.space_identity()?,
                call.entry.ingress(),
                SiteId(content_hash(b"CF/admin/instance")),
                0,
            ),
        };
        let instance = Instance {
            id,
            owner: None,
            lineage,
            plan: saved.plan_hash,
        };
        let initial = prepare(&mut self.store, instance)?;
        if !members.is_empty()
            && initial
                .as_ref()
                .is_none_or(|state| state.members != members)
        {
            return Err(ReasonClass::Invalid.into());
        }
        let (descriptor, mut rows, external) = initial
            .map(|state| (state.descriptor, state.rows, state.external))
            .unwrap_or_default();
        let defaults = super::collection_defaults(
            &self.store,
            instance,
            &plan,
            existence.unwrap_or(0),
            |input, relation| {
                derived.contains(&input)
                    || bindings.contains_key(&input)
                    || rows.iter().any(|(key, _)| key.relation == relation)
            },
        )?;
        rows.extend(defaults);
        let founder = self.founder;
        // A represented device signs as the person. Retain its identity
        // only on the creation record, never in ordinary event provenance.
        let delegate = call.event(None).provenance.map(|p| p.delegate).or_else(|| {
            (session.session_signing_key != actor.0)
                .then_some(PrincipalId(session.session_signing_key))
        });
        self.write_admin(
            call,
            Change::Create(
                id,
                lineage,
                is_root,
                delegate,
                operation.map(|(event, pos)| (content_hash(event), pos)),
            ),
            |writer| {
                for address in external {
                    writer.bind_external_instance(address)?;
                }
                writer.create_instance(instance, bindings)?;
                // RULING-PENDING(IDENT-26) Creation and visibility commit together.
                if let Some(class) = existence {
                    writer.label_instance(id, class)?;
                }
                if let Some(descriptor) = descriptor {
                    writer.insert_installation(lineage, &descriptor)?;
                }
                for (key, row) in rows {
                    if key.lineage != lineage || writer.get(key, &row.id)?.is_some() {
                        return Err(INVALID);
                    }
                    writer.upsert(key, &row)?;
                }
                if is_root {
                    writer.initialize_root(Some(founder))?;
                    writer.set_root(Some(id))?;
                }
                Ok(())
            },
        )?;
        Ok(self.admin.instances[&id])
    }

    /// Designates an existing top-level instance of the signed genesis lineage.
    pub fn designate_root(
        &mut self,
        actor: PrincipalId,
        event: &[u8],
        id: Id,
    ) -> binding::Result<bool> {
        if self.owner(actor).is_err() || event.len() != 32 {
            return Ok(false);
        }
        let Some(instance) = self.admin.instances.get(&id) else {
            return Ok(false);
        };
        if instance.owning_row.is_some()
            || self.metadata.root_lineage != Some(instance.lineage)
            || self.admin.root_made && !instance.is_root
        {
            return Ok(false);
        }
        if let Some(matches) = self
            .store
            .read(|s| s.root_event_matches(actor, event, id))?
        {
            return Ok(matches);
        }
        let founder = self.founder;
        let call = self.handler_invocation(
            actor,
            DESIGNATE_ROOT_HANDLER,
            Some(event),
            content_hash(id.as_bytes()),
            0,
        )?;
        let outcome = call.submit(&mut self.store, None, None, |tx| {
            tx.writer.initialize_root(Some(founder))?;
            if !tx.writer.root_event(actor, event, Some(id))? {
                return Err(INVALID);
            }
            Ok(Value::Unit)
        })?;
        let accepted = matches!(outcome.disposition, Disposition::Committed { .. });
        if accepted {
            let instances = Arc::make_mut(&mut self.admin.instances);
            instances.get_mut(&id).unwrap().is_root = true;
            self.admin.root_made = true;
            self.admin.root = Some(id);
        }
        Ok(accepted)
    }

    fn editable(&self, actor: PrincipalId, id: Id) -> Result<InstanceView> {
        let role = self.require_role(actor)?;
        // A sender does not learn which instances there are (DATA-61).
        let instance = self.admin.instances.get(&id).filter(|_| role.can_read());
        let instance = *instance.ok_or(ReasonClass::NotFound)?;
        self.require(actor, role_over(instance.created_by == actor))?;
        Ok(instance)
    }

    /// Input names are resolved by the host to permanent input identifiers.
    pub fn bind(
        &mut self,
        session: Session,
        id: Id,
        input: InputId,
        binding: &Binding,
        now_ms: i64,
    ) -> Result<()> {
        self.bind_with(session, id, input, binding, now_ms, |_| Ok(()))
    }

    /// Explicit rebinding updates a materialized scalar in the same writer turn.
    pub fn bind_with(
        &mut self,
        session: Session,
        id: Id,
        input: InputId,
        binding: &Binding,
        now_ms: i64,
        update: impl FnOnce(&Writer<'_>) -> binding::Result<()>,
    ) -> Result<()> {
        let actor = session.principal;
        self.editable(actor, id)?;
        let current = self.store.read(|s| s.instance(id))?.ok_or(INVALID)?;
        let plan = self.plan(current.plan)?;
        let slot = plan.inputs.get(&input).ok_or(ReasonClass::Invalid)?;
        let handle = instance_binding(&plan, current.plan, input, slot, binding);
        if !handle && !compatible(&plan, slot, binding)
            || matches!(&binding.source, Source::Instance(edge) if edge.instance == *id.as_bytes())
        {
            return Err(ReasonClass::Invalid.into());
        }
        let prior = self.store.read(|s| Ok(s.bindings(id)?.remove(&input)))?;
        // An input keeps the kind of source that it was created with.
        let replaceable = match &prior {
            Some(prior) => handle == matches!(prior.source, Source::Instance(_) | Source::Verb(_)),
            None => handle && matches!(plan.types[slot.ty.0 as usize], TypeDef::Optional { .. }),
        };
        if !replaceable {
            return Err(ReasonClass::Invalid.into());
        }
        let call = self.invocation(actor, SpaceVerbId::Bind, None, [0; 32], now_ms)?;
        let batch = self.next_batch()?;
        let mut rows = projection::load(&self.store, projection::BINDINGS)?;
        let key = content_hash(&batch.to_le_bytes());
        if let Some(Source::Value(value)) = prior.map(|b| b.source) {
            let mut row = projection::row(key, batch, value.value);
            row.existence = value.label;
            rows.insert(key, row);
        }
        self.write_admin(call, Change::Bind(id, input), |writer| {
            update(writer)?;
            writer.rebind(id, input, binding)?;
            projection::publish(writer, projection::BINDINGS, rows)
        })
    }

    /// Identifies the last write visible at the fork for an input subsequently
    /// rebound on main. The creation batch holds the initial binding.
    pub(crate) fn prior_binding_batch(&self, id: Id, input: InputId, base: u64) -> Option<u64> {
        let versions = self.admin.binders.get(&(id, input))?;
        let visible = versions.partition_point(|(batch, _)| *batch <= base);
        if visible == versions.len() {
            return None;
        }
        versions[..visible]
            .last()
            .map(|&(batch, _)| batch)
            .or_else(|| {
                self.admin
                    .instances
                    .get(&id)
                    .map(|instance| instance.created_at_position)
            })
            .or_else(|| self.admin.removed.get(&id).map(|life| life.start))
    }

    /// The last batch that bound an input of this instance again after the
    /// instance was created.
    pub fn last_rebinding(&self, id: Id) -> Option<u64> {
        let inputs = (id, InputId(0))..=(id, InputId(u32::MAX));
        let versions = self
            .admin
            .binders
            .range(inputs)
            .map(|(_, versions)| versions);
        // An input keeps every binding it ever had, the latest last.
        let latest = versions.filter_map(|versions| versions.last());
        latest.map(|&(batch, _)| batch).max()
    }

    /// Restores the scalar and instance bindings visible at a retained branch base.
    /// Missing prior evidence fails closed instead of substituting main.
    pub fn bindings_at(
        &self,
        actor: PrincipalId,
        id: Id,
        base: u64,
    ) -> Result<BTreeMap<InputId, Binding>> {
        self.owner(actor)?;
        if !self.instance_at(id, base) {
            return Err(ReasonClass::NotFound.into());
        }
        Ok(self.store.read(|snapshot| {
            let mut bindings = snapshot.bindings(id)?;
            let mut absent = Vec::new();
            for (&input, binding) in &mut bindings {
                let Some(&(batch, _)) = self
                    .admin
                    .binders
                    .get(&(id, input))
                    .and_then(|versions| versions.iter().find(|(n, _)| *n > base))
                else {
                    continue;
                };
                if matches!(binding.source, Source::Instance(_)) {
                    let position = self.prior_binding_batch(id, input, base).ok_or(INVALID)?;
                    match snapshot.binding_change(position, id, input)? {
                        Some(previous) => *binding = previous,
                        None => absent.push(input),
                    }
                    continue;
                }
                let prior = projection::get(
                    &self.store,
                    projection::BINDINGS,
                    content_hash(&batch.to_le_bytes()),
                )?
                .ok_or(INVALID)?;
                binding.source = Source::Value(Labeled {
                    value: prior.fields[&1].clone(),
                    label: prior.existence,
                });
            }
            for input in absent {
                bindings.remove(&input);
            }
            Ok(bindings)
        })?)
    }

    pub fn bound_by(&self, actor: PrincipalId, id: Id, input: InputId) -> Result<PrincipalId> {
        self.owner(actor)?;
        let instance = self.admin.instances.get(&id).ok_or(ReasonClass::NotFound)?;
        if !self
            .store
            .read(|s| Ok(s.bindings(id)?.contains_key(&input)))?
        {
            return Err(ReasonClass::NotFound.into());
        }
        Ok(self
            .admin
            .binders
            .get(&(id, input))
            .and_then(|history| history.last())
            .map_or(instance.created_by, |&(_, actor)| actor))
    }

    /// The administration log tombstones the top-level identity. The store removes
    /// its owned state and descendants in the same batch as the event.
    pub fn remove(&mut self, session: Session, id: Id, now_ms: i64) -> Result<()> {
        self.remove_as(session, id, now_ms, None)
    }

    fn remove_as(
        &mut self,
        session: Session,
        id: Id,
        now_ms: i64,
        step: Option<(u64, &BranchEvent)>,
    ) -> Result<()> {
        let actor = session.principal;
        let instance = self.editable(actor, id)?;
        let mut call = self.invocation(actor, SpaceVerbId::Remove, None, *id.as_bytes(), now_ms)?;
        if let Some((_, event)) = step {
            let signer = self
                .store
                .read(|s| signers::for_event(s, event))?
                .map(Box::new);
            call.set_proof(signer, event.provenance.clone());
        }
        self.write_admin(call, Change::Remove(id), |writer| {
            if instance.is_root {
                writer.set_root(None)?;
            }
            writer.remove_owned(id)?;
            if let Some((branch, event)) = step {
                writer.record_merge_replay(
                    branch,
                    event.ingress,
                    &EventOutcome::Accepted(vec![]),
                )?
            }
            Ok(())
        })
    }

    /// States that no runtime update may loosen the pattern of a lineage, or
    /// withdraws what an owner stated before (LIFE-91). It leaves a statement in
    /// the pattern's source as it is.
    pub fn set_runtime_updates(
        &mut self,
        session: Session,
        lineage: LineageId,
        never_relax: bool,
        now_ms: i64,
    ) -> Result<()> {
        let actor = session.principal;
        self.owner(actor)?;
        self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        let verb = SpaceVerbId::RuntimeUpdates;
        let call = self.invocation(actor, verb, None, lineage.0, now_ms)?;
        let pending = Pending {
            actor: call.entry.principal(),
            batch: self.next_batch()?,
            ingress: call.entry.ingress(),
            change: Change::RuntimeUpdates(lineage, never_relax),
        };
        let mut rows = projection::load(&self.store, projection::NEVER_RELAX)?;
        rows.remove(&lineage.0);
        if never_relax {
            let row = projection::row(lineage.0, pending.batch, Value::Ref(lineage.0));
            rows.insert(lineage.0, row);
        }
        call.commit(&mut self.store, |tx| {
            projection::publish(tx.writer, projection::NEVER_RELAX, rows)?;
            Ok(Value::Unit)
        })?;
        self.admin.apply(pending)?;
        Ok(())
    }

    /// Whether an owner, or the source of `plan` or of a plan that it links,
    /// states that no runtime update may loosen it (LIFE-91).
    pub fn never_relaxes(&self, plan: &ExecutablePlan) -> binding::Result<bool> {
        if plan.interface.never_relax || self.admin.never_relax.contains(&plan.header.lineage) {
            return Ok(true);
        }
        let linked = self.referenced_imports(plan, &[])?;
        Ok(linked.iter().any(|(_, plan)| plan.interface.never_relax))
    }

    /// Lists what `next` loosens of the version `saved` although its source or an
    /// owner forbids that to a runtime update. Such an update waits for an owner
    /// (LIFE-91). `imports` holds the plans that `next` links.
    pub fn held_back(
        &self,
        saved: Saved,
        installed: &ExecutablePlan,
        next: &ExecutablePlan,
        imports: &[SourcePlan<'_>],
    ) -> Result<BTreeSet<(Option<PlanHash>, Difference)>> {
        let stated = self.admin.never_relax.contains(&installed.header.lineage);
        self.loosened(saved, installed, (next, imports), stated)
    }

    // The same, where `stated` says whether an owner forbids it.
    fn loosened(
        &self,
        saved: Saved,
        installed: &ExecutablePlan,
        (next, imports): (&ExecutablePlan, &[SourcePlan<'_>]),
        stated: bool,
    ) -> Result<BTreeSet<(Option<PlanHash>, Difference)>> {
        let linked = |all: Vec<_>| all.into_iter().collect::<BTreeMap<PlanHash, _>>();
        let before = linked(self.schema_imports(saved, installed).map_err(undecodable)?);
        let after = linked(
            self.referenced_imports(next, imports)
                .map_err(undecodable)?,
        );
        let [old, new] =
            [(installed, &before), (next, &after)].map(|(root, plans)| Linked { root, plans });
        Ok(loosened(old, new, stated))
    }

    /// Drops the live lineage and source mapping, retaining the revision
    /// high-water mark so a future install cannot satisfy an old guard.
    pub fn forget(&mut self, session: Session, lineage: LineageId, now_ms: i64) -> Result<()> {
        self.owner(session.principal)?;
        self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        if self.store.has_publication(lineage.0)?
            || self.admin.instances.values().any(|i| i.lineage == lineage)
        {
            return Err(ReasonClass::Guard.into());
        }
        let call = self.invocation(
            session.principal,
            SpaceVerbId::Forget,
            None,
            lineage.0,
            now_ms,
        )?;
        let mut saves = projection::load(&self.store, projection::SAVES)?;
        for row in saves.values_mut() {
            if matches!(row.fields.get(&1),Some(Value::Bytes(bytes)) if bytes.get(32..64)==Some(lineage.0.as_slice()))
            {
                // Keep the revision sequence. Drop lock files and import
                // lists from the retry projection in the forget transaction.
                row.fields.remove(&2);
                row.fields.remove(&3);
            }
        }
        if let Some(row) = self.admin.configured_entry(lineage) {
            saves.insert(*row.id.as_bytes(), row);
        }
        let mut recompiles = projection::load(&self.store, RECOMPILES)?;
        recompiles.remove(&lineage.0);
        let mut statements = projection::load(&self.store, projection::NEVER_RELAX)?;
        statements.remove(&lineage.0);
        self.write_admin(call, Change::Forget(lineage), |writer| {
            if writer.has_publication(lineage.0)? {
                return Err(Error::Format("Published lineage"));
            }
            projection::publish(writer, RECOMPILES, recompiles)?;
            projection::publish(writer, projection::NEVER_RELAX, statements)?;
            projection::publish(writer, projection::SAVES, saves)
        })
    }

    fn open_branch(&self, actor: PrincipalId, id: u64) -> Result<Branch> {
        self.require(actor, Role::Reader)?;
        if !self.admin.branches.contains_key(&id) {
            return Err(ReasonClass::NotFound.into());
        }
        // Opening reconstructs the private store image. BranchReader checks
        // the actual reader's live role.
        let owner = self.owners().next().ok_or(ReasonClass::Unavailable)?;
        Ok(Branch::open(&self.store, owner, id)?)
    }

    /// Lists open branch identifiers without reconstructing their private images.
    pub fn branch_ids(&self, actor: PrincipalId) -> Result<impl Iterator<Item = u64> + '_> {
        self.owner(actor)?;
        Ok(self.admin.branches.keys().copied())
    }

    pub fn branches(&self, actor: PrincipalId) -> Result<Vec<BranchView>> {
        self.owner(actor)?;
        self.admin
            .branches
            .iter()
            .map(|(&branch_id, &created_by)| {
                let branch = self.open_branch(actor, branch_id)?;
                Ok(BranchView {
                    branch_id,
                    base_batch: branch.base_batch(),
                    created_by,
                    event_count: branch.events().len(),
                    recorded_effects_count: branch.effects().len(),
                })
            })
            .collect()
    }

    pub fn branch(&mut self, session: Session, base_position: u64) -> Result<u64> {
        let actor = session.principal;
        self.owner(actor)?;
        self.fork(session, base_position, vec![], 0)
    }

    /// Publishes the branch snapshot with its creation receipt.
    pub fn fork(&mut self, session: Session, base: u64, image: Vec<u8>, time: i64) -> Result<u64> {
        let actor = session.principal;
        self.owner(actor)?;
        if !self
            .store
            .read(|s| Ok((log::history_floor(s)?..=s.image_positions()?.batch).contains(&base)))?
        {
            return Err(ReasonClass::NotFound.into());
        }
        let call = self.invocation(actor, SpaceVerbId::Branch, None, [0; 32], time)?;
        let id = call.entry.ingress();
        let mut rows = projection::load(&self.store, projection::BRANCHES)?;
        let key = content_hash(&id.to_le_bytes());
        rows.insert(key, projection::row(key, base, Value::Bytes(image)));
        call.commit(&mut self.store, |tx| {
            tx.writer.fork_branch(id, base)?;
            projection::publish(tx.writer, projection::BRANCHES, rows)?;
            tx.record_admin(AdminChange::Branch { id, base })?;
            Ok(Value::Bytes(id.to_le_bytes().to_vec()))
        })?;
        self.admin.branches.insert(id, actor);
        Ok(id)
    }

    pub fn branch_ingress(&mut self, actor: PrincipalId) -> binding::Result<u64> {
        Ok(self.admission(actor)?.ingress())
    }

    pub fn branch_image(&self, actor: PrincipalId, id: u64) -> Result<(Vec<u8>, Vec<BranchEvent>)> {
        self.owner(actor)?;
        let key = content_hash(&id.to_le_bytes());
        let mut row = projection::get(&self.store, projection::BRANCHES, key)?.ok_or(INVALID)?;
        let Some(Value::Bytes(image)) = row.fields.remove(&1) else {
            return Err(INVALID.into());
        };
        Ok((image, self.open_branch(actor, id)?.events().to_vec()))
    }

    pub fn branch_row(
        &self,
        actor: PrincipalId,
        id: u64,
        clearance: &Clearance,
        relation: RelationKey,
        row: &RowId,
    ) -> Result<Option<Row>> {
        let branch = self.open_branch(actor, id)?;
        Ok(branch
            .get(&self.store, actor, clearance, relation, row)?
            .cloned())
    }

    /// Resolves candidate keys against one private overlay and its immutable
    /// base, for a person who is still a member. A row can hold values that
    /// this person may not see. Only a projection withholds those.
    pub fn branch_rows(
        &self,
        actor: PrincipalId,
        id: u64,
        clearance: &Clearance,
        keys: impl IntoIterator<Item = (RelationKey, RowId)>,
    ) -> Result<Vec<(RelationKey, Row)>> {
        let branch = self.open_branch(actor, id)?;
        let mut reader = branch.reader(&self.store, actor, clearance)?;
        let mut rows = Vec::new();
        for (relation, key) in keys {
            if let Some(row) = reader.get(relation, &key)? {
                rows.push((relation, row.clone()));
            }
        }
        Ok(rows)
    }

    /// Looks up the caller's original invocation in this branch alone.
    pub fn branch_receipt(
        &self,
        actor: PrincipalId,
        id: u64,
        target: EventTarget,
        key: &[u8],
    ) -> Result<Option<Box<commonfabric_core_store::schema::outcome::Outcome>>> {
        let branch = self.open_branch(actor, id)?;
        Ok(
            branch_invocation(branch.events(), actor, &target.encode(), key)
                .cloned()
                .map(Box::new),
        )
    }

    /// Records a trusted executor decision and returns the outcome for the
    /// sender. Only the executor may build the overlay, and the event
    /// principal must be the session principal.
    pub fn branch_event(
        &mut self,
        session: Session,
        id: u64,
        event: QueuedEvent,
        overlay: EventOverlay,
    ) -> Result<EventOutcome> {
        let proof = self.call.as_ref().and(self.signer.as_deref()).cloned();
        let provenance = self.call.as_ref().and_then(|call| call.provenance.clone());
        self.branch_event_with_signer(session, id, event, overlay, proof, provenance)
    }

    /// Records the verified invocation proof alongside the branch decision.
    pub fn branch_event_with_signer(
        &mut self,
        session: Session,
        id: u64,
        event: QueuedEvent,
        overlay: EventOverlay,
        signed: Option<SignedBy>,
        provenance: Option<Provenance>,
    ) -> Result<EventOutcome> {
        let actor = session.principal;
        self.require(actor, Role::Writer)?;
        if session.acts_for != provenance.is_some()
            || actor.0 != event.principal
            || event.target == REHEARSAL
        {
            return Err(ReasonClass::Invalid.into());
        }
        let mut branch = self.open_branch(actor, id)?;
        Ok(branch.record_with_signer(&mut self.store, event, overlay, signed, provenance)?)
    }

    /// Replays the branch in a host that needs only the store for its events.
    pub fn merge_branch(
        &mut self,
        session: Session,
        id: u64,
        now_ms: i64,
        mut execute: impl FnMut(Replay<'_>) -> Result<EventOutcome>,
    ) -> Result<MergeReport> {
        let mut merge = self.begin_merge(session, id, now_ms)?;
        while let Some(mut replay) = merge.next(self, |space| space)? {
            let (space, step) = replay.parts();
            let result = match step.input(space) {
                Ok(Replay::Removed) => Ok(EventOutcome::Accepted(vec![])),
                input => input.and_then(&mut execute),
            };
            replay.record(result)?;
        }
        merge.finish(self, Value::Unit)
    }

    /// Checks the branch and its policy before any of its inputs reach the host.
    pub fn begin_merge(&mut self, session: Session, id: u64, now_ms: i64) -> Result<BranchMerge> {
        let actor = session.principal;
        self.owner(actor)?;
        let branch = self.open_branch(actor, id)?;
        let input = self.history_input(actor, now_ms)?;
        // M11.3 revalidates policy and selects the inputs. Release its store
        // borrow before reentering save and remove through the space writer.
        let report = history::merge_branch(&mut self.store, &branch, input, |_, _| {
            Ok(EventOutcome::Accepted(vec![]))
        })?;
        Ok(BranchMerge {
            session,
            id,
            now_ms,
            branch,
            report,
            index: 0,
        })
    }

    pub fn discard_branch(&mut self, session: Session, id: u64) -> Result<()> {
        self.owner(session.principal)?;
        if !self.admin.branches.contains_key(&id) {
            return Err(ReasonClass::NotFound.into());
        }
        self.close_branch(
            session.principal,
            id,
            SpaceVerbId::Discard,
            Value::Unit,
            self.call.as_ref().map_or(0, |c| c.created),
        )
    }

    fn close_branch(
        &mut self,
        actor: PrincipalId,
        id: u64,
        verb: SpaceVerbId,
        result: Value,
        time: i64,
    ) -> Result<()> {
        let call = self.invocation(actor, verb, None, [0; 32], time)?;
        let mut rows = projection::load(&self.store, projection::BRANCHES)?;
        rows.remove(&content_hash(&id.to_le_bytes()));
        call.commit(&mut self.store, |tx| {
            tx.writer.discard_branch(id)?;
            projection::publish(tx.writer, projection::BRANCHES, rows)?;
            tx.record_admin(if verb == SpaceVerbId::Merge {
                AdminChange::Merge(id)
            } else {
                AdminChange::Discard(id)
            })?;
            Ok(result)
        })?;
        self.admin.branches.remove(&id);
        Ok(())
    }

    fn history_input(&mut self, actor: PrincipalId, now_ms: i64) -> Result<history::Input> {
        Ok(history::Input {
            actor,
            ingress: self.admission(actor)?.ingress(),
            now_ms,
            plan_hash: [0; 32],
        })
    }

    /// A retained event is individually undoable only when its batch
    /// contains no other event. M11.3 stores prior values per batch. The
    /// hook writes the text index entries of the changed rows. Without one
    /// the commit unpublishes the indexes over their collections.
    pub fn undo(
        &mut self,
        session: Session,
        sender: PrincipalId,
        event_id: &[u8],
        now_ms: i64,
        derive: Option<&mut dyn DeriveHook>,
    ) -> Result<UndoReport> {
        let actor = session.principal;
        self.require(actor, role_over(sender == actor))?;
        let target=self.store.read(|s|{
            let head=s.image_positions()?;
            for position in (log::history_floor(s)?.max(1)..=head.batch).rev() {
                let record=log::read_batch(s,head.generation,position)?.ok_or(INVALID)?;
                if record.events.iter().any(|e| e.principal==sender.0 && e.outcome.applied() && matches!(&e.outcome,EventOutcome::Invocation{receipt,..} if receipt.event.as_deref()==Some(event_id))) {
                    return Ok(Some((position,record.events.len())));
                }
            }
            Ok(None)
        })?.ok_or(ReasonClass::NotFound)?;
        if target.1 != 1 {
            return Err(ReasonClass::Guard.into());
        }
        let call = self.invocation(
            actor,
            SpaceVerbId::Undo,
            None,
            content_hash(event_id),
            now_ms,
        )?;
        Ok(history::undo_event(
            &mut self.store,
            target.0,
            &call.event(None),
            derive,
            |report| undo_result(report).into(),
        )?)
    }

    /// Restores data at the chosen batch without changing membership.
    pub fn recover(
        &mut self,
        session: Session,
        target: u64,
        now_ms: i64,
    ) -> Result<RecoveryReport> {
        let actor = session.principal;
        self.owner(actor)?;
        let call = self.invocation(
            actor,
            SpaceVerbId::Recover,
            None,
            recovery_digest(target),
            now_ms,
        )?;
        Ok(history::recover_event(
            &mut self.store,
            target,
            &call.event(None),
            |report| recovery_result(report).into(),
        )?)
    }
}

fn location(l: &history::Location) -> Value {
    let mut fields = BTreeMap::from([
        (1, Value::Bytes(l.relation.lineage.0.to_vec())),
        (2, Value::Int(l.relation.relation.0.into())),
        (3, Value::Bytes(l.id.to_vec())),
    ]);
    if let Some(field) = l.field {
        fields.insert(4, Value::Int(field.into()));
    }
    Value::Record(fields)
}

/// Encodes restored fields and conflicts at the undo batch.
pub fn undo_result(report: &UndoReport) -> Value {
    let restored = Value::Array(report.restored.iter().map(|l| Some(location(l))).collect());
    let skipped = Value::Array(
        report
            .skipped
            .iter()
            .map(|(l, reason)| {
                let mut fields = BTreeMap::from([(1, location(l))]);
                match reason {
                    history::SkipReason::ModifiedSince { by_batch } => {
                        fields.insert(2, Value::Bytes(by_batch.to_le_bytes().to_vec()));
                    }
                    history::SkipReason::Policy => {
                        fields.insert(3, Value::Bool(true));
                    }
                    history::SkipReason::LiveMismatch => {}
                }
                Some(Value::Record(fields))
            })
            .collect(),
    );
    Value::Record(
        [
            (1, Value::Bytes(report.batch.to_le_bytes().to_vec())),
            (2, restored),
            (3, skipped),
        ]
        .into(),
    )
}

/// The receipt records the requested point alongside the batch that restored it.
pub fn recovery_result(report: &RecoveryReport) -> Value {
    Value::Record(
        [
            (1, Value::Bytes(report.batch.to_le_bytes().to_vec())),
            (2, Value::Int(report.restored as i64)),
            (3, Value::Int(report.removed as i64)),
            (
                4,
                Value::Array(report.expired.iter().map(|l| Some(location(l))).collect()),
            ),
            (5, Value::Bytes(report.target.to_le_bytes().to_vec())),
        ]
        .into(),
    )
}

/// LIFE-69 recovery record with one bytes field. The fixed eight-byte
/// payload preserves the entire unsigned batch range in the ABI.
pub fn recovery_digest(target: u64) -> Hash {
    let mut arguments = Vec::with_capacity(21);
    arguments.extend(1u32.to_le_bytes());
    arguments.extend(1u32.to_le_bytes());
    arguments.push(5);
    arguments.extend(8u32.to_le_bytes());
    arguments.extend(target.to_le_bytes());
    content_hash(&arguments)
}

/// The public part of a merge outcome. Handler results and the private
/// commit bit of an undisclosed invocation stay in the store.
pub enum MergeVerdict {
    Committed,
    Refused(ReasonClass),
    Undisclosed,
}

impl From<&EventOutcome> for MergeVerdict {
    fn from(outcome: &EventOutcome) -> Self {
        let disposition = match outcome {
            EventOutcome::Accepted(_) => return Self::Committed,
            EventOutcome::Refused(reason) => &reason.clone().disposition(),
            EventOutcome::Invocation { receipt, .. } => &receipt.disposition,
        };
        match disposition {
            Disposition::Committed { .. } => Self::Committed,
            Disposition::Refused { reason } => Self::Refused(reason.class()),
            Disposition::Fault => Self::Refused(ReasonClass::Handler),
            Disposition::PlanChanged => Self::Refused(ReasonClass::Guard),
            Disposition::Undisclosed => Self::Undisclosed,
        }
    }
}

/// Ordered inputs and their decisions. A retry reuses every recorded decision.
pub struct BranchMerge {
    session: Session,
    id: u64,
    now_ms: i64,
    branch: Branch,
    report: MergeReport,
    index: usize,
}

/// The host and its admitted input. The outer call stays suspended only
/// while the host runs this step, even if it leaves before recording a result.
pub struct ReplayGuard<'a, H> {
    host: &'a mut H,
    space: fn(&mut H) -> &mut SpaceInstance,
    step: MergeStep<'a>,
    signer: Option<Box<SignedBy>>,
}

impl<H> Drop for ReplayGuard<'_, H> {
    fn drop(&mut self) {
        let space = (self.space)(self.host);
        space.call = self.step.call.take();
        space.signer = self.signer.take();
    }
}

pub struct MergeStep<'a> {
    merge: &'a mut BranchMerge,
    call: Option<super::Call>,
}

impl BranchMerge {
    /// Skips the committed prefix and records any refusals from admission.
    pub fn next<'a, H>(
        &'a mut self,
        host: &'a mut H,
        core: fn(&mut H) -> &mut SpaceInstance,
    ) -> Result<Option<ReplayGuard<'a, H>>> {
        let space = core(host);
        while let Some((ingress, outcome)) = self.report.outcomes.get_mut(self.index) {
            if let Some(verdict) = space.store.merge_replay(self.id, *ingress)? {
                *outcome = verdict;
            } else if outcome.applied() {
                let step = MergeStep {
                    merge: self,
                    call: space.call.take(),
                };
                let signer = space.signer.take();
                return Ok(Some(ReplayGuard {
                    host,
                    space: core,
                    step,
                    signer,
                }));
            } else {
                space
                    .store
                    .write(|w| w.record_merge_replay(self.id, *ingress, outcome))?;
            }
            self.index += 1;
        }
        Ok(None)
    }

    pub fn report(&self) -> &MergeReport {
        &self.report
    }

    /// Discards the completed branch and publishes the client's result in one transaction.
    pub fn finish(self, space: &mut SpaceInstance, result: Value) -> Result<MergeReport> {
        if self.index != self.report.outcomes.len() {
            return Err(INVALID.into());
        }
        space.close_branch(
            self.session.principal,
            self.id,
            SpaceVerbId::Merge,
            result,
            self.now_ms,
        )?;
        Ok(self.report)
    }
}

impl MergeStep<'_> {
    /// Runs a space operation or returns the application event to its host.
    pub fn input<'s>(&'s self, space: &'s mut SpaceInstance) -> Result<Replay<'s>> {
        let merge = &*self.merge;
        let event = &merge.branch.events()[merge.index];
        let session = merge.session;
        let branch = merge.id;
        let now_ms = merge.now_ms;
        if self.call.as_ref().is_some_and(|call| {
            event.target
                == EventTarget {
                    instance: call.instance,
                    handler: super::following::Verb::Apply as u32,
                    owning_row: None,
                }
                .encode()
        }) {
            if space.role(PrincipalId(event.principal)) != Some(Role::Owner) {
                return Err(ReasonClass::Role(Role::Owner).into());
            }
            return Ok(Replay::Apply(space, event));
        }
        let sender = PrincipalId(event.principal);
        let needed = if event.target == REHEARSAL {
            Role::Owner
        } else {
            Role::Writer
        };
        if space.role(sender).is_none_or(|role| role < needed) {
            return Err(ReasonClass::Role(needed).into());
        }
        if event.target == b"cf-space/remove" {
            if sender != session.principal {
                return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
            }
            let [arg] = event.arguments.as_slice() else {
                return Err(ReasonClass::Invalid.into());
            };
            let id = Id::from_bytes(
                arg.value
                    .as_slice()
                    .try_into()
                    .map_err(|_| ReasonClass::Invalid)?,
            );
            space.remove_as(session, id, now_ms, Some((branch, event)))?;
            return Ok(Replay::Removed);
        }
        let replay = if event.target == REHEARSAL {
            let [_, bundle, guard, key, ..] = event.arguments.as_slice() else {
                return Err(INVALID.into());
            };
            let condition = match guard.value.as_slice() {
                [] => SaveCondition::None,
                [0] => SaveCondition::Absent,
                bytes => SaveCondition::Revision(u64::from_le_bytes(
                    bytes.try_into().map_err(|_| INVALID)?,
                )),
            };
            let request = SaveRequest {
                client_event_id: &key.value,
                condition,
                now_ms,
                expected_plan_hash: Some(PlanHash(event.plan_hash)),
                check: false,
                branch: None,
            };
            Replay::Save(Box::new(ReplaySave {
                provenance: event.provenance.clone(),
                signer: space
                    .store
                    .read(|s| signers::for_event(s, event))?
                    .map(Box::new),
                space,
                actor: sender,
                merger: session.principal,
                merger_provenance: self.call.as_ref().and_then(|c| c.provenance.clone()),
                request,
                bundle: SourceBundle::decode(&bundle.value).map_err(Error::from)?,
            }))
        } else {
            if matches!(event.outcome, EventOutcome::Invocation { .. })
                && !event
                    .target
                    .first_chunk::<32>()
                    .is_some_and(|id| space.live_instance(Id::from_bytes(*id)))
            {
                return Err(ReasonClass::NotFound.into());
            }
            Replay::Event(&mut space.store, event)
        };
        Ok(replay)
    }

    /// The original event and the store used to admit and commit it.
    pub fn event(&self) -> &BranchEvent {
        &self.merge.branch.events()[self.merge.index]
    }

    pub fn store<'s>(&self, space: &'s mut SpaceInstance) -> &'s mut Store {
        &mut space.store
    }
}

impl<'a, H> ReplayGuard<'a, H> {
    pub fn parts(&mut self) -> (&mut H, &MergeStep<'a>) {
        (self.host, &self.step)
    }

    /// Advances past the step only when its decision is durable.
    pub fn record(self, replay: Result<EventOutcome>) -> Result<()> {
        let space = (self.space)(self.host);
        let merge = &mut *self.step.merge;
        let (ingress, outcome) = &mut merge.report.outcomes[merge.index];
        *outcome = match replay {
            Ok(outcome) => outcome,
            Err(AdminError::Denied(reason)) => EventOutcome::Refused(RefusalReason::Denied(reason)),
            Err(AdminError::Refused(class)) => EventOutcome::Refused(RefusalReason::from(class)),
            Err(AdminError::Save(reason)) => {
                EventOutcome::Refused(RefusalReason::from(reason.class()))
            }
            // Nothing of the step remains (STORE-83).
            Err(AdminError::Store(Error::WalBudgetExceeded)) => {
                EventOutcome::Refused(RefusalReason::CommitPages)
            }
            Err(other) => {
                space.fenced = true;
                return Err(other);
            }
        };
        if space.store.merge_replay(merge.id, *ingress)?.is_none() {
            space
                .store
                .write(|w| w.record_merge_replay(merge.id, *ingress, outcome))?;
        }
        merge.index += 1;
        Ok(())
    }
}

/// The host re-admits the original input. Overlay rows and effects stay private.
pub enum Replay<'a> {
    Removed,
    Event(&'a mut Store, &'a BranchEvent),
    Apply(&'a mut SpaceInstance, &'a BranchEvent),
    Save(Box<ReplaySave<'a>>),
}

pub struct ReplaySave<'a> {
    provenance: Option<Provenance>,
    signer: Option<Box<SignedBy>>,
    space: &'a mut SpaceInstance,
    actor: PrincipalId,
    merger: PrincipalId,
    merger_provenance: Option<Provenance>,
    request: SaveRequest<'a>,
    bundle: SourceBundle,
}

impl ReplaySave<'_> {
    pub fn bundle(&self) -> &SourceBundle {
        &self.bundle
    }

    /// See [`SpaceInstance::created_locks`].
    pub fn created_locks(&self, lineage: LineageId) -> binding::Result<BTreeMap<Hash, Vec<u8>>> {
        self.space.created_locks(lineage)
    }

    pub fn install<'a>(
        self,
        current: impl FnOnce() -> bool,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<EventOutcome> {
        let hash = self.bundle.hash().map_err(Error::from)?.0;
        let result = self.space.save_as(
            self.actor,
            self.request,
            self.signer,
            self.provenance,
            SaveAuthority {
                host: None,
                merger: Some(self.merger),
                merger_provenance: self.merger_provenance,
                current,
            },
            || {
                let compiled = compile()?;
                if compiled
                    .files
                    .record(compiled.compiler_version)
                    .is_ok_and(|record| record.bundle_hash == hash)
                {
                    Ok(compiled)
                } else {
                    Err(vec![
                        "Replayed source differs from the recorded bundle".into(),
                    ])
                }
            },
        )?;
        match result {
            SaveResult::Saved { saved, .. } => {
                Ok(EventOutcome::Accepted(saved.plan_hash.0.to_vec()))
            }
            _ => Err(AdminError::Save(SaveRefusal::Compile)),
        }
    }
}

#[test]
fn principal_rosters_validate_each_text_and_opaque_binding() {
    let types = [TypeDef::Principal, TypeDef::Array { element: TypeId(0) }];
    let accepts = |items: Vec<Value>| {
        compatible_value(
            &types,
            TypeId(1),
            &Value::Array(items.into_iter().map(Some).collect()),
        )
    };
    let did = MlDsa65Did::from_digest([1; 32]).to_string();
    let principal = Value::Text(did.as_bytes().to_vec());
    assert!(accepts(vec![
        principal.clone(),
        Value::Opaque(did.into_bytes())
    ]));
    for bad in [
        Value::Text(b"not-a-did".to_vec()),
        Value::Opaque(b"not-a-did".to_vec()),
    ] {
        assert!(!accepts(vec![bad.clone()]));
        assert!(!accepts(vec![principal.clone(), bad]));
    }
}
