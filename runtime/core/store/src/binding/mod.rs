//! Opens a space, applies plan schemas atomically, and reads durable snapshots.

pub mod aggregate;
mod backfill;
mod checkpoint;
mod columns;
pub(crate) use columns::LaterColumns;
mod connection;
mod copied;
pub use copied::{Copied, Refused};
pub(crate) mod files;
mod origins;
pub(crate) use origins::EFFECT_ORIGINS;
pub use origins::EngineIntent;
mod parked;
#[cfg(target_os = "linux")]
mod portions;
pub(crate) mod probe;
#[cfg(all(
    any(test, feature = "test-support"),
    any(target_os = "macos", target_os = "linux")
))]
pub use probe::{FullSyncFailure, with_failed_fullfsync};
#[cfg(feature = "test-support")]
pub use probe::{ProcessIo, observe_process_io, process_io, watch_entry_pages};
pub use probe::{ThreadIo, configure_sqlite, thread_io};

/// Registers the shared store VFS once, including for concurrent opens.
pub fn initialize_sqlite() -> Result<()> {
    Ok(probe::register()?)
}
pub use parked::{ParkedRead, is_unused};
mod read_gate;
mod release;
pub(crate) use release::MigrationImage;
pub use release::ReleaseMigration;
pub mod groups;
mod retention;
mod rows;
pub(crate) mod sender;
pub use sender::{PERSONAL_BYTES, SenderLimits};
mod source;
mod source_event;
mod source_stage;
pub(crate) mod steps;
mod text;
mod unwanted;
pub(crate) use unwanted::check as check_wanted;
pub use unwanted::{asked, is_unwanted, read_unless, work_to_end};

#[cfg(test)]
mod event_crash_tests;

use std::{
    borrow::Cow,
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fmt, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use commonfabric_core_ir::plan::{
    CodecError, ExecutablePlan, FieldId, LineageId, MAX_HEADER_BYTES, PlanHash, PlanTable,
    PolicyDef, PolicyId, RelationDef, RelationId, SubPlanTarget, SubPlanUse, SubPlanUseId,
    decode_hashed_executable, encode_executable, executable_hash, executable_lineage,
};
use rusqlite::{OpenFlags, Transaction, TransactionBehavior, params};

use crate::park::{lock, synced, wal};
use crate::schema::{
    Index, LABEL_DEADLINES, METADATA, RelationKey, Schema, index_id, packed::Layout,
};
use crate::sequencer::SpacePositions;

use self::{
    checkpoint::{BACKPRESSURE_PAGES, CHECKPOINT_PAGES, Checkpointer},
    copied::Lent,
    read_gate::ReadGate,
};

pub use backfill::Backfill;
pub use connection::Work;
pub(crate) use connection::{Database, DatabaseIdentity, ReadOnlyDb};
pub(crate) use retention::retire_blob;
pub use retention::{Retention, RetentionProgress};
pub(crate) use rows::{
    BLOB_THRESHOLD, BlobCache, column_hash, column_key, external_hash, fetch_blob, load_column,
    release_blob, retain_blob, retain_existing,
};
pub use rows::{
    ReferenceLabels, Row, RowLabels, RowScope, ScanBatch, ScanHeader, TextNumbers, Window,
};
pub use source::{SourceBundleRecord, SourceFiles, SourcePlan, StoredSourceBundle};
pub use source_event::{CreatedUpgrade, SourceInstall};

const WAL_HEADER: u64 = 32;
const WAL_FRAME_HEADER: u64 = 24;
/// The WAL frames one write transaction may add before it is rolled back.
pub const WAL_BATCH_FRAMES: i32 = 512;
// Plans can name a source bundle and a debug section.
const FORMAT: &[u8] = b"6";

/// Sequenced commits have room for an 8 MiB argument, its rows, ordered
/// keys, FTS postings and history. The guard counts actual WAL frames,
/// including sector padding. At 4 KiB per page the ceiling is 48 MiB.
pub const COMMIT_PAGES: i32 = 12_288;

/// A transaction that finds this many pages in the WAL empties it. A small one
/// goes on instead while the WAL is read or copied. The host starts no large
/// commit above half of it (`log_is_full`), so that the other half has room for
/// small commits while the WAL is copied.
const HIGH_WATER_PAGES: u32 = 2 * COMMIT_PAGES as u32;

/// From this many pages on, a commit tells long reads to end. They have until
/// high water to notice before the commit of an event waits for them.
const END_READS_PAGES: u32 = HIGH_WATER_PAGES / 4 * 3;

/// Recovery must accept the largest commit starting just below high water. A
/// transaction that could pass this empties the WAL first. Another version of
/// the server can open the space next, and refuses a longer WAL too.
pub const WAL_PAGE_BOUND: u64 = HIGH_WATER_PAGES as u64 + COMMIT_PAGES as u64;

/// A bulk transaction asks for a passive checkpoint when it leaves this many
/// frames. One event of an import can pass `CHECKPOINT_PAGES` many times.
const BULK_CHECKPOINT_PAGES: u32 = COMMIT_PAGES as u32 * 2 / 3;

/// Errors from the store's schema, codec, or SQLite binding.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(io::Error),
    Plan(commonfabric_core_ir::plan::CodecError),
    Packed(crate::schema::packed::InvalidPacked),
    Key(crate::schema::key::InvalidKey),
    Format(&'static str),

    /// A failed check and zero-based byte offset for a stored BLOB field.
    BlobDecode {
        offset: usize,
        check: &'static str,
    },

    MissingContribution(RelationKey),
    WritePoisoned,
    WalBudgetExceeded,
    TextIndexRetired,

    /// A failed commit may be recovered because WAL cleanup was unconfirmed.
    CommitOutcomeIndeterminate,

    /// Another store holds the space writer lock.
    SpaceLocked,

    /// A complete WAL header or frame failed validation.
    WalCorrupt {
        offset: u64,
    },

    /// Catch-up requires a fresh snapshot of this partition.
    BelowChangeFloor {
        partition: u32,
        floor: u64,
    },

    CheckpointBusy,
    CheckpointClosed,

    /// A commit needed the room in the log that this read kept from being
    /// reused. The same read can start again.
    ReadEnded,
    ReadersOpen,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => error.fmt(formatter),
            Self::Io(error) => error.fmt(formatter),
            Self::Plan(error) => error.fmt(formatter),
            Self::Packed(error) => error.fmt(formatter),
            Self::Key(error) => error.fmt(formatter),
            Self::Format(message) => formatter.write_str(message),
            Self::BlobDecode { offset, check } => write!(formatter, "{check} at byte {offset}"),
            Self::MissingContribution(key) => write!(formatter, "Missing contribution in {key:?}"),
            Self::WritePoisoned => {
                formatter.write_str("A failed row operation aborted the write batch")
            }
            Self::WalBudgetExceeded => {
                formatter.write_str("A write transaction exceeded its WAL frame budget")
            }
            Self::TextIndexRetired => {
                formatter.write_str("Text search index retired during rebuild")
            }
            Self::CommitOutcomeIndeterminate => {
                formatter.write_str("The commit outcome is indeterminate until the store reopens")
            }
            Self::SpaceLocked => formatter.write_str("The space is locked by another writer"),
            Self::WalCorrupt { offset } => write!(formatter, "Corrupt SQLite WAL at byte {offset}"),
            Self::BelowChangeFloor { partition, floor } => write!(
                formatter,
                "Partition {partition} requires a fresh snapshot below position {floor}"
            ),
            Self::CheckpointBusy => {
                formatter.write_str("A read snapshot is holding back the WAL checkpoint")
            }
            Self::ReadEnded => formatter.write_str("The read ended to make room in the log"),
            Self::CheckpointClosed => formatter.write_str("The checkpoint connection has closed"),
            Self::ReadersOpen => formatter.write_str("Read connections are still open"),
        }
    }
}

impl std::error::Error for Error {}

macro_rules! conversions {
    ($($variant:ident: $ty:ty),+ $(,)?) => {
        $(impl From<$ty> for Error {
            fn from(error: $ty) -> Self {
                Self::$variant(error)
            }
        })+
    };
}

conversions! {
    Sqlite: rusqlite::Error,
    Io: io::Error,
    Plan: commonfabric_core_ir::plan::CodecError,
    Packed: crate::schema::packed::InvalidPacked,
    Key: crate::schema::key::InvalidKey,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Default)]
struct Catalog {
    collaborative: bool,
    aggregates: BTreeMap<RelationKey, Vec<aggregate::Definition>>,
    schemas: BTreeMap<RelationKey, Schema>,
    layouts: BTreeMap<u32, (String, Layout)>,
}

impl Catalog {
    fn load(db: &Database) -> Result<Self> {
        let mut catalog = Self::default();
        aggregate::load(db, &mut catalog)?;
        for (lineage, relation, schema) in db.query(
            "SELECT lineage, relation, schema FROM relation_schema",
            [],
            |row| {
                Ok((
                    row.get::<_, [u8; 32]>(0)?,
                    row.get(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            },
        )? {
            let key = RelationKey {
                lineage: LineageId(lineage),
                relation: RelationId(relation),
            };
            let schema: Schema = from_bytes(&schema)?;
            catalog.collaborative |= schema.fields.values().any(|f| f.collaborative);
            catalog.schemas.insert(key, schema);
        }
        for (id, relation, fields) in
            db.query("SELECT layout, relation, fields FROM layouts", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, Vec<u8>>(2)?))
            })?
        {
            let layout: Layout = from_bytes(&fields)?;
            if layout.id() != id {
                return Err(Error::Format(
                    "Packed layout ID differs from its catalog key",
                ));
            }
            catalog.layouts.insert(id, (relation, layout));
        }
        Ok(catalog)
    }

    fn install(
        &mut self,
        db: &Database,
        plan: &ExecutablePlan,
        retirement: bool,
        visibility: &mut impl FnMut(RelationKey, Index, &Row) -> Result<crate::LabelClassId>,
    ) -> Result<PlanHash> {
        let schemas = Schema::derive(plan).map_err(Error::Format)?;
        for (relation, mut schema) in schemas {
            if !self.collaborative && schema.fields.values().any(|f| f.collaborative) {
                db.batch(crate::schema::TEXT_TABLES)?;
                self.collaborative = true;
            }
            let key = RelationKey {
                lineage: plan.header.lineage,
                relation,
            };
            let prior = self.schemas.get(&key);
            schema.generation = prior.map_or(0, |p| p.generation);
            let table = schema.table(key);
            let packed = schema
                .fields
                .iter()
                .filter_map(|(&field, def)| (!def.column).then_some((field, def.kind)))
                .collect();
            if let Some(previous) = prior
                && self.layout(&table, previous.layout)?.fields() == &packed
            {
                schema.layout = previous.layout;
            } else {
                schema.layout = self
                    .layouts
                    .last_key_value()
                    .map_or(Some(1), |(&id, _)| id.checked_add(1))
                    .ok_or(Error::Format("Packed layout ID exhausted"))?;
                let layout = Layout::new(schema.layout, packed);
                db.execute(
                    "INSERT INTO layouts VALUES (?, ?, ?)",
                    params![schema.layout, table, to_bytes(&layout)?],
                )?;
                self.layouts.insert(schema.layout, (table.clone(), layout));
            }
            let cover_windows = || rows::cover_windows(db, plan, key, &schema);
            if prior == Some(&schema) {
                cover_windows()?;
                continue;
            }
            if self.aggregates.contains_key(&key) {
                return Err(Error::Format("Aggregate source changes require a rebuild"));
            }
            match prior {
                None => {
                    db.batch(&schema.create_table(&table))?;
                    for ddl in schema.create_indexes(&table) {
                        db.batch(&ddl)?;
                    }
                }
                Some(old) => {
                    crate::sequencer::forget_redefined_indexes(db, key, old, &schema)?;
                    migrate(db, self, key, plan, &schema, retirement, visibility)?;
                }
            }
            cover_windows()?;
            db.execute(
                "INSERT INTO relation_schema VALUES (?, ?, ?) ON CONFLICT DO UPDATE SET schema = excluded.schema",
                params![key.lineage.0, key.relation.0, to_bytes(&schema)?],
            )?;
            self.schemas.insert(key, schema);
        }
        for &id in plan.relations.keys() {
            if let Some(def) = aggregate::Definition::declared(plan, id)
                && !self
                    .aggregates
                    .get(&def.source)
                    .is_some_and(|defs| defs.contains(&def))
            {
                def.install(db, self)?;
                self.aggregates.entry(def.source).or_default().push(def);
            }
        }
        Self::retain(db, plan)
    }

    fn retain(db: &Database, plan: &ExecutablePlan) -> Result<PlanHash> {
        let executable = encode_executable(plan)?;
        let hash = executable_hash(plan)?;
        retain_plan_frame(db, hash, &executable)?;
        Ok(hash)
    }

    fn schema(&self, key: RelationKey) -> Result<&Schema> {
        self.schemas.get(&key).ok_or(Error::Format(
            "Relation is absent from the installed catalog",
        ))
    }

    fn layout(&self, relation: &str, id: u32) -> Result<&Layout> {
        self.layouts
            .get(&id)
            .filter(|(owner, _)| owner == relation)
            .map(|(_, layout)| layout)
            .ok_or(Error::Format("Unknown layout for this relation"))
    }
}

/// An exclusive cold turn can reuse its lease. Shared reads have their own
/// page cache and account for all the work of each request independently.
#[derive(Clone, Copy)]
pub(crate) enum ReadConnection {
    Lease,
    Independent,
}

enum OpenMode {
    Standalone,
    Writer,
    Read(ReadConnection),
}

// Includes rolled-back attempts and is shared across all sites in a write.
const TEXT_MERGE_STEPS: usize = 4;
// A mail-sized flush can add more than 32 leaves. Merging also rewrites
// the inputs, so leave most of the frame allowance for those writes.
const TEXT_MERGE_PAGES: i32 = 64;

pub(crate) enum TextMaintenance {
    Idle,
    Merge(u64),
    Retire,
    Cleanup,
}

#[derive(Clone, Copy)]
enum MergeStep {
    Pages(i32),
    SingleTerm,
    Retire,
    Cleanup(usize),
}

/// Standalone importers share the writer with maintenance. A directory
/// supplies separate turns and needs only emergency work on a write.
#[derive(Clone, Copy, Default)]
enum TextWork {
    #[default]
    Pressure,
    Rotate,
    Bulk,
    Drain,
}

impl TextWork {
    fn should_merge(self, segments: u64, progressed: bool) -> bool {
        match self {
            Self::Pressure => segments >= crate::search::SEGMENT_PRESSURE,
            Self::Rotate => !progressed || segments >= crate::search::SEGMENT_PRESSURE,
            // Start extra work halfway to a second full level of inputs.
            Self::Bulk => !progressed || segments >= 24,
            Self::Drain => true,
        }
    }
}

struct TextPass {
    remaining: usize,
    save_rotation: bool,
    work: TextWork,
}

impl TextPass {
    fn new(save_rotation: bool) -> Self {
        Self {
            remaining: TEXT_MERGE_STEPS,
            save_rotation,
            work: TextWork::Rotate,
        }
    }
}

#[derive(Default)]
struct TextMerges {
    scheduled: bool,
    foreground: TextWork,
    pending: BTreeMap<u32, (crate::search::Index, MergeStep)>,
    next: u32,
}

impl TextMerges {
    /// Recovers work from FTS5 directories and retired entry-number cursors.
    /// Unfinished builds and incompatible formats wait for reset.
    fn recover(db: &Database) -> Result<Self> {
        let mut merges = Self::default();
        if !has_search_formats(db)? {
            return Ok(merges);
        }
        let indexes = db.query(
            "SELECT idx, fields FROM search_formats WHERE ready IN (-2,-1) OR (ready=1 AND format=? AND sqlite=?)",
            params![crate::search::FORMAT, crate::search::sqlite_version()],
            |r| {
                Ok(crate::search::Index {
                    id: r.get(0)?,
                    fields: r.get(1)?,
                })
            },
        )?;
        merges.next = crate::log::meta(db, "text_maintenance_next")? as u32;
        for index in indexes {
            // Start recovered work at the smallest ordinary step. Even a
            // one-turn lease can then finish an indivisible posting list.
            let step = match db.run(|c| index.maintenance(c))? {
                TextMaintenance::Idle => continue,
                TextMaintenance::Cleanup => MergeStep::Cleanup(16),
                _ => MergeStep::Pages(1),
            };
            merges.pending.insert(index.id, (index, step));
        }
        if merges.next != 0 {
            merges.foreground = TextWork::Rotate;
        }
        Ok(merges)
    }
}

/// The caller has computed or verified the frame's hash. Reusing a
/// catalog entry must preserve its source metadata and exact bytes.
pub(crate) fn retain_plan_frame(db: &Database, hash: PlanHash, bytes: &[u8]) -> Result<()> {
    if db.execute(
        "INSERT INTO plans (hash, executable) VALUES (?, ?) ON CONFLICT(hash) DO NOTHING",
        params![hash.0, bytes],
    )? == 1
    {
        return Ok(());
    }
    let matching = db.query(
        "SELECT 1 FROM plans WHERE hash = ? AND executable = ?",
        params![hash.0, bytes],
        |_| Ok(()),
    )?;
    if matching.is_empty() {
        return Err(Error::Format("Conflicting retained executable"));
    }
    Ok(())
}

/// Verifies the exact stored frame before using its declarations (PLAN-58).
pub(crate) fn decode_retained_plan(key: PlanHash, bytes: &[u8]) -> Result<ExecutablePlan> {
    let (plan, hash) = decode_hashed_executable(bytes).map_err(|error| Error::Plan(error.rule))?;
    if hash != key {
        return Err(Error::Format("Retained plan hash mismatch"));
    }
    Ok(plan)
}

/// A retained plan, or why this build cannot decode it although its bytes
/// match its hash.
type Retained = std::result::Result<ExecutablePlan, Undecoded>;

struct Undecoded {
    lineage: Option<LineageId>,
    error: CodecError,
}

/// The index `plans_header` holds both columns. SQLite computes the header from
/// the executable for every writer, also for one that does not know the index.
const PLAN_HEADERS: &str = "SELECT hash, substr(executable, 1, 79) FROM plans";
const _: () = assert!(MAX_HEADER_BYTES == 79);

/// Reads the hash and executable at the start of a plan catalog row.
fn retained_plan_row(row: &rusqlite::Row<'_>) -> Result<(PlanHash, Retained)> {
    let key = PlanHash(row.get(0)?);
    let bytes = row
        .get_ref(1)?
        .as_blob()
        .map_err(|_| Error::Format("Invalid retained executable"))?;
    let intact = || commonfabric_core_ir::bundle::content_hash(bytes) == key.0;
    match decode_retained_plan(key, bytes) {
        Err(Error::Plan(error)) if intact() => {
            let lineage = executable_lineage(bytes).ok();
            Ok((key, Err(Undecoded { lineage, error })))
        }
        plan => Ok((key, Ok(plan?))),
    }
}

/// Visits one revision at a time, including plans needed only for replay.
fn visit_retained_plans(db: &Database, mut visit: impl FnMut(PlanHash, Retained)) -> Result<()> {
    db.scan("SELECT hash, executable FROM plans", [], |row| {
        let (key, plan) = retained_plan_row(row)?;
        visit(key, plan);
        Ok(true)
    })
}

/// The plans that a plan names by their hash.
pub fn linked_plans(
    sub_plans: &PlanTable<SubPlanUseId, SubPlanUse>,
) -> impl Iterator<Item = PlanHash> + '_ {
    sub_plans.values().filter_map(|sub| match sub.target {
        SubPlanTarget::Plan { hash } => Some(hash),
        SubPlanTarget::Reference { .. } => None,
    })
}

/// The declarations history reads need from one retained executable.
pub struct PlanDeclarations {
    pub lineage: LineageId,
    pub relations: BTreeMap<RelationId, RelationDef>,
    pub(crate) hash: PlanHash,
    pub policies: BTreeMap<PolicyId, PolicyDef>,
    /// The plans that this one names, such as those of the patterns that it
    /// creates.
    pub(crate) links: Vec<PlanHash>,
}

/// The declarations of the retained plans that this build can decode.
#[derive(Default)]
pub struct RetainedDeclarations {
    pub plans: Vec<PlanDeclarations>,
    /// The lineages of the other plans, as far as those name one.
    undecoded: Vec<Option<LineageId>>,
}

impl RetainedDeclarations {
    /// Whether these are the declarations of all retained plans of a lineage.
    pub fn complete(&self, lineage: LineageId) -> bool {
        !self
            .undecoded
            .iter()
            .any(|other| other.is_none_or(|other| other == lineage))
    }
}

struct DeclarationCache {
    version: i64,
    changes: u64,
    retained: Arc<RetainedDeclarations>,
}

/// The last committed counters read together on this connection.
#[derive(Clone, Copy)]
struct WriterPosition {
    generation: u64,
    batch: u64,
    fence: Option<(u64, u64)>,
    data: i64,
    changes: u64,
    epoch: u64,
}

/// Decodes a scalar subquery on a little-endian metadata counter. An
/// absent key starts at zero. A present value must contain all eight bytes.
pub(crate) fn counter(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<u64> {
    Ok(crate::log::decode_meta(
        row.get::<_, Option<[u8; 8]>>(column)?,
    ))
}

/// A data version is comparable only on the connection that read it.
pub(crate) struct WriterMark(Arc<i64>);

/// A locked space with one primary connection and a separate checkpointer for writes.
pub struct Store {
    pub(crate) members: crate::members::Members,
    // A directory evaluation moves the store at each step. Its stack need
    // not hold a copy of the connection and its caches at every depth.
    db: Box<Database>,
    checkpointer: Option<Checkpointer>,
    catalog: Catalog,
    path: PathBuf,
    page_size: u64,
    readers: Arc<ReadGate>,
    idle_reader: RefCell<Option<Box<Reader>>>,
    idle_projections: RefCell<Vec<Store>>,
    pub(crate) reference_publisher: Option<Arc<crate::space::follow::ReferencePublisher>>,
    text_merges: TextMerges,
    wal_budget_rollbacks: u64,
    unlogged: u64,
    // Weak leases distinguish live staging work from crash leftovers.
    release_jobs: BTreeMap<LineageId, Vec<std::sync::Weak<()>>>,
    pub(crate) retry_limits: crate::events::RetryLimits,
    lock: Option<lock::SpaceLock>,
    projection: bool,
    /// Set if this is a copy. It is the last field, so that the copy counts as
    /// a read until `db` has closed.
    copied: Option<Copied>,
}

/// Numbers the openings of a store and the transactions that change rows
/// outside the batch log. No number repeats within the process.
fn next_unlogged() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn installation_key(lineage: LineageId) -> String {
    use std::fmt::Write;
    let mut key = String::from("installation/");
    for byte in lineage.0 {
        write!(key, "{byte:02x}").unwrap();
    }
    key
}

fn installed_lineage(key: &str) -> Option<LineageId> {
    let hex = key.strip_prefix("installation/")?;
    let mut lineage = [0; 32];
    if hex.len() != 2 * lineage.len() || !hex.is_ascii() {
        return None;
    }
    for (index, byte) in lineage.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * index..][..2], 16).ok()?;
    }
    Some(LineageId(lineage))
}

fn active_plan_key(lineage: LineageId) -> String {
    format!("active/{}", installation_key(lineage))
}

fn active_plan(db: &Database, lineage: LineageId) -> Result<Option<PlanHash>> {
    Ok(db
        .query(
            "SELECT v FROM meta WHERE k=?",
            [active_plan_key(lineage)],
            |r| Ok(PlanHash(r.get(0)?)),
        )?
        .pop())
}

#[cfg(feature = "test-support")]
static TEST_GATES: std::sync::Mutex<BTreeMap<PathBuf, std::sync::Weak<ReadGate>>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Pauses the running server's space until the test releases maintenance.
#[cfg(feature = "test-support")]
pub fn pause_space_reads_for_test(
    path: &Path,
    blocked: impl FnOnce() + Send + 'static,
    paused: impl FnOnce(),
) -> Result<()> {
    let gate = TEST_GATES
        .lock()
        .unwrap()
        .get(&path.canonicalize()?)
        .and_then(std::sync::Weak::upgrade)
        .ok_or(Error::Format("Missing live space"))?;
    let _pause = gate.pause()?;
    gate.notify_waiter(blocked);
    paused();
    Ok(())
}

impl Store {
    /// The executable selected by this lineage's latest committed installation.
    pub fn active_plan(&self, lineage: LineageId) -> Result<Option<PlanHash>> {
        active_plan(&self.db, lineage)
    }

    /// Derives a stable mint from this database's private random instance key.
    pub fn space_identity(&self) -> Result<commonfabric_core_ir::identity::SpaceIdentity> {
        Ok(commonfabric_core_ir::identity::SpaceIdentity::new(
            &self.db.identity()?.instance_id,
        ))
    }

    /// Opens a file-backed space and initializes the format if it is new.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let store = Self::open_locked(path.as_ref(), None, false)?;
        store.take_work();
        Ok(store)
    }

    /// Opens a private deployment database shared only with its snapshot
    /// readers. SQLite keeps both the rollback journal and temp tables in RAM.
    pub fn open_in_memory() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(format!("file:cf-space-{name}?mode=memory&cache=shared"));
        let db = Database::memory(&path)?;
        retention::prepare(&db, None)?;
        let page_size = page_size(&db)?;
        Self::initialize(&db, page_size, crate::sequencer::check_positions)?;
        let catalog = Catalog::load(&db)?;
        let store = Self {
            members: Default::default(),
            db: Box::new(db),
            catalog,
            path,
            page_size,
            checkpointer: None,
            readers: Arc::default(),
            idle_reader: RefCell::default(),
            idle_projections: RefCell::default(),
            retry_limits: Default::default(),
            release_jobs: Default::default(),
            text_merges: TextMerges::default(),
            wal_budget_rollbacks: 0,
            unlogged: next_unlogged(),
            reference_publisher: None,
            lock: None,
            projection: false,
            copied: None,
        };
        store.take_work();
        Ok(store)
    }

    pub(crate) fn open_locked(path: &Path, generation: Option<u64>, managed: bool) -> Result<Self> {
        let mode = if managed {
            OpenMode::Writer
        } else {
            OpenMode::Standalone
        };
        Self::open_with_head(path, generation, mode).map(|(store, _)| store)
    }

    pub(crate) fn open_lease(
        path: &Path,
        generation: Option<u64>,
        read: ReadConnection,
    ) -> Result<(Self, SpacePositions)> {
        Self::open_with_head(path, generation, OpenMode::Read(read))
    }

    fn open_with_head(
        path: &Path,
        generation: Option<u64>,
        mode: OpenMode,
    ) -> Result<(Self, SpacePositions)> {
        #[cfg(all(test, unix))]
        crate::park::fault::wake("lock")?;
        let (path, lock) = lock::acquire(path)?;
        #[cfg(all(test, unix))]
        crate::park::fault::wake("WAL validation")?;
        let wal_bytes_read = wal::validate(&path)?;
        #[cfg(all(test, unix))]
        crate::park::fault::wake("database")?;
        let managed = !matches!(mode, OpenMode::Standalone);
        let validate = |db: &Database| {
            #[cfg(all(test, unix))]
            crate::park::fault::wake("format and generation")?;
            let identity = db.identity()?;
            if generation.is_some_and(|expected| expected != identity.generation) {
                return Err(Error::Format(
                    "Requested generation differs from the store generation",
                ));
            }
            crate::sequencer::check_positions(db)
        };
        // A current database needs only one SQLite schema parse for validation,
        // the catalog and the first request. Keep the lock across any upgrade.
        let lease = if let OpenMode::Read(read) = mode
            && path.try_exists()?
        {
            let db = if matches!(read, ReadConnection::Lease) {
                Database::open_lease(&path)?
            } else {
                // Independent snapshots share SQLite's normal WAL index.
                Database::open(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?
            };
            db.keep_wal_on_close()?;
            let tx = Transaction::new_unchecked(&db.db, TransactionBehavior::Deferred)?;
            let mode = db.query("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))?;
            let current = mode.as_slice() == ["wal"] && writable_metadata(&db)?;
            let head = current.then(|| validate(&db)).transpose()?;
            tx.rollback()?;
            head.map(|head| (db, head))
        } else {
            None
        };
        let (db, checkpointer, page_size, head) = if let Some((db, head)) = lease {
            let page_size = page_size(&db)?;
            (db, None, page_size, head)
        } else {
            synced::prepare(&path)?;
            let db = Database::open(
                &path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
            )?;
            if managed {
                db.keep_wal_on_close()?;
            }
            retention::prepare(&db, generation)?;
            let (checkpointer, page_size) = Self::configure_writer(&db, &path, managed)?;
            let head = Self::prepare_metadata(
                &db,
                &checkpointer,
                managed,
                page_size,
                wal_bytes_read,
                validate,
            )?;
            (db, Some(checkpointer), page_size, head)
        };
        db.record_wal_validation(wal_bytes_read);
        #[cfg(all(test, unix))]
        crate::park::fault::wake("catalog")?;
        let catalog = Catalog::load(&db)?;
        let text_merges = TextMerges::recover(&db)?;
        let mut store = Self {
            members: Default::default(),
            db: Box::new(db),
            checkpointer,
            catalog,
            path,
            page_size,
            readers: Arc::default(),
            idle_reader: RefCell::default(),
            idle_projections: RefCell::default(),
            retry_limits: Default::default(),
            release_jobs: Default::default(),
            text_merges,
            wal_budget_rollbacks: 0,
            unlogged: next_unlogged(),
            reference_publisher: None,
            lock: Some(lock),
            projection: false,
            copied: None,
        };
        if store.checkpointer.is_some() {
            crate::invitations::records::widen_roles(&mut store)?;
            store.ensure_projection_indexes()?;
        }
        store.open_members()?;
        #[cfg(feature = "test-support")]
        TEST_GATES
            .lock()
            .unwrap()
            .insert(store.path.clone(), Arc::downgrade(&store.readers));
        Ok((store, head))
    }

    /// Runs one schema migration step with the same WAL headroom and
    /// passive checkpoints as other bulk writes. A reader can keep its
    /// snapshot while the log has room for the next step.
    pub(crate) fn migration_batch(&mut self, sql: &str) -> Result<u64> {
        self.transact_bounded(COMMIT_PAGES, |db, _| {
            db.batch(sql)?;
            db.run(|conn| Ok(conn.changes()))
        })
    }

    // Only mark the catalog ready once every index is durable. A restart
    // skips completed indexes. Each build gets its own bounded WAL turn.
    fn ensure_projection_indexes(&mut self) -> Result<()> {
        if projection_indexes_ready(&self.db)? {
            return Ok(());
        }
        let old = self
            .db
            .query(
                "SELECT name, instr(sql, 'expiry') > 0 FROM sqlite_schema
             WHERE type='index' AND sql LIKE '%WHERE part=0%'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .into_iter()
            .collect();
        let indexes = self
            .catalog
            .schemas
            .iter()
            .flat_map(|(&key, schema)| rows::projection_upgrade(key, schema, &old))
            .collect::<Vec<_>>();
        for (ddl, fallback) in indexes {
            match self.transact_bounded(COMMIT_PAGES, |db, _| db.batch(&ddl)) {
                // The covering payload can exceed a WAL turn. The same
                // ordered seek also works with a table fetch per result.
                Err(Error::WalBudgetExceeded) if let Some(keys) = fallback => {
                    self.transact_bounded(COMMIT_PAGES, |db, _| db.batch(&keys))?;
                }
                result => result?,
            }
        }
        self.transact(|db, _| {
            db.execute(
                "INSERT OR REPLACE INTO meta (k,v) VALUES ('projection_indexes', X'02')",
                [],
            )?;
            Ok(())
        })
    }

    fn prepare_metadata(
        db: &Database,
        checkpointer: &Checkpointer,
        managed: bool,
        page_size: u64,
        wal_bytes_read: u64,
        validate: impl FnOnce(&Database) -> Result<SpacePositions>,
    ) -> Result<SpacePositions> {
        // A current store with a complete head needs no migration budget.
        // The exclusive lock covers this check and the subsequent catalog load.
        if managed && writable_metadata(db)? {
            return validate(db);
        }
        if wal_bytes_read >= wal_high_water_bytes(page_size, BACKPRESSURE_PAGES) {
            checkpointer.truncate()?;
        }
        let head = Self::initialize(db, page_size, validate)?;
        // An existing catalog can need more frames than a metadata batch.
        // Keep parked readers on their snapshots while SQLite builds the index.
        if !plan_headers_ready(db)? {
            match bounded_transaction(db, page_size, COMMIT_PAGES, |db| {
                db.batch(crate::schema::PLAN_HEADER_INDEX)
            }) {
                Ok(()) => {}
                // The catalog only grows. Read headers from the table rather
                // than repeat a failed bulk build each time the space opens.
                Err(Error::WalBudgetExceeded) => transaction(db, page_size, |db| {
                    db.batch("INSERT INTO meta (k, v) VALUES ('plans_header_too_large', X'01')")
                })?,
                Err(error) => return Err(error),
            }
        }
        Ok(head)
    }

    fn initialize(
        db: &Database,
        page_size: u64,
        validate: impl FnOnce(&Database) -> Result<SpacePositions>,
    ) -> Result<SpacePositions> {
        transaction(db, page_size, |db| {
            db.batch(METADATA)?;
            rows::prepare_blob_counts(db)?;
            db.execute(
                "INSERT OR IGNORE INTO meta (k, v)
                     VALUES ('store_instance_id', randomblob(32))",
                [],
            )?;
            crate::members::prepare(db)?;
            db.batch(crate::space::SCHEMA)?;
            db.batch(crate::space::follow::SCHEMA)?;
            db.execute(
                "INSERT OR IGNORE INTO meta (k, v) VALUES ('format', ?)",
                [FORMAT],
            )?;
            let versions = db.query("SELECT v FROM meta WHERE k = 'format'", [], |row| {
                row.get::<_, Vec<u8>>(0)
            })?;
            if versions.as_slice() == [b"3"] {
                migrate_deadline_positions(db)?;
            }
            if matches!(
                versions.first().map(Vec::as_slice),
                Some(b"3" | b"4" | b"5")
            ) {
                source::migrate(db)?;
                db.execute("UPDATE meta SET v = ? WHERE k = 'format'", [FORMAT])?;
            } else if versions.as_slice() != [FORMAT] {
                return Err(Error::Format("Unsupported store format"));
            }
            db.batch(
                "CREATE INDEX IF NOT EXISTS plans_files ON plans(bundle_hash) WHERE has_files = 1",
            )?;
            db.batch(LABEL_DEADLINES)?;
            if db
                .query("SELECT 1 FROM plans LIMIT 1", [], |_| Ok(()))?
                .is_empty()
            {
                db.batch(crate::schema::PLAN_HEADER_INDEX)?;
                db.execute(
                    "INSERT OR IGNORE INTO meta (k, v) VALUES ('projection_indexes', X'02')",
                    [],
                )?;
            }
            validate(db)
        })
    }

    fn configure_writer(db: &Database, path: &Path, managed: bool) -> Result<(Checkpointer, u64)> {
        let mode = db.query("PRAGMA journal_mode = WAL", [], |row| {
            row.get::<_, String>(0)
        })?;
        if mode.as_slice() != ["wal"] {
            return Err(Error::Format(
                "A file-backed SQLite database in WAL mode is required",
            ));
        }
        let page_size = page_size(db)?;
        db.run(|connection| {
            connection.pragma_update(None, "cache_spill", false)?;
            connection.pragma_update(None, "journal_size_limit", wal_bound_bytes(page_size))?;
            Ok(())
        })?;
        probe::watch_wal(&db.db);
        let checkpointer = Checkpointer::start(path, managed)?;
        Ok((checkpointer, page_size))
    }

    fn ensure_writable_connection(&mut self) -> Result<()> {
        if let Some(copied) = &self.copied {
            return copied.refuse_write("a transaction");
        }
        if self.lock.is_some() && self.checkpointer.is_none() {
            synced::prepare(&self.path)?;
            // SQLite shares the WAL index by inode. Release the lease before
            // the first pragma on the replacement attaches a writable index.
            let mut db = Box::new(Database::connect(
                &self.path,
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?);
            db.blob_work = self.db.blob_work.clone();
            db.keep_wal_on_close()?;
            db.include_work(self.db.take_work());
            self.db = db;
            // SQLite's data version belongs to one connection.
            self.unlogged = next_unlogged();
            self.db.configure()?;
            let (checkpointer, page_size) = Self::configure_writer(&self.db, &self.path, true)?;
            self.page_size = page_size;
            self.checkpointer = Some(checkpointer);
        }
        Ok(())
    }

    /// Returns the physical indexes whose visibility a writer must supply.
    pub fn indexes(&self, key: crate::schema::RelationKey) -> Result<Vec<crate::schema::Index>> {
        Ok(self
            .catalog
            .schema(key)?
            .indexes
            .keys()
            .map(|s| crate::schema::index_id(s))
            .collect())
    }

    /// Supplies the image with exactly the durable visibility and order keys.
    pub fn image_indexes(
        &self,
        key: RelationKey,
    ) -> Result<BTreeMap<Index, Vec<crate::image::OrderKey>>> {
        use crate::{
            image::{OrderColumn, OrderKey},
            schema::Column,
        };
        Ok(self
            .catalog
            .schema(key)?
            .indexes
            .iter()
            .map(|(id, access)| {
                (
                    index_id(id),
                    access
                        .keys
                        .iter()
                        .map(|&(column, descending)| OrderKey {
                            column: match column {
                                Column::Owner => OrderColumn::Owner,
                                Column::Field(id) => OrderColumn::Field(id),
                                Column::Id => OrderColumn::Id,
                                Column::Occurrence => OrderColumn::Occurrence,
                            },
                            descending,
                        })
                        .collect(),
                )
            })
            .collect())
    }

    /// Reads the installation descriptor before any schema or label writes.
    pub fn installation(&self, lineage: LineageId) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query(
                "SELECT v FROM meta WHERE k = ?",
                [installation_key(lineage)],
                |r| r.get(0),
            )?
            .pop())
    }

    /// Reads the durable head and SQLite's connection-local change counter,
    /// including commits from other processes.
    pub fn plan_cache_position(&self) -> Result<(u64, u64, i64)> {
        let head = self.writer_position(false)?;
        Ok((head.generation, head.batch, head.data))
    }

    /// Returns the fence and positions for resuming a sequencer. The write
    /// transaction verifies them again before it can apply a batch.
    pub(crate) fn sequencer_head(&self) -> Result<[u64; 4]> {
        let head = self.writer_position(true)?;
        let (writer, space) = head.fence.expect("requested the writer fence");
        Ok([writer, head.batch, head.generation, space])
    }

    fn writer_position(&self, fence: bool) -> Result<WriterPosition> {
        let changes = self.db.db.total_changes();
        let epoch = self.readers.combined.epoch();
        let committed = self.db.db.is_autocommit() && epoch.is_multiple_of(2);
        if committed
            && let Some(last) = self.db.writer_position.get()
            && (!fence || last.fence.is_some())
            && last.changes == changes
            && last.epoch == epoch
            && self.db.unchanged_since(last.data)?
        {
            return Ok(last);
        }
        // Only a sequencer needs the extra two counters. The plan lookup
        // that follows can use the generation and batch from that same read.
        let sql = if fence {
            "SELECT (SELECT v FROM meta WHERE k='generation'),
                    (SELECT v FROM meta WHERE k='batch'), data_version,
                    (SELECT v FROM meta WHERE k='writer_epoch'),
                    (SELECT v FROM meta WHERE k='space_position')
               FROM temp.pragma_data_version()"
        } else {
            "SELECT (SELECT v FROM meta WHERE k='generation'),
                    (SELECT v FROM meta WHERE k='batch'), data_version
               FROM temp.pragma_data_version()"
        };
        let mut positions = self.db.query(sql, [], |row| {
            Ok(WriterPosition {
                generation: counter(row, 0)?,
                batch: counter(row, 1)?,
                data: row.get(2)?,
                fence: if fence {
                    Some((counter(row, 3)?, counter(row, 4)?))
                } else {
                    None
                },
                changes,
                epoch,
            })
        })?;
        let position = positions
            .pop()
            .ok_or(Error::Format("Missing writer position"))?;
        if committed {
            self.db.writer_position.set(Some(position));
        }
        Ok(position)
    }

    /// Distinguishes connections and local transactions, including metadata
    /// writes that have no batch number. A transaction increments the epoch
    /// once when it begins and once when it ends.
    pub fn plan_cache_epoch(&self) -> (u64, u64) {
        (self.unlogged, self.readers.combined.epoch())
    }

    /// Shares immutable declarations across branch reads. Active versions,
    /// labels and overrides are resolved independently for each read.
    pub fn retained_declarations(&self) -> Result<Arc<RetainedDeclarations>> {
        // Both counters belong to this connection. Only cache committed
        // snapshots so a rollback cannot leave provisional declarations.
        let changes = self.db.db.total_changes();
        let version = self
            .db
            .query("PRAGMA data_version", [], |r| r.get::<_, i64>(0))?[0];
        let committed = self.db.db.is_autocommit();
        if committed
            && let Some(cache) = self.db.declarations.borrow().as_ref()
            && cache.version == version
            && cache.changes == changes
        {
            return Ok(cache.retained.clone());
        }
        let mut retained = RetainedDeclarations::default();
        visit_retained_plans(&self.db, |hash, plan| match plan {
            Ok(plan) => retained.plans.push(PlanDeclarations {
                hash,
                lineage: plan.header.lineage,
                relations: plan.relations,
                policies: plan.policies,
                links: linked_plans(&plan.sub_plans).collect(),
            }),
            Err(plan) => retained.undecoded.push(plan.lineage),
        })?;
        let retained = Arc::new(retained);
        if committed {
            self.db.declarations.replace(Some(DeclarationCache {
                version,
                changes,
                retained: retained.clone(),
            }));
        }
        Ok(retained)
    }

    /// Returns retained executables for adopting an installation without a descriptor.
    pub fn retained_plans(&self) -> Result<Vec<ExecutablePlan>> {
        let mut plans = Vec::new();
        visit_retained_plans(&self.db, |_, plan| plans.push(plan))?;
        plans
            .into_iter()
            .collect::<std::result::Result<_, _>>()
            .map_err(|plan| Error::Plan(plan.error))
    }

    /// Reads each installation descriptor in lineage order, marking the
    /// requested lineage without decoding historical executable revisions.
    pub fn installation_descriptors(&self, lineage: LineageId) -> Result<Vec<(bool, Vec<u8>)>> {
        self.db.query(
            "SELECT k=?,v FROM meta WHERE k GLOB 'installation/*' ORDER BY k",
            [installation_key(lineage)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// Names each retained plan and the lineage in its header, in the order of
    /// their hashes. This finds plans without reading them. A caller that
    /// decides something by a lineage needs another record of it, or the
    /// checked plan. A plan whose header this build cannot decode is left out.
    pub fn retained_lineages(&self) -> Result<Vec<(PlanHash, LineageId)>> {
        let mut lineages = Vec::new();
        for (hash, header) in self.db.query(PLAN_HEADERS, [], |row| {
            Ok((PlanHash(row.get(0)?), row.get::<_, Vec<u8>>(1)?))
        })? {
            match executable_lineage(&header) {
                Ok(lineage) => lineages.push((hash, lineage)),
                Err(_) => drop(self.retained_plan(hash)?),
            }
        }
        lineages.sort_unstable_by_key(|(hash, _)| *hash);
        Ok(lineages)
    }

    /// Returns the first of `plans` that this build can decode, or the first
    /// one if it can decode none. The bytes of each plan that this reads must
    /// match its hash.
    pub fn first_decodable(&self, plans: &[PlanHash]) -> Result<Option<PlanHash>> {
        for &hash in plans {
            if self.retained_plan(hash)?.is_ok() {
                return Ok(Some(hash));
            }
        }
        Ok(plans.first().copied())
    }

    fn retained_plan(&self, hash: PlanHash) -> Result<Retained> {
        let plans = self.db.query(
            "SELECT hash, executable FROM plans WHERE hash = ?",
            [hash.0],
            |row| Ok(retained_plan_row(row)),
        )?;
        let plan = plans.into_iter().next();
        Ok(plan.ok_or(Error::Format("Missing retained plan"))??.1)
    }

    /// Names the lineages that have an installation descriptor.
    pub fn installed_lineages(&self) -> Result<Vec<LineageId>> {
        let keys = self.db.query(
            "SELECT k FROM meta WHERE k GLOB 'installation/*' ORDER BY k",
            [],
            |row| row.get::<_, String>(0),
        )?;
        keys.iter()
            .map(|key| installed_lineage(key).ok_or(Error::Format("Invalid installation key")))
            .collect()
    }

    /// Checks the stored field shapes independently of plan-local type numbering.
    pub fn check_layout(&self, plan: &ExecutablePlan) -> Result<()> {
        self.check_layout_with_retired(plan, &[])
    }

    /// A release can leave retired tables in storage until maintenance.
    /// Every active relation still needs its exact layout.
    pub fn check_layout_with_retired(&self, plan: &ExecutablePlan, retired: &[u32]) -> Result<()> {
        let lineage = plan.header.lineage;
        let schemas = Schema::derive(plan).map_err(Error::Format)?;
        if self.catalog.schemas.keys().any(|key| {
            key.lineage == lineage
                && !schemas.contains_key(&key.relation)
                && !retired.contains(&key.relation.0)
        }) {
            return Err(Error::Format("Installed relation set differs"));
        }
        for (relation, mut schema) in schemas {
            let prior = self.catalog.schema(RelationKey { lineage, relation })?;
            schema.generation = prior.generation;
            schema.layout = prior.layout;
            if &schema != prior {
                return Err(Error::Format("Incompatible installed schema"));
            }
        }
        Ok(())
    }

    /// Saves a stable instance descriptor in the same space as its state.
    pub fn record_installation(&mut self, lineage: LineageId, descriptor: &[u8]) -> Result<()> {
        if let Some(existing) = self.installation(lineage)? {
            if existing != descriptor {
                return Err(Error::Format("Mismatched installation descriptor"));
            }
            return Ok(());
        }
        self.write(|writer| writer.insert_installation(lineage, descriptor))
    }

    /// Installs a plan. Existing keys retain their visibility classes.
    pub fn install_plan(&mut self, plan: &ExecutablePlan) -> Result<()> {
        self.install_plan_with_source(plan, None)
    }

    /// Installs a plan, computing visibility for changed indexes on existing rows.
    /// The callback runs inside the schema transaction.
    pub fn install_plan_with_visibility(
        &mut self,
        plan: &ExecutablePlan,
        mut visibility: impl FnMut(RelationKey, Index, &Row) -> Result<crate::LabelClassId>,
    ) -> Result<()> {
        self.install(&[SourcePlan::plain(plan)], None, Some(&mut visibility))
    }

    fn install(
        &mut self,
        plans: &[SourcePlan<'_>],
        source: Option<(&SourceBundleRecord, Option<&SourceFiles>)>,
        visibility: Option<&mut Visibility<'_>>,
    ) -> Result<()> {
        let source = source
            .map(|(record, files)| record.validate(plans, files))
            .transpose()?;
        self.write(|writer| {
            for item in plans {
                if writer.is_lineage_followed(item.plan.header.lineage.0)? {
                    return Err(Error::Format("Cannot save a followed lineage"));
                }
            }
            writer.install(&[], plans, source.as_ref(), None, &[], false, visibility)
        })
    }

    /// Explicit resets drain the same bounded batches as background cleanup.
    pub(crate) fn purge_retired_text(&mut self, index: crate::search::Index) -> Result<()> {
        let mut limit = 256;
        loop {
            match self.transact(|db, catalog| db.run(|c| index.purge(c, limit, &catalog.schemas))) {
                Err(Error::WalBudgetExceeded) if limit > 1 => limit /= 4,
                Ok(false) => continue,
                result => return result.map(|_| ()),
            }
        }
    }

    /// Advances incremental merges in independent, WAL-bounded transactions.
    pub fn merge_text_index(&mut self, index: crate::search::Index) -> Result<()> {
        if self
            .text_merges
            .pending
            .get(&index.id)
            .is_some_and(|(current, _)| *current != index)
        {
            return Ok(());
        }
        self.advance_text_merge(index, &mut TextPass::new(false))
    }

    // Save the rotation in the first committed maintenance step of a park.
    // Each lease gives a different site the full retry budget, even when
    // the previous lease ended on a rollback.
    fn text_transaction<T>(
        &mut self,
        pass: &mut TextPass,
        frames: i32,
        f: impl FnOnce(&Database, &Catalog) -> Result<T>,
    ) -> Result<T> {
        pass.remaining -= 1;
        let next = u64::from(self.text_merges.next).to_le_bytes();
        let result = self.transact_limited(frames, BULK_CHECKPOINT_PAGES, |db, catalog| {
            if pass.save_rotation {
                db.execute(
                    "INSERT OR REPLACE INTO meta(k,v) VALUES ('text_maintenance_next',?)",
                    [next],
                )?;
            }
            f(db, catalog)
        })?;
        pass.save_rotation = false;
        Ok(result)
    }

    fn advance_text_merge(
        &mut self,
        index: crate::search::Index,
        pass: &mut TextPass,
    ) -> Result<()> {
        let mut step = self
            .text_merges
            .pending
            .get(&index.id)
            .map_or(MergeStep::Pages(32), |&(_, step)| step);
        let mut progressed = false;
        while pass.remaining > 0 {
            let work = self.db.run(|db| index.maintenance(db))?;
            match work {
                TextMaintenance::Idle => {
                    self.text_merges.pending.remove(&index.id);
                    return Ok(());
                }
                TextMaintenance::Cleanup => {
                    // Standalone writers must keep erasing retired sites
                    // even when every later write skips the text index.
                    if self.text_merges.scheduled && matches!(pass.work, TextWork::Pressure) {
                        break;
                    }
                    let limit = match step {
                        MergeStep::Cleanup(limit) => limit,
                        _ => 64,
                    };
                    match self.text_transaction(pass, WAL_BATCH_FRAMES, |db, catalog| {
                        db.run(|c| index.purge(c, limit, &catalog.schemas))
                    }) {
                        Ok(true) => {
                            self.text_merges.pending.remove(&index.id);
                            return Ok(());
                        }
                        Ok(false) => {
                            step = MergeStep::Cleanup(limit);
                            break;
                        }
                        Err(Error::WalBudgetExceeded) if limit > 1 => {
                            step = MergeStep::Cleanup(limit / 4);
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
                TextMaintenance::Retire => step = MergeStep::Retire,
                TextMaintenance::Merge(count) => {
                    if !matches!(step, MergeStep::Retire)
                        && !pass.work.should_merge(count, progressed)
                    {
                        break;
                    }
                }
            }
            let (pages, frames) = match step {
                MergeStep::Retire => {
                    self.text_transaction(pass, WAL_BATCH_FRAMES, |db, _| {
                        unpublish_text_site(db, index.id, Unpublish::Retire)
                    })?;
                    step = MergeStep::Cleanup(64);
                    break;
                }
                MergeStep::Pages(pages) => (pages, WAL_BATCH_FRAMES),
                MergeStep::SingleTerm => (1, COMMIT_PAGES),
                MergeStep::Cleanup(_) => (1, WAL_BATCH_FRAMES),
            };
            match self.text_transaction(pass, frames, |db, _| db.run(|c| index.merge(c, pages))) {
                Ok(true) => {
                    progressed = true;
                    // Only ordinary success shows that a bigger step may
                    // fit. Consecutive large postings each need a fresh
                    // one-page probe before using the commit ceiling.
                    step = if frames == COMMIT_PAGES {
                        MergeStep::Pages(1)
                    } else {
                        MergeStep::Pages((pages * 8).min(TEXT_MERGE_PAGES))
                    };
                }
                Ok(false) => {
                    self.text_merges.pending.remove(&index.id);
                    return Ok(());
                }
                // FTS5 checks its target between terms. Only a failed
                // one-page step earns a retry under the commit ceiling.
                Err(Error::WalBudgetExceeded) => {
                    step = if frames == COMMIT_PAGES {
                        MergeStep::Retire
                    } else if pages == 1 {
                        MergeStep::SingleTerm
                    } else if pages == TEXT_MERGE_PAGES {
                        // An established merge can encounter a long posting
                        // on a higher level. Probe the minimum directly.
                        MergeStep::Pages(1)
                    } else {
                        MergeStep::Pages((pages / 4).max(1))
                    };
                }
                Err(error) => return Err(error),
            }
        }
        self.text_merges.pending.insert(index.id, (index, step));
        Ok(())
    }

    fn merge_pending_text_indexes(&mut self, parking: bool) -> Result<()> {
        let mut pass = TextPass::new(parking && self.text_merges.pending.len() > 1);
        pass.work = TextWork::Drain;
        // Each cleanup chunk yields to other sites. Use the rest of
        // the park or retention budget once they have all had a turn.
        while pass.remaining > 0 && self.text_maintenance_pending() {
            self.run_text_pass(&mut pass)?;
        }
        Ok(())
    }

    /// The host schedules maintenance after releasing each writer turn.
    pub fn schedule_text_maintenance(&mut self) {
        self.text_merges.scheduled = true;
        self.text_merges.foreground = TextWork::Pressure;
    }

    /// Whether a writer turn can advance index maintenance.
    pub fn text_maintenance_pending(&self) -> bool {
        !self.text_merges.pending.is_empty()
    }

    /// Yields the writer to queued requests after each maintenance attempt.
    pub fn maintain_text_indexes(&mut self) -> Result<()> {
        self.run_text_pass(&mut TextPass {
            remaining: 1,
            ..TextPass::new(false)
        })
    }

    fn run_text_pass(&mut self, pass: &mut TextPass) -> Result<()> {
        // Visit each site at most once. A deferred site stays queued
        // even when it falls below the foreground threshold.
        for _ in 0..self.text_merges.pending.len() {
            if pass.remaining == 0 {
                break;
            }
            let pending = &self.text_merges.pending;
            let Some((&id, &(index, _))) = pending
                .range(self.text_merges.next..)
                .next()
                .or_else(|| pending.first_key_value())
            else {
                break;
            };
            self.text_merges.next = id.wrapping_add(1);
            self.advance_text_merge(index, pass)?;
        }
        Ok(())
    }

    /// Commits a batch of relation writes atomically.
    pub fn write<T>(&mut self, write: impl FnOnce(&Writer<'_>) -> Result<T>) -> Result<T> {
        self.write_bounded(WAL_BATCH_FRAMES, write)
    }

    /// Applies the sequencer's frame ceiling to a batch, its history trim, or a
    /// request or response of the outbox, which can be as large as a batch.
    pub(crate) fn write_batch<T>(
        &mut self,
        write: impl FnOnce(&Writer<'_>) -> Result<T>,
    ) -> Result<T> {
        self.write_bounded(COMMIT_PAGES, write)
    }

    fn write_bounded<T>(
        &mut self,
        frames: i32,
        write: impl FnOnce(&Writer<'_>) -> Result<T>,
    ) -> Result<T> {
        // A host with a maintenance queue yields ordinary merges to it.
        // Standalone importers supply their own progress between batches.
        if self.text_maintenance_pending() {
            let mut pass = TextPass {
                work: std::mem::take(&mut self.text_merges.foreground),
                ..TextPass::new(false)
            };
            self.run_text_pass(&mut pass)?;
            if pass.remaining == 0 && !self.text_merges.scheduled {
                self.text_merges.foreground = TextWork::Rotate;
            }
        }
        let reference_publisher = self.reference_publisher.clone();
        let members = self.members.clone();
        let mut publication = None;
        let unlogged = Cell::new(false);
        let result = self.transact_bounded(frames, |db, catalog| {
            let writer = Writer {
                db,
                catalog,
                installed: RefCell::default(),
                text_appends: RefCell::default(),
                posting_budget: Cell::new(None),
                text_merges: RefCell::default(),
                text_work: Cell::default(),
                text_resets: RefCell::default(),
                committing_batch: Cell::new(None),
                changed_relations: RefCell::default(),
                unlogged: &unlogged,
                space_changes: RefCell::default(),
                membership: RefCell::default(),
                failed: Cell::new(false),
                release: Cell::new(None),
                reference_publisher: reference_publisher.as_deref(),
                enqueued_internal: RefCell::new(BTreeSet::new()),
            };
            let value = write(&writer)?;
            writer.finish_text_appends()?;
            if writer.failed.get() {
                return Err(Error::WritePoisoned);
            }
            let changes = writer.membership.into_inner();
            if !changes.is_empty() {
                publication = Some(members.stage(changes)?);
            }
            Ok((
                value,
                writer.installed.into_inner(),
                writer.text_merges.into_inner(),
                writer.text_resets.into_inner(),
                writer.text_work.get(),
            ))
        });
        if let Some(publication) = publication {
            publication.finish(&result);
        }
        // An error can follow the commit, so a failed transaction counts too.
        if unlogged.get() {
            self.unlogged = next_unlogged();
        }
        if let Err(Error::MissingContribution(key)) = &result {
            self.rebuild_aggregate(*key)?;
        }
        let (value, installed, merges, resets, work) = result?;
        if !self.text_merges.scheduled && !matches!(work, TextWork::Pressure) {
            self.text_merges.foreground = work;
        }
        // A rebuild invalidates even a same-shape retry. A retirement
        // replaces it with cleanup only once the marker has committed.
        for (id, retired) in resets {
            self.text_merges.pending.remove(&id);
            if let Some(index) = retired {
                self.text_merges
                    .pending
                    .insert(id, (index, MergeStep::Cleanup(64)));
            }
        }
        for (id, index) in merges {
            let entry = self
                .text_merges
                .pending
                .entry(id)
                .or_insert((index, MergeStep::Pages(32)));
            if entry.0 != index {
                *entry = (index, MergeStep::Pages(32));
            }
        }
        if let Some(catalog) = installed {
            self.catalog = catalog;
        }
        Ok(value)
    }

    /// A number that moves with each transaction that changes rows outside the
    /// batch log. A reader that follows the log misses those changes, so it
    /// reads the rows again when the number differs. Two openings of a store
    /// in one process never give the same number.
    pub fn unlogged_row_writes(&self) -> u64 {
        self.unlogged
    }

    /// Records a baseline before loading a dictionary on a separate reader.
    pub(crate) fn writer_mark(&self) -> Result<Option<WriterMark>> {
        if self.projection {
            return Ok(None);
        }
        Ok(Some(WriterMark(self.db.writer_mark()?)))
    }

    /// Identifies this open writer across a handoff to another thread.
    pub fn same_writer(&self) -> impl FnOnce(&Self) -> bool + use<> {
        let readers = Arc::downgrade(&self.readers);
        move |store| readers.ptr_eq(&Arc::downgrade(&store.readers))
    }

    /// Detects intervening writes, including changes outside the sequencer,
    /// without opening a snapshot behind the maintenance barrier.
    pub fn unchanged(&self) -> impl FnOnce(&Self) -> bool + use<> {
        let same_writer = self.same_writer();
        let epoch = self.readers.combined.epoch();
        move |store| same_writer(store) && store.readers.combined.epoch() == epoch
    }

    /// Runs a fresh read transaction on a connection local to this store.
    /// A nested read opens its own snapshot. Only one idle connection survives.
    pub fn read<T>(&self, query: impl FnOnce(&Snapshot<'_>) -> Result<T>) -> Result<T> {
        Ok(self.read_counted(query)?.0)
    }

    /// Includes the snapshot in this store's request counters.
    pub fn read_accounted<T>(&self, query: impl FnOnce(&Snapshot<'_>) -> Result<T>) -> Result<T> {
        let (value, work) = self.read_counted(query)?;
        self.add_work(work);
        Ok(value)
    }

    /// A projection reader holds the catalog of the writer that dispatched
    /// it. While the writer waits for its readers, it cannot install a new
    /// catalog. Keep the read gate, transaction and work accounting.
    pub fn read_projection<T>(&self, query: impl FnOnce(&Snapshot<'_>) -> Result<T>) -> Result<T> {
        if !self.projection {
            return self.read_accounted(query);
        }
        unwanted::check()?;
        let _request = self.readers.enter(false)?;
        let (value, work) = self.read_request(ReadConnection::Lease, query)?;
        self.add_work(work);
        Ok(value)
    }

    /// Measures the complete snapshot, including opening a cold connection,
    /// validating its catalog and releasing its mapping.
    pub fn read_counted<T>(
        &self,
        query: impl FnOnce(&Snapshot<'_>) -> Result<T>,
    ) -> Result<(T, Work)> {
        if let Some(copied) = &self.copied {
            // One connection serves nested reads too, since all of them have
            // the position of the copy.
            return copied.read_counted(self, query);
        }
        self.with_reader(|reader| reader.read(query))
    }

    pub(crate) fn with_reader<T>(
        &self,
        query: impl FnOnce(&mut Reader) -> Result<T>,
    ) -> Result<(T, Work)> {
        let mut reader = match self.idle_reader.take() {
            Some(reader) => reader,
            None => Box::new(self.reader()?),
        };
        let value = query(&mut reader)?;
        // A vector scan can enable mapping on this connection. Release the
        // mapping after the snapshot closes, before caching the reader.
        if self.lock.is_some() {
            reader.db.run(|db| {
                db.pragma_update(None, "mmap_size", 0)?;
                Ok(())
            })?;
        }
        let work = reader.take_work();
        self.idle_reader.replace(Some(reader));
        Ok((value, work))
    }

    /// Opens a separate read-only connection to the same space.
    pub fn reader(&self) -> Result<Reader> {
        if let Some(reader) = self.copied_reader() {
            return reader;
        }
        // Establish the writer's baseline before a reader can cache an
        // order or a label prefix that survives a local commit.
        if self.checkpointer.is_some() {
            self.db.writer_mark()?;
        }
        let mut reader = Reader::open(
            &self.path,
            self.readers.clone(),
            self.lock.is_none() && !self.projection,
        )?;
        reader.db.let_reads_end();
        reader.db.blob_work = self.db.blob_work.clone();
        Ok(reader)
    }

    /// Opens a read-only connection for a bulk load at a durable position.
    pub fn relation_reader(&self) -> Result<Reader> {
        let reader = self.reader()?;
        if self.copied.is_some() {
            return Ok(reader);
        }
        reader.db.run(|db| {
            db.pragma_update(None, "mmap_size", 256 * 1024 * 1024)?;
            Ok(())
        })?;
        Ok(reader)
    }

    /// Returns and resets work from the writer and its image blob reader.
    pub fn take_work(&self) -> Work {
        self.db.take_with_blobs()
    }

    /// Attributes work from an auxiliary read connection to this store.
    pub fn add_work(&self, work: Work) {
        self.db.add_work(work);
    }

    /// Returns observed work from the dedicated checkpoint connection and resets its counters.
    pub fn take_checkpoint_work(&self) -> Result<Work> {
        self.checkpointer
            .as_ref()
            .map_or(Ok(Work::default()), Checkpointer::take_work)
    }

    /// Returns the current allocated WAL file length.
    pub fn wal_bytes(&self) -> Result<u64> {
        if self.lock.is_none() {
            return Ok(0);
        }
        match std::fs::metadata(lock::sidecar(&self.path, "-wal")) {
            Ok(metadata) => Ok(metadata.len()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(error) => Err(error.into()),
        }
    }

    /// Counts writer batches rolled back for exceeding the WAL budget since
    /// this store opened, including maintenance steps retried at a smaller size.
    pub fn wal_budget_rollbacks(&self) -> u64 {
        self.wal_budget_rollbacks
    }

    /// Returns the size in bytes that this store's WAL never passes.
    pub fn wal_bound_bytes(&self) -> u64 {
        wal_bound_bytes(self.page_size)
    }

    /// Parks the space after checkpointing its WAL. All readers must be dropped first.
    pub fn park(mut self) -> Result<()> {
        self.require_closed_readers()?;
        self.merge_pending_text_indexes(true)?;
        self.truncate_wal()
    }

    fn truncate_wal(&self) -> Result<()> {
        if self.lock.is_none() {
            return Ok(());
        }
        self.checkpointer()?.truncate()
    }

    /// Fails if a copy of the log has failed since the store opened (STORE-93).
    fn check_copies(&self) -> Result<()> {
        self.checkpointer
            .as_ref()
            .map_or(Ok(()), Checkpointer::check)
    }

    fn checkpointer(&self) -> Result<&Checkpointer> {
        self.checkpointer.as_ref().ok_or(Error::CheckpointClosed)
    }

    /// Even a lease with no writes may have recovered an uncheckpointed WAL.
    pub(crate) fn park_lease(&mut self) -> Result<()> {
        self.ensure_writable_connection()?;
        self.merge_pending_text_indexes(true)?;
        self.checkpoint_for_park()
    }

    /// Checkpoints and releases the writer only after the directory is updated.
    pub(crate) fn checkpoint_for_park(&self) -> Result<()> {
        self.require_closed_readers()?;
        #[cfg(all(test, unix))]
        crate::park::fault::crash("before park checkpoint");
        self.checkpointer()?.restart()?;
        // RESTART leaves every frame for wake to validate until the next
        // write. Clearing the install marker starts a fresh cycle containing
        // only metadata, so no source pages remain in the parked WAL.
        if !self
            .db
            .query(
                "SELECT 1 FROM meta WHERE k='plans_pending_checkpoint'",
                [],
                |_| Ok(()),
            )?
            .is_empty()
        {
            transaction(&self.db, self.page_size, |db| {
                db.execute("DELETE FROM meta WHERE k='plans_pending_checkpoint'", [])?;
                Ok(())
            })?;
            self.checkpointer()?.restart()?;
        }
        #[cfg(all(test, unix))]
        crate::park::fault::crash("after park checkpoint");
        Ok(())
    }

    /// Uses the lease's read-only connection and its validated catalog.
    pub(crate) fn read_request<T>(
        &self,
        read: ReadConnection,
        query: impl FnOnce(&Snapshot<'_>) -> Result<T>,
    ) -> Result<(T, Work)> {
        if matches!(read, ReadConnection::Independent)
            || !self.db.db.is_readonly(rusqlite::DatabaseName::Main)?
            || !self.db.db.is_autocommit()
        {
            let mut reader = self.reader()?;
            let value = reader.read(query)?;
            return Ok((value, reader.take_work()));
        }
        self.db.request_work(|| {
            let tx = Transaction::new_unchecked(&self.db.db, TransactionBehavior::Deferred)?;
            let result = query(&Snapshot {
                combined: None,
                observe: None,
                db: &self.db,
                catalog: &self.catalog,
            });
            tx.rollback()?;
            result
        })
    }

    /// Copies committed frames before an idle writer starts a new WAL cycle.
    pub fn backfill_wal(&mut self) -> Result<()> {
        self.ensure_writable_connection()?;
        // Restore the backfill mark after SQLite rebuilds its WAL index.
        // A parked snapshot can keep reading older frames across the epoch.
        self.checkpointer()?.backfill()
    }

    pub(crate) fn finish_wake_accounting(&self) -> Result<()> {
        self.db.include_work(self.take_checkpoint_work()?);
        Ok(())
    }

    pub(crate) fn db(&self) -> ReadOnlyDb<'_> {
        self.db.read_only()
    }

    /// Returns the canonical path protected by the space's writer lock.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn require_closed_readers(&self) -> Result<()> {
        self.idle_reader.take();
        self.idle_projections.take();
        // Only the store and each live reader own references. A reader drops
        // its connection before releasing its reference.
        if Arc::strong_count(&self.readers) != 1 {
            return Err(Error::ReadersOpen);
        }
        Ok(())
    }

    fn wal_needs_drain(&self) -> Result<bool> {
        Ok(self.wal_bytes()? >= wal_high_water_bytes(self.page_size, BACKPRESSURE_PAGES))
    }

    /// Whether a large commit should wait until the log is copied into the
    /// database file. Smaller commits still have room in the log.
    pub fn log_is_full(&self) -> Result<bool> {
        let full = wal_high_water_bytes(self.page_size, COMMIT_PAGES as u32);
        Ok(self.checkpointer.is_some() && self.wal_bytes()? >= full)
    }

    /// Whether the log is being copied on another connection.
    pub fn is_copying_log(&self) -> bool {
        self.checkpointer
            .as_ref()
            .is_some_and(Checkpointer::is_running)
    }

    /// Copies the log into the database file on another connection, while
    /// reads and commits go on. When that has ended, calls `copied` with whether
    /// almost nothing is left to copy. If a copy is already running, waits for
    /// that one, which can leave out the last commits, and says `false`.
    /// `copied` is dropped if the copy panics.
    pub fn copy_log(&self, copied: impl FnOnce(bool) + Send + 'static) -> Result<()> {
        self.checkpointer()?.passive_then(copied);
        Ok(())
    }

    /// Copies the rest of the log and empties it. New reads wait meanwhile. Fails
    /// with [`Error::CheckpointBusy`] if one that is running goes on.
    pub fn reset_wal(&self) -> Result<()> {
        let _pause = self.readers.pause_briefly()?;
        self.checkpointer()?.truncate_at_once()
    }

    /// Holds `waiting` until the last current interruptible read ends or
    /// the waiter cancels. Returns whether any such read is running.
    /// The predicate runs under the read gate and must never block.
    pub fn after_long_reads(&self, waiting: impl Fn() -> bool + Send + Sync + 'static) -> bool {
        self.readers.after_long_reads(Arc::new(waiting))
    }

    /// Whether a read keeps the log from being emptied at this moment.
    pub fn is_read(&self) -> bool {
        self.readers.is_read()
    }

    /// Empties a log that is above high water. A transaction of `frames` that has
    /// room in it does not wait for that.
    fn make_room(&self, frames: i32) -> Result<()> {
        let length = self.wal_bytes()?;
        if length >= self.wal_length(WAL_PAGE_BOUND as u32 - frames as u32) {
            let _pause = self.readers.pause()?;
            return self.checkpointer()?.truncate();
        }
        if self.is_copying_log() {
            return Ok(());
        }
        let Some(_pause) = self.readers.pause_if_idle() else {
            return Ok(());
        };
        match self.checkpointer()?.truncate_at_once() {
            Err(Error::CheckpointBusy) => Ok(()),
            result => result,
        }
    }

    fn wal_length(&self, pages: u32) -> u64 {
        wal_high_water_bytes(self.page_size, pages)
    }

    /// Keeps passive copies of the log from starting until the result drops.
    #[cfg(feature = "test-support")]
    pub fn hold_log_copies_for_test(&self) -> Result<checkpoint::HeldCheckpoints> {
        Ok(self.checkpointer()?.hold())
    }

    /// Commits bulk transactions until the WAL has at least `pages`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fill_wal_for_test(&mut self, pages: u32) -> Result<()> {
        let full = self.wal_length(pages);
        // A snapshot keeps the WAL from restarting between the transactions.
        // SQLite writes no page whose content stays the same.
        self.reader()?.read(|snapshot| {
            snapshot
                .db
                .query("SELECT count(*) FROM meta", [], |_| Ok(()))?;
            while self.wal_bytes()? < full {
                // A large transaction would pass `full`, or has no room.
                let left = full - self.wal_bytes()?;
                let large = left >= self.wal_length(COMMIT_PAGES as u32)
                    && self.wal_bytes()? < self.wal_length(HIGH_WATER_PAGES);
                let frames = if large {
                    COMMIT_PAGES
                } else {
                    WAL_BATCH_FRAMES
                };
                let bytes = self.page_size * frames as u64 * 3 / 4;
                // Each size has its own row, because replacing the pages of a
                // large one costs more frames than a small transaction has.
                let key = format!("test/wal/{frames}");
                self.transact_bounded(frames, |db, _| {
                    db.execute(
                        "INSERT OR REPLACE INTO meta VALUES (?, randomblob(?))",
                        params![key, bytes],
                    )
                })?;
            }
            Ok(())
        })
    }

    fn transact<T>(&mut self, f: impl FnOnce(&Database, &Catalog) -> Result<T>) -> Result<T> {
        self.transact_bounded(WAL_BATCH_FRAMES, f)
    }

    fn transact_bounded<T>(
        &mut self,
        frames: i32,
        f: impl FnOnce(&Database, &Catalog) -> Result<T>,
    ) -> Result<T> {
        let checkpoint = if frames == COMMIT_PAGES {
            BULK_CHECKPOINT_PAGES
        } else {
            CHECKPOINT_PAGES
        };
        self.transact_limited(frames, checkpoint, f)
    }

    /// Asks for a passive checkpoint if the transaction leaves `checkpoint`
    /// frames or more.
    fn transact_limited<T>(
        &mut self,
        frames: i32,
        checkpoint: u32,
        f: impl FnOnce(&Database, &Catalog) -> Result<T>,
    ) -> Result<T> {
        self.ensure_writable_connection()?;
        self.check_copies()?;
        let length = self.wal_bytes()?;
        if length >= self.wal_length(END_READS_PAGES) {
            self.readers.end_long_reads();
        }
        if length >= self.wal_length(HIGH_WATER_PAGES) {
            self.make_room(frames)?;
        }
        probe::take_wal_frames();
        let combined = &self.readers.combined;
        combined.begin(&self.db);
        let result = bounded_transaction(&self.db, self.page_size, frames, |db| {
            combined.check_external(db)?;
            f(db, &self.catalog)
        });
        combined.finish(&self.db);
        if matches!(result, Err(Error::WalBudgetExceeded)) {
            self.wal_budget_rollbacks += 1;
        }
        if probe::take_wal_frames() >= checkpoint {
            self.checkpointer
                .as_ref()
                .expect("writer connection")
                .passive();
        }
        result
    }
}

/// A query-only connection for a parallel projection. The borrow keeps the
/// writer and its space lock alive until every recipient has finished.
pub struct ProjectionReader<'a> {
    store: Store,
    owner: std::marker::PhantomData<&'a ()>,
}

impl ProjectionReader<'_> {
    pub fn store(&self) -> &Store {
        &self.store
    }
}

impl Store {
    /// Shares the live membership relation and maintenance gate. Private
    /// in-memory spaces use the writer's existing reader.
    pub fn projection_reader(&self) -> Result<ProjectionReader<'_>> {
        if self.lock.is_none() {
            return Err(Error::Format("Projection requires a file-backed space"));
        }
        if let Some(mut store) = self.idle_projections.borrow_mut().pop() {
            store.catalog.clone_from(&self.catalog);
            store.retry_limits.clone_from(&self.retry_limits);
            return Ok(ProjectionReader {
                owner: std::marker::PhantomData,
                store,
            });
        }
        let mut db = Database::open(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.blob_work = self.db.blob_work.clone();
        Ok(ProjectionReader {
            owner: std::marker::PhantomData,
            store: Self {
                members: self.members.clone(),
                db: Box::new(db),
                checkpointer: None,
                catalog: self.catalog.clone(),
                path: self.path.clone(),
                page_size: self.page_size,
                readers: self.readers.clone(),
                // Open both connections before dispatch so reader exhaustion
                // can fall back to the space thread.
                idle_reader: RefCell::new(Some(Box::new(self.reader()?))),
                idle_projections: RefCell::default(),
                retry_limits: self.retry_limits.clone(),
                release_jobs: Default::default(),
                text_merges: TextMerges::default(),
                wal_budget_rollbacks: 0,
                unlogged: next_unlogged(),
                reference_publisher: None,
                lock: None,
                projection: true,
                copied: None,
            },
        })
    }

    /// Accounts for the completed projection and parks its connections.
    /// Each read opens a new snapshot, even on a reused connection.
    pub fn finish_projection(&self, reader: ProjectionReader<'_>) {
        let store = reader.store;
        assert!(Arc::ptr_eq(&self.readers, &store.readers));
        self.add_work(store.take_work());
        if store.idle_reader.borrow().is_some() {
            self.idle_projections.borrow_mut().push(store);
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // The writer owns the membership fence and read gate.
        if self.projection {
            return;
        }
        self.members.close();
        self.idle_reader.take();
        self.idle_projections.take();
        self.readers.close();
        #[cfg(feature = "test-support")]
        TEST_GATES.lock().unwrap().remove(&self.path);
    }
}

/// Whether the writer has a table of published text indexes.
fn has_text_sites(db: &Database) -> Result<bool> {
    // SQLite looks up the name directly for `table_info`. Keep it first
    // with `CROSS JOIN` so a space without text indexes skips the schema
    // scan. A view can have columns too, so check the object type.
    Ok(!db
        .query(
            "SELECT 1 FROM temp.pragma_table_info('text_sites', 'main') AS c
             CROSS JOIN main.sqlite_schema AS s
             WHERE c.cid=0 AND s.name='text_sites' AND s.type='table' LIMIT 1",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

fn has_search_formats(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='search_formats'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

pub(crate) fn register_root_text_site(db: &Database, id: u32) -> Result<()> {
    db.batch("CREATE TABLE IF NOT EXISTS root_text_sites (idx INTEGER PRIMARY KEY)")?;
    db.execute("INSERT OR IGNORE INTO root_text_sites VALUES (?)", [id])?;
    Ok(())
}

// Both states drain postings. Only an explicit reset permits the next
// installation to reuse the ordinal without a separate retirement reset.
enum Unpublish {
    Reset = -2,
    Retire = -1,
}

fn unpublish_text_site(db: &Database, id: u32, reason: Unpublish) -> Result<()> {
    if has_text_sites(db)? {
        db.execute("DELETE FROM text_sites WHERE idx=?", [id])?;
    }
    if has_search_formats(db)? {
        db.execute(
            "UPDATE search_formats SET ready=? WHERE idx=?",
            params![reason as i32, id],
        )?;
    }
    Ok(())
}

fn page_size(db: &Database) -> Result<u64> {
    let sizes = db.query("PRAGMA page_size", [], |row| row.get(0))?;
    let [size] = sizes.as_slice() else {
        return Err(Error::Format("Missing SQLite page size"));
    };
    Ok(*size)
}

fn wal_bound_bytes(page_size: u64) -> u64 {
    WAL_HEADER + WAL_PAGE_BOUND * (page_size + WAL_FRAME_HEADER)
}

fn wal_high_water_bytes(page_size: u64, pages: u32) -> u64 {
    WAL_HEADER + u64::from(pages) * (page_size + WAL_FRAME_HEADER)
}

/// Whether a writer can use the store without a migration. A read lease can be
/// promoted to a writer, so it has the same condition.
fn writable_metadata(db: &Database) -> Result<bool> {
    let indexes = db.query(
        "SELECT count(*) FROM sqlite_schema
         WHERE type='index' AND name IN ('waiting_batch','blobs_unheld')",
        [],
        |row| row.get::<_, i32>(0),
    )?;
    Ok(indexes == [2] && current_metadata(db, false)? && plan_headers_ready(db)?)
}

/// Whether the store has built its header index or recorded that it cannot fit.
fn plan_headers_ready(db: &Database) -> Result<bool> {
    let ready = db.query(
        "SELECT 1 FROM sqlite_schema WHERE type='index' AND name='plans_header'
         UNION ALL SELECT 1 FROM meta WHERE k='plans_header_too_large'",
        [],
        |_| Ok(()),
    )?;
    Ok(!ready.is_empty())
}

/// A writer can add a partial index while leaving the marker intact.
fn projection_indexes_ready(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM meta WHERE k='projection_indexes' AND v=X'02'
             AND NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE type='index' AND sql LIKE '%WHERE part=0%')",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

/// Legacy sparse heads can write a verified position during validation.
/// A parked snapshot can read older formats that require no writes.
/// Promotion checks every format under the writer lock.
fn current_metadata(db: &Database, parked_read: bool) -> Result<bool> {
    if db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='meta'",
            [],
            |_| Ok(()),
        )?
        .is_empty()
    {
        return Ok(false);
    }
    let ready = db.query(
        "SELECT v FROM meta WHERE k='format'
         AND coalesce((SELECT v IS X'01' FROM meta WHERE k='wide_blob_counts'), ?1)
         AND EXISTS (SELECT 1 FROM meta WHERE k='store_instance_id')
         AND EXISTS (SELECT 1 FROM meta WHERE k='projection_indexes'
                     AND (v=X'02' OR (?1 AND v=X'01')))
         AND NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='narrow_invitations')
         AND EXISTS (SELECT 1 FROM sqlite_schema WHERE name='invitations'
                     AND (?1 OR sql NOT LIKE '%role IN (1,2)%'))
         AND EXISTS (SELECT 1 FROM pragma_table_info('invitations') WHERE name='space_name')
         AND (SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name IN
              ('sender_rows','file_refs','event_provenance','publications','release_statements',
               'follows','standing_follows','upgrade_records','follow_log'))=9",
        [parked_read],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    Ok(ready.as_slice() == [FORMAT]
        && (parked_read || projection_indexes_ready(db)?)
        && db.query("PRAGMA auto_vacuum", [], |row| row.get::<_, i32>(0))? == [2]
        && crate::log::meta(db, "batch")? == crate::log::meta(db, "complete_log_positions")?)
}

fn migrate_deadline_positions(db: &Database) -> Result<()> {
    let tables = db.query(
        "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'label_deadlines'",
        [],
        |_| Ok(()),
    )?;
    if tables.is_empty() {
        return Ok(());
    }
    db.batch("ALTER TABLE label_deadlines RENAME TO legacy_label_deadlines")?;
    db.batch(LABEL_DEADLINES)?;
    // Position -1 preserves a binding shared by its class until the row is rewritten.
    db.batch(
        "INSERT INTO label_deadlines (lineage, relation, row_id, class, position, binding)
         SELECT lineage, relation, row_id, class, -1, binding FROM legacy_label_deadlines;
         DROP TABLE legacy_label_deadlines;",
    )
}

/// A batch in progress. A failed row operation aborts the batch even if handled.
pub struct Writer<'a> {
    db: &'a Database,
    catalog: &'a Catalog,
    // A schema change becomes visible only after its transaction commits.
    installed: RefCell<Option<Catalog>>,
    text_resets: RefCell<BTreeMap<u32, Option<crate::search::Index>>>,
    text_work: Cell<TextWork>,
    text_merges: RefCell<BTreeMap<u32, crate::search::Index>>,
    pub(crate) text_appends: RefCell<Option<BTreeMap<u32, crate::search::Index>>>,
    /// Bytes left for projections across all search sites of a batch (SEARCH-16).
    pub(crate) posting_budget: Cell<Option<usize>>,
    pub(crate) committing_batch: Cell<Option<u64>>,
    /// Relations whose rows changed during an administrative write.
    pub(crate) changed_relations: RefCell<Option<BTreeSet<RelationKey>>>,
    /// Whether this transaction changed rows without a batch record.
    unlogged: &'a Cell<bool>,
    pub(crate) space_changes: RefCell<Option<crate::space::replay::Changes>>,
    pub(crate) membership: RefCell<Vec<crate::members::Change>>,
    failed: Cell<bool>,
    pub(crate) release: Cell<Option<[u8; 32]>>,
    pub(crate) reference_publisher: Option<&'a crate::space::follow::ReferencePublisher>,

    /// Internal events inserted by this transaction and eligible in a later batch.
    pub(crate) enqueued_internal: RefCell<BTreeSet<u64>>,
}

/// A created pattern that a save upgrades together with the installed one.
struct CreatedInstall<'a> {
    plan: &'a ExecutablePlan,
    /// The plans that its instances leave.
    from: &'a [PlanHash],
    migration: Option<&'a ReleaseMigration>,
}

type Visibility<'a> = dyn FnMut(RelationKey, Index, &Row) -> Result<crate::LabelClassId> + 'a;

impl Writer<'_> {
    /// Keeps a generation's executable addressable by its peers without
    /// installing the generation's physical layout in this store.
    pub fn retain_executable(&self, plan: &ExecutablePlan) -> Result<PlanHash> {
        self.write_op(|db| Catalog::retain(db, plan))
    }

    /// Resolves the predecessor of an immediate apply inside the cutover batch.
    pub fn retained_plan(&self, hash: PlanHash) -> Result<Option<ExecutablePlan>> {
        self.write_op(|db| {
            let bytes = db
                .query(
                    "SELECT executable FROM plans WHERE hash=?",
                    [hash.0],
                    |row| row.get::<_, Vec<u8>>(0),
                )?
                .pop();
            bytes.map(|b| decode_retained_plan(hash, &b)).transpose()
        })
    }

    /// Adds storage for a verified linked plan on first instantiation. A linked
    /// declaration cannot migrate an existing relation or become the lineage root.
    /// One batch can add several.
    pub fn install_child(&self, plan: &ExecutablePlan) -> Result<()> {
        if self.space_changes.borrow().is_some() {
            let bytes = commonfabric_core_ir::plan::encode_executable(plan)?;
            self.record_space_change(|| crate::space::replay::Mutation::Child(bytes));
        }
        self.write_op(|db| {
            let earlier = self.installed.take();
            let before = earlier.as_ref().unwrap_or(self.catalog);
            let mut catalog = before.clone();
            catalog.install(db, plan, false, &mut |_, _, _| {
                Err(Error::Format("Child layout migration"))
            })?;
            if before
                .schemas
                .iter()
                .any(|(k, s)| catalog.schemas.get(k) != Some(s))
            {
                return Err(Error::Format("Incompatible child layout"));
            }
            self.installed.replace(Some(catalog));
            Ok(())
        })
    }

    /// Couples a fresh installation descriptor to the creating transaction.
    pub fn insert_installation(&self, lineage: LineageId, descriptor: &[u8]) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Installation(lineage.0, descriptor.to_vec())
        });
        self.write_op(|db| {
            db.execute(
                "INSERT INTO meta VALUES (?, ?)",
                params![installation_key(lineage), descriptor],
            )?;
            Ok(())
        })
    }

    /// Only a signed upgrade in the space transaction can install under a follow.
    pub(crate) fn install_release_schema(
        &self,
        plan: &ExecutablePlan,
        migration: Option<&ReleaseMigration>,
    ) -> Result<()> {
        self.install(
            &[],
            &[SourcePlan::plain(plan)],
            None,
            migration,
            &[],
            false,
            None,
        )?;
        self.advance_instances(plan, executable_hash(plan)?, &[])
    }

    /// Changes the stored tables to the layout of a plan. The class dictionary
    /// and a new index are published by the same transaction, including on
    /// source-event replay.
    fn install_layout(
        &self,
        db: &Database,
        catalog: &mut Catalog,
        plan: &ExecutablePlan,
        retirement: bool,
        mut visibility: Option<&mut Visibility<'_>>,
    ) -> Result<PlanHash> {
        let invalid = |_| Error::Format("Invalid index visibility label");
        let labels = OnceCell::new();
        let mut tx = None;
        catalog.install(db, plan, retirement, &mut |key, index, row| {
            if let Some(custom) = visibility.as_mut() {
                return custom(key, index, row);
            }
            let def = &plan.relations[&key.relation];
            let public = commonfabric_core_kernel::FactoredLabel::default();
            if row
                .index_label(def, index, |id| (id == 0).then_some(&public))
                .is_some()
            {
                return Ok(0);
            }
            let base = labels.get_or_init(|| crate::labels::LabelStore::load_db(&db.read_only()));
            let base = base
                .as_ref()
                .map_err(|_| Error::Format("Cannot load label dictionary"))?;
            let shape = row
                .index_label(def, index, |id| base.class_shape(id))
                .ok_or(Error::Format("Unknown index label class"))?;
            if let Some(id) = base.find_class(&shape) {
                return Ok(id);
            }
            if tx.is_none() {
                tx = Some(base.batch_writer(self).map_err(invalid)?);
            }
            tx.as_mut()
                .unwrap()
                .intern_class_shape(&shape)
                .map_err(invalid)
        })
    }

    /// Gives the created patterns of a save their new tables. The instances of
    /// both patterns share one set of tables, so a list that one passes to the
    /// other must keep the layout that the installed pattern needs.
    fn upgrade_created<'a>(
        &self,
        db: &Database,
        catalog: &mut Catalog,
        root: &ExecutablePlan,
        created: &[CreatedInstall<'a>],
    ) -> Result<Vec<crate::instances::Successor<'a>>> {
        let installed = catalog.schemas.clone();
        let mut successors = Vec::new();
        for next in created {
            if let Some(stage) = next.migration {
                stage.publish(db, catalog, next.plan)?;
            }
            let hash = self.install_layout(db, catalog, next.plan, true, None)?;
            successors.extend(next.from.iter().map(|&from| crate::instances::Successor {
                from,
                plan: next.plan,
                hash,
            }));
        }
        for &relation in root.relations.keys() {
            let key = RelationKey {
                lineage: root.header.lineage,
                relation,
            };
            if catalog.schemas.get(&key) != installed.get(&key) {
                return Err(Error::Format("Incompatible child layout"));
            }
        }
        Ok(successors)
    }

    /// Stages one complete schema change for publication after sync.
    // The callers name the parts of one save, and each is optional.
    #[allow(clippy::too_many_arguments)]
    fn install(
        &self,
        imports: &[SourcePlan<'_>],
        plans: &[SourcePlan<'_>],
        source: Option<&source::CheckedBundle<'_>>,
        migration: Option<&ReleaseMigration>,
        created: &[CreatedInstall<'_>],
        retirement: bool,
        mut visibility: Option<&mut Visibility<'_>>,
    ) -> Result<()> {
        self.write_op(|db| {
            let mut catalog = self.catalog.clone();
            if let Some(stage) = migration {
                stage.publish(db, &mut catalog, plans[0].plan)?;
            }
            // An import supplies code to the root instance. It has a durable
            // layout only where the root creates instances of it, and it does
            // not supersede another declaration.
            if let Some(source) = source {
                source::prepare_history(db)?;
                for item in imports {
                    let hash = Catalog::retain(db, item.plan)?;
                    source::link(db, hash, item, source)?;
                }
            }
            for item in plans {
                let hash = self.install_layout(
                    db,
                    &mut catalog,
                    item.plan,
                    retirement,
                    visibility.as_deref_mut(),
                )?;
                let lineage = item.plan.header.lineage;
                // A save copies the values of the rows that it moves.
                let copies = source.is_some();
                self.adopt_text(active_plan(db, lineage)?, item.plan, hash, &catalog, copies)?;
                if source.is_some() {
                    let successors = self.upgrade_created(db, &mut catalog, item.plan, created)?;
                    self.advance_instances(item.plan, hash, &successors)?;
                }
                // Recovery checks the live declarations even when historical
                // versions remain addressable by their executable hash.
                db.execute(
                    "INSERT OR REPLACE INTO meta VALUES(?,?)",
                    params![active_plan_key(lineage), hash.0],
                )?;
                if let Some(source) = source {
                    source::record_install(
                        db,
                        item.plan.header.lineage,
                        hash,
                        source.record.bundle_hash,
                    )?;
                    source::link(db, hash, item, source)?;
                }
            }
            db.execute(
                "INSERT OR IGNORE INTO meta VALUES ('plans_pending_checkpoint', x'01')",
                [],
            )?;
            self.set_installed(catalog)
                .map_err(|_| Error::Format("Multiple schema changes in one batch"))
        })
    }

    /// Keeps the only schema change of a batch.
    fn set_installed(&self, catalog: Catalog) -> std::result::Result<(), Catalog> {
        let mut installed = self.installed.borrow_mut();
        if installed.is_some() {
            return Err(catalog);
        }
        *installed = Some(catalog);
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn db(&self) -> &Database {
        self.db
    }

    pub(crate) fn write_op<T>(&self, f: impl FnOnce(&Database) -> Result<T>) -> Result<T> {
        self.row_operation(|| f(self.db))
    }

    /// Returns all relation keys currently installed in the catalog.
    pub fn relations(&self) -> Vec<RelationKey> {
        self.catalog.schemas.keys().copied().collect()
    }

    fn row_operation<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.failed.get() {
            return Err(Error::WritePoisoned);
        }
        let result = f();
        if result.is_err() {
            self.failed.set(true);
        }
        result
    }
}

/// The first catalog read establishes the schema for this transaction.
/// A nested pin shares both the expiry time and the SQLite read mark.
struct Pinned {
    time: u64,
    epoch: u64,
    catalog_ready: bool,
}

/// A connection that can hold a stable read snapshot for one request.
pub struct Reader {
    reader_id: u64,
    pinned: Option<Pinned>,
    // A request can hold several readers while it follows a binding
    // into another space. Keep the connection and its caches off its stack.
    db: Box<Lent>,
    catalog: Option<(i64, Catalog)>,
    gate: Arc<ReadGate>,
    commits_can_end: bool,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.gate.combined.release(self.reader_id);
    }
}

impl Reader {
    fn open(path: &Path, gate: Arc<ReadGate>, memory: bool) -> Result<Self> {
        Ok(Self {
            db: Box::new(Lent::own(if memory {
                let db = Database::memory(path)?;
                db.batch("PRAGMA query_only = ON")?;
                db
            } else {
                Database::open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?
            })),
            catalog: None,
            reader_id: gate.combined.reader(),
            pinned: None,
            commits_can_end: false,
            gate,
        })
    }

    /// A reader whose connection already has the snapshot that it reads. Its gate
    /// is its own, because the copy that it belongs to counts as one read.
    fn at(db: Lent, time: u64) -> Self {
        let gate = Arc::<ReadGate>::default();
        Self {
            db: Box::new(db),
            catalog: None,
            reader_id: gate.combined.reader(),
            pinned: Some(Pinned {
                time,
                epoch: gate.combined.epoch(),
                catalog_ready: false,
            }),
            commits_can_end: false,
            gate,
        }
    }

    /// Whether a commit ends a read of this connection that keeps the log from
    /// being emptied when it needs the room. The read then returns
    /// [`Error::ReadEnded`]. Without this the commit waits for the read, so a
    /// read that can take long needs it, unless it keeps commits from starting.
    /// If it runs inside of another read, that one takes the error for a gap, so
    /// the outer read has to allow this too, or to give up when it gets the error.
    pub fn let_commits_end(&mut self, end: bool) {
        self.commits_can_end = end;
    }

    /// Shares a single read transaction and expiry time across a request's
    /// projections. The callback can borrow the reader for each lookup.
    pub fn with_snapshot<T>(reader: &RefCell<Self>, time: u64, f: impl FnOnce() -> T) -> Result<T> {
        if reader.borrow().pinned.is_some() {
            return Ok(f());
        }
        let gate = reader.borrow().gate.clone();
        let request = gate.enter(reader.borrow().commits_can_end)?;
        reader.borrow().db.batch("BEGIN DEFERRED")?;
        reader.borrow_mut().pinned = Some(Pinned {
            time,
            epoch: gate.combined.epoch(),
            catalog_ready: false,
        });
        struct Pin<'a>(&'a RefCell<Reader>);
        impl Drop for Pin<'_> {
            fn drop(&mut self) {
                let mut reader = self.0.borrow_mut();
                reader.pinned = None;
                if !reader.db.db.is_autocommit() {
                    let _ = reader.db.batch("ROLLBACK");
                }
            }
        }
        let _pin = Pin(reader);
        let result = match &request.ended {
            Some(ended) => unwanted::read_until(ended, f)?,
            None => f(),
        };
        reader.borrow().db.batch("ROLLBACK")?;
        Ok(result)
    }

    /// Holds the same admission barrier as WAL maintenance for a server test.
    #[cfg(feature = "test-support")]
    pub fn pause_reads_for_test(
        &self,
        blocked: impl FnOnce() + Send + 'static,
        paused: impl FnOnce(),
    ) -> Result<()> {
        let _pause = self.gate.pause()?;
        self.gate.notify_waiter(blocked);
        paused();
        Ok(())
    }

    /// The time used for expiry throughout the current request.
    pub fn snapshot_time(&self) -> Option<u64> {
        self.pinned.as_ref().map(|pin| pin.time)
    }

    /// Pins the read mark and returns the data version when the reader
    /// must start a new snapshot, even if the schema stayed the same.
    fn prepare_catalog(
        db: &Database,
        catalog: &mut Option<(i64, Catalog)>,
        epoch: u64,
    ) -> Result<Option<i64>> {
        // A shared memory pager can share its counters with the writer.
        // Only a file reader at the same even epoch can keep its catalog.
        if catalog.is_some()
            && let Some((data, previous)) = db.snapshot_version()
            && previous == epoch
            && db.unchanged_since(data)?
        {
            return Ok(None);
        }
        // The read mark and the schema belong to the same snapshot. Resolve
        // both pragmas outside the durable schema, which can shadow their names.
        let sql = "SELECT data_version, schema_version
                   FROM temp.pragma_data_version(), temp.pragma_schema_version()";
        let versions = db.query(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let &[(data, schema)] = versions.as_slice() else {
            return Err(Error::Format("Missing SQLite snapshot versions"));
        };
        if catalog
            .as_ref()
            .is_none_or(|(previous, _)| *previous != schema)
        {
            *catalog = Some((schema, Catalog::load(db)?));
        }
        Ok(Some(data))
    }

    /// Runs one request inside a read transaction.
    pub fn read<T>(&mut self, f: impl FnOnce(&Snapshot<'_>) -> Result<T>) -> Result<T> {
        unwanted::check()?;
        if self.pinned.is_some() {
            return self.read_admitted(f);
        }
        let gate = self.gate.clone();
        let request = gate.enter(self.commits_can_end)?;
        match &request.ended {
            Some(ended) => unwanted::read_until(ended, || self.read_admitted(f))?,
            None => self.read_admitted(f),
        }
    }

    fn read_admitted<T>(&mut self, f: impl FnOnce(&Snapshot<'_>) -> Result<T>) -> Result<T> {
        unwanted::check()?;
        let tx = self
            .pinned
            .is_none()
            .then(|| Transaction::new_unchecked(&self.db.db, TransactionBehavior::Deferred))
            .transpose()?;
        let mut epoch = self
            .pinned
            .as_ref()
            .map_or_else(|| self.gate.combined.epoch(), |pin| pin.epoch);
        if self.pinned.is_some() && self.db.db.is_autocommit() {
            return Err(Error::Format("SQLite ended the pinned read transaction"));
        }
        if self.pinned.as_ref().is_none_or(|pin| !pin.catalog_ready) {
            let previous = self.db.snapshot_version();
            if let Some(data) = Self::prepare_catalog(&self.db, &mut self.catalog, epoch)? {
                if let Some((old, before)) = previous
                    && before == epoch
                    && old != data
                {
                    epoch = self.gate.combined.external_read(epoch);
                }
                self.db.start_snapshot(data, epoch);
            }
            if !self.db.memory
                && (self.db.snapshot_version().is_none()
                    || previous
                        .is_none_or(|(_, epoch)| epoch < self.gate.combined.external_epoch()))
            {
                self.db.labels.take();
            }
            if let Some(pin) = &mut self.pinned {
                pin.epoch = epoch;
                pin.catalog_ready = true;
            }
        }
        let (_, catalog) = self.catalog.as_ref().expect("loaded snapshot catalog");
        let result = f(&Snapshot {
            combined: Some((&self.gate.combined, epoch, self.reader_id)),
            observe: None,
            db: &self.db,
            catalog,
        });
        if let Some(tx) = tx {
            tx.rollback()?;
        }
        result
    }

    /// Runs a metadata lookup without loading the relation catalog.
    pub(crate) fn query_metadata<T>(
        &self,
        read: impl FnOnce(ReadOnlyDb<'_>) -> Result<T>,
    ) -> Result<T> {
        let _request = self.gate.enter(false)?;
        read(self.db.read_only())
    }

    /// Returns work observed on this reader connection and resets its counters.
    pub fn take_work(&self) -> Work {
        self.db.take_work()
    }

    /// Attributes work from an auxiliary read connection to this reader.
    pub fn add_work(&self, work: Work) {
        self.db.add_work(work);
    }
}

/// The catalog and rows visible inside one read transaction.
pub struct Snapshot<'a> {
    combined: Option<(&'a aggregate::Combined, u64, u64)>,
    observe: Option<rows::Observer<'a>>,
    db: &'a Database,
    catalog: &'a Catalog,
}

impl Snapshot<'_> {
    /// Confirms after pinning this snapshot that no other connection
    /// committed since the writer took the mark.
    pub(crate) fn writer_unchanged(&self, store: &Store, mark: &WriterMark) -> Result<bool> {
        let Some((combined, _, _)) = self.combined else {
            return Ok(false);
        };
        if !store
            .db
            .writer_data
            .borrow()
            .as_ref()
            .is_some_and(|data| Arc::ptr_eq(data, &mark.0))
            || !std::ptr::eq(combined, &store.readers.combined)
            || self.stable_epoch().is_none()
        {
            return Ok(false);
        }
        Ok(store.db.memory || store.db.unchanged_since(*mark.0)?)
    }

    /// The identity that the names of this space's rows come from, as in
    /// [`Store::space_identity`].
    pub fn space_identity(&self) -> Result<commonfabric_core_ir::identity::SpaceIdentity> {
        Ok(commonfabric_core_ir::identity::SpaceIdentity::new(
            &self.db.identity()?.instance_id,
        ))
    }

    /// Attributes work from an auxiliary read connection to this snapshot's reader.
    pub fn add_work(&self, work: Work) {
        self.db.add_work(work);
    }

    /// Resolves the caller's personal and public grants at this snapshot's
    /// position, including the stable identity of a continuous grant.
    pub fn me(&self, actor: crate::events::PrincipalId) -> Result<Option<crate::members::Me>> {
        use crate::members::{Me, Member, MemberEntry, Role, Subject};
        let mut personal = None;
        let mut public = None;
        self.db.scan(
            "SELECT subject,role,changed_at,entry_id FROM members
             JOIN authority_log ON changed_at=position WHERE subject IN (?,x'')",
            [actor.0],
            |row| {
                let role = Role::decode(row.get(1)?)?;
                if row.get::<_, Vec<u8>>(0)?.is_empty() {
                    public = Some(role);
                } else {
                    personal = Some(MemberEntry {
                        id: row.get(3)?,
                        member: Member {
                            subject: Subject::Principal(actor),
                            role,
                            changed_at: row.get(2)?,
                        },
                    });
                }
                Ok(true)
            },
        )?;
        let own = personal.map(|entry| entry.member.role);
        Ok(own.max(public).map(|role| Me {
            role,
            personal,
            from_own_entry: own == Some(role),
        }))
    }

    /// A local write without a sequencer entry can also invalidate a view.
    /// Never reuse an order across a racing commit at the same log position.
    pub fn stable_epoch(&self) -> Option<u64> {
        let (cache, epoch, _) = self.combined?;
        (epoch % 2 == 0 && cache.epoch() == epoch).then_some(epoch)
    }

    /// Accounts for one demand-built ordering, independently of decoded rows.
    pub fn record_combined_build(&self) {
        self.db.record_build();
    }

    /// The fields of the table, if they are not the ones that `def` declares.
    /// A later plan of the lineage can have added or removed some.
    pub fn other_fields(
        &self,
        key: RelationKey,
        def: &commonfabric_core_ir::plan::RelationDef,
    ) -> Option<BTreeSet<u32>> {
        let fields = &self.catalog.schemas.get(&key)?.fields;
        (!fields.keys().eq(def.fields.keys().map(|id| &id.0)))
            .then(|| fields.keys().copied().collect())
    }

    /// Whether a reader can use the indexes that `def` declares. A table has
    /// the indexes of the installed plan. An earlier plan can declare one that
    /// the table no longer has, or whose number now stands for another key. A
    /// relation without a table has no rows to find.
    pub fn has_indexes(
        &self,
        key: RelationKey,
        def: &commonfabric_core_ir::plan::RelationDef,
    ) -> bool {
        let Some(schema) = self.catalog.schemas.get(&key) else {
            return true;
        };
        def.indexes.iter().all(|(id, index)| {
            crate::schema::Access::declared(def, index).is_none_or(|access| {
                let name = crate::schema::index_name(Index::Declared(id.0));
                schema.indexes.get(&name) == Some(&access)
            })
        })
    }

    /// Whether the table has the fields and the indexes that `def` declares, and
    /// no others. The writer of a row gives each index of the table a class.
    pub fn follows(&self, key: RelationKey, def: &commonfabric_core_ir::plan::RelationDef) -> bool {
        let Some(schema) = self.catalog.schemas.get(&key) else {
            return true;
        };
        let stored = schema.indexes.keys();
        let stored = stored.filter(|name| matches!(index_id(name), Index::Declared(_)));
        let declared = def.indexes.values();
        let declared = declared.filter(|i| crate::schema::Access::declared(def, i).is_some());
        self.other_fields(key, def).is_none()
            && stored.count() == declared.count()
            && self.has_indexes(key, def)
    }

    /// Changes whenever a table or an index is added or removed. An index that
    /// comes back lacks the changes from the time without it.
    pub fn layout_version(&self) -> Result<u32> {
        let sql = "SELECT schema_version FROM pragma_schema_version";
        let version = self.db.query(sql, [], |row| row.get(0))?.pop();
        version.ok_or(Error::Format("Missing schema version"))
    }

    /// The executable of this lineage's latest committed installation.
    pub fn active_plan(&self, lineage: LineageId) -> Result<Option<PlanHash>> {
        active_plan(self.db, lineage)
    }

    /// Returns the indexes of a table that a creation will install in this batch.
    pub fn creation_indexes(
        plan: &ExecutablePlan,
        relation: commonfabric_core_ir::plan::RelationId,
    ) -> Result<Vec<Index>> {
        let schemas = Schema::derive(plan).map_err(Error::Format)?;
        let schema = schemas
            .get(&relation)
            .ok_or(Error::Format("Missing creation table"))?;
        Ok(schema.indexes.keys().map(|name| index_id(name)).collect())
    }

    pub(crate) fn schema(&self, key: RelationKey) -> Result<&Schema> {
        self.catalog.schema(key)
    }

    /// The physical indexes whose classes an event must supply.
    pub fn indexes(&self, key: RelationKey) -> Result<Vec<Index>> {
        Ok(self
            .catalog
            .schema(key)?
            .indexes
            .keys()
            .map(|name| index_id(name))
            .collect())
    }

    pub(crate) fn db(&self) -> &Database {
        self.db
    }

    /// Returns all relation keys currently installed in the catalog.
    pub fn relations(&self) -> Vec<RelationKey> {
        self.catalog.schemas.keys().copied().collect()
    }
}

fn transaction<T>(
    db: &Database,
    page_size: u64,
    f: impl FnOnce(&Database) -> Result<T>,
) -> Result<T> {
    bounded_transaction(db, page_size, WAL_BATCH_FRAMES, f)
}

fn bounded_transaction<T>(
    db: &Database,
    page_size: u64,
    frames: i32,
    f: impl FnOnce(&Database) -> Result<T>,
) -> Result<T> {
    let tx = db.run(|connection| {
        Ok(Transaction::new_unchecked(
            connection,
            TransactionBehavior::Immediate,
        )?)
    })?;
    let page_size =
        i32::try_from(page_size).map_err(|_| Error::Format("Invalid SQLite page size"))?;
    let budget = (!db.memory)
        .then(|| probe::WalBudget::start(&db.db, page_size, frames))
        .transpose()?;
    let result = match f(db) {
        Ok(output) => {
            #[cfg(all(test, unix))]
            crate::park::fault::before_commit();
            #[cfg(all(test, unix))]
            let _io = crate::crash_tests::io::Trace::writer(&db.db);
            db.run(|_| Ok(tx.commit()?)).map(|()| output)
        }
        Err(error) => {
            if !db.db.is_autocommit() {
                db.run(|_| Ok(tx.rollback()?))?;
            }
            Err(error)
        }
    };
    match budget.map_or(probe::WalStatus::Ok, probe::WalBudget::finish) {
        probe::WalStatus::AbortUnconfirmed => {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        probe::WalStatus::LimitHit => return Err(Error::WalBudgetExceeded),
        probe::WalStatus::Ok => {}
    }
    if result.is_ok() {
        db.record_commit();
    }
    result
}

fn migrate(
    db: &Database,
    catalog: &Catalog,
    key: RelationKey,
    plan: &ExecutablePlan,
    schema: &Schema,
    retirement: bool,
    visibility: &mut impl FnMut(RelationKey, Index, &Row) -> Result<crate::LabelClassId>,
) -> Result<()> {
    let previous = catalog.schema(key)?;
    let table = &schema.table(key);
    // An empty table has no value to keep.
    let empty = db
        .query(&format!("SELECT 1 FROM {table} LIMIT 1"), [], |_| Ok(()))?
        .is_empty();
    if !empty {
        check_retained_fields(previous, schema, retirement)?;
    }
    if columns::add(db, key, plan, previous, schema)? {
        return Ok(());
    }
    let staged = format!("{table}_migration");
    db.batch(&schema.create_table(&staged))?;
    let select = format!(
        "SELECT {} FROM {table}",
        previous.value_columns().join(", ")
    );
    for raw in rows::select_rows(db, &select, [], previous)? {
        let hashes = raw.blob_hashes(catalog, table, previous)?;
        let mut row = raw.decode(db, catalog, table, previous)?;
        files::change(db, Some(&row), None)?;
        convert_row(previous, schema, &mut row, |index, row| {
            visibility(key, index, row)
        })?;
        files::change(db, None, Some(&row))?;
        rows::upsert(db, catalog, table, &staged, schema, &row)?;
        sender::refresh(db, key, schema, &row)?;
        for hash in hashes {
            release_blob(db, &hash)?;
        }
    }
    db.batch(&format!(
        "DROP TABLE {table}; ALTER TABLE {staged} RENAME TO {table}"
    ))?;
    for ddl in schema.create_indexes(table) {
        db.batch(&ddl)?;
    }
    crate::labels::retire_bindings(db, key, previous, schema)
}

/// A stored field keeps its type and path until a migration function maps it. It
/// can become optional without one.
fn check_retained_fields(previous: &Schema, schema: &Schema, retirement: bool) -> Result<()> {
    if previous.fields.iter().any(|(id, field)| {
        schema
            .fields
            .get(id)
            .map_or(!retirement, |next| !next.keeps_values(field))
    }) {
        return Err(Error::Format(
            "Removing fields or changing their semantic type requires a lifecycle migration",
        ));
    }
    if changed_field(previous, schema).is_some() {
        return Err(Error::Format(
            "Changing an existing field path requires a lifecycle migration",
        ));
    }
    Ok(())
}

/// The first field of both layouts whose stored values the next one cannot hold.
fn changed_field(previous: &Schema, schema: &Schema) -> Option<FieldId> {
    let mut fields = previous.fields.iter();
    fields
        .find(|(id, field)| {
            let next = schema.fields.get(id);
            next.is_some_and(|next| !next.keeps_values(field) || next.path != field.path)
        })
        .map(|(&id, _)| FieldId(id))
}

/// Finds a field whose stored values `plan` cannot hold without a migration.
/// `prior` is the plan of a branch. Without it, the tables of the space count.
pub fn changed_type(
    snapshot: &Snapshot<'_>,
    prior: Option<&ExecutablePlan>,
    plan: &ExecutablePlan,
) -> Result<Option<(RelationId, FieldId)>> {
    let prior = prior.map(Schema::derive).transpose();
    let prior = prior.map_err(Error::Format)?;
    for (relation, schema) in Schema::derive(plan).map_err(Error::Format)? {
        let previous = match &prior {
            Some(prior) => prior.get(&relation),
            None => snapshot.catalog.schemas.get(&RelationKey {
                lineage: plan.header.lineage,
                relation,
            }),
        };
        let field = previous.and_then(|previous| changed_field(previous, &schema));
        if let Some(field) = field {
            return Ok(Some((relation, field)));
        }
    }
    Ok(None)
}

/// Fits a stored row to the next layout. Each value keeps its label, and only
/// an index that the previous layout lacked gets a new visibility class.
fn convert_row(
    previous: &Schema,
    schema: &Schema,
    row: &mut Row,
    mut visibility: impl FnMut(Index, &Row) -> Result<crate::LabelClassId>,
) -> Result<()> {
    row.fields
        .retain(|field, _| schema.fields.contains_key(field));
    row.field_labels
        .retain(|field, _| schema.fields.contains_key(field));
    row.reference_labels
        .retain(|field, _| schema.fields.get(field).is_some_and(|def| def.reference));
    let mut fields = Cow::Owned(std::mem::take(&mut row.fields));
    schema
        .normalize_values(&mut fields, &row.field_labels)
        .map_err(Error::Format)?;
    row.fields = fields.into_owned();
    for (name, index) in &schema.indexes {
        if previous.indexes.get(name) != Some(index) {
            let class = visibility(index_id(name), row)?;
            row.visibility.insert(index_id(name), class);
        }
    }
    row.visibility.retain(|index, _| {
        schema
            .indexes
            .contains_key(&crate::schema::index_name(*index))
    });
    Ok(())
}

fn from_bytes<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid catalog bytes"))
}

fn to_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value).map_err(|_| Error::Format("Catalog encoding failed"))
}

impl Writer<'_> {
    /// Reserve the same ordinal across interrupted directory backfills.
    /// Installed roots occupy the low half of the index namespace.
    pub fn directory_text_ordinal(&self, definition: &[u8]) -> Result<u32> {
        self.write_op(|db| {
            db.batch(
                "CREATE TABLE IF NOT EXISTS directory_text_sites (
                idx INTEGER PRIMARY KEY, definition BLOB NOT NULL UNIQUE)",
            )?;
            db.execute(
                "INSERT OR IGNORE INTO directory_text_sites
                SELECT coalesce(max(idx)+1,2147483648), ? FROM directory_text_sites",
                [definition],
            )?;
            db.query(
                "SELECT idx FROM directory_text_sites WHERE definition=?",
                [definition],
                |r| r.get(0),
            )?
            .pop()
            .ok_or(Error::Format("Missing directory text site"))
        })
    }

    /// A removed site must rebuild when its executable returns, even if
    /// the installation assigns the same ordinal.
    pub fn retire_text_sites(&self, count: u32) -> Result<()> {
        self.write_op(|db| {
            if has_text_sites(db)? {
                db.execute(
                    "DELETE FROM text_sites WHERE idx>=? AND idx<2147483648",
                    [count],
                )?;
            }
            Ok(())
        })
    }

    /// Unpublishes the projections of a lineage that `stale` selects by the
    /// rest of their definitions: an executable's hash, then a query's ID.
    /// Reads scan the rows until a projection is built again.
    pub(crate) fn reset_text(
        &self,
        lineage: LineageId,
        mut stale: impl FnMut(&[u8]) -> Result<bool>,
    ) -> Result<()> {
        let sites: Vec<(Vec<u8>, u32)> = self.write_op(|db| {
            if !has_text_sites(db)? {
                return Ok(vec![]);
            }
            db.query(
                "SELECT substr(definition,33),idx FROM text_sites
                 WHERE substr(definition,1,32)=?",
                [lineage.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })?;
        for (site, id) in sites {
            if !stale(&site)? {
                continue;
            }
            if id < crate::search::DIRECTORY_BASE {
                self.write_op(|db| register_root_text_site(db, id))?;
            }
            self.start_text_reset(crate::search::Index { id, fields: 1 })?;
        }
        Ok(())
    }

    /// Retires a site to scan-only service until an explicit reset.
    pub fn unpublish_text_site(&self, index: crate::search::Index) -> Result<()> {
        self.unpublish(index, Unpublish::Retire)
    }

    pub(crate) fn start_text_reset(&self, index: crate::search::Index) -> Result<()> {
        self.unpublish(index, Unpublish::Reset)
    }

    fn unpublish(&self, index: crate::search::Index, reason: Unpublish) -> Result<()> {
        self.finish_text_appends()?;
        self.write_op(|db| unpublish_text_site(db, index.id, reason))?;
        self.reset_text_merge(index.id, Some(index));
        Ok(())
    }

    /// A backfill or a write spanning several sites gives each site a
    /// turn. Repeated postings to one site can fill several leaves per row.
    pub(crate) fn queue_text_merge(&self, index: crate::search::Index, building: bool) {
        let mut pending = self.text_merges.borrow_mut();
        if pending.insert(index.id, index).is_some() {
            self.text_work.set(TextWork::Bulk);
        } else if (building || pending.len() > 1)
            && matches!(self.text_work.get(), TextWork::Pressure)
        {
            self.text_work.set(TextWork::Rotate);
        }
    }

    pub(crate) fn reset_text_merge(&self, id: u32, retired: Option<crate::search::Index>) {
        self.text_resets.borrow_mut().insert(id, retired);
        self.text_merges.borrow_mut().remove(&id);
    }

    /// A cached projection can retire during the maintenance turn that
    /// precedes this write. Check before allocating any new class mappings.
    pub fn text_site_retired(&self, id: u32) -> Result<bool> {
        self.write_op(|db| {
            Ok(db.query(
                "SELECT ready=-1 FROM search_formats WHERE idx=?",
                [id],
                |r| r.get::<_, bool>(0),
            )? == [true])
        })
    }

    /// Reserves a posting index for one installed call site. An index that is
    /// published under another definition starts again from empty.
    pub fn prepare_text_site(
        &self,
        index: crate::search::Index,
        definition: &[u8],
    ) -> Result<bool> {
        if self.write_op(has_search_formats)? && self.text_site_retired(index.id)? {
            return Err(Error::TextIndexRetired);
        }
        let ready = self.write_op(|db| {
            db.batch("CREATE TABLE IF NOT EXISTS text_sites (idx INTEGER PRIMARY KEY, definition BLOB NOT NULL);
                      CREATE TABLE IF NOT EXISTS text_classes (n INTEGER PRIMARY KEY, idx INTEGER NOT NULL, components BLOB NOT NULL, UNIQUE(idx,components))")?;
            if index.id < crate::search::DIRECTORY_BASE {
                register_root_text_site(db, index.id)?;
            }
            let existing = db.query(
                "SELECT definition FROM text_sites WHERE idx=?",
                [index.id],
                |r| r.get::<_, Vec<u8>>(0),
            )?;
            if existing.first().is_some_and(|d| d == definition)
                && db.query("SELECT ready=1 FROM search_formats WHERE idx=?", [index.id], |r| r.get::<_, bool>(0))? == [true]
            {
                return Ok(true);
            }
            db.execute("DELETE FROM text_sites WHERE idx=?", [index.id])?;
            db.execute("DELETE FROM text_classes WHERE idx=?", [index.id])?;
            Ok(false)
        })?;
        if !ready {
            self.begin_text_rebuild(index)?;
        }
        Ok(!ready)
    }

    /// Assigns missing numbers in identifier order to at most `rows` rows
    /// after `after`. Returns the last identifier examined, even if that row
    /// already had a number or `space` excluded its user or session partition.
    pub fn number_text_rows(
        &self,
        relation: RelationKey,
        after: &[u8],
        space: bool,
        rows: usize,
    ) -> Result<Option<Vec<u8>>> {
        let table = self.catalog.schema(relation)?.table(relation);
        let own = if space { "AND part = 0" } else { "" };
        self.write_op(|db| {
            let sql = format!(
                "SELECT max(id) FROM (SELECT id FROM {table} WHERE id > ? ORDER BY id LIMIT ?)"
            );
            let last = db.query(&sql, params![after, rows], |r| {
                r.get::<_, Option<Vec<u8>>>(0)
            })?;
            let Some(last) = last.into_iter().flatten().next() else {
                return Ok(None);
            };
            db.execute(
                &format!(
                    "INSERT INTO search_rows(relation,id)
                     SELECT ?1, id FROM {table} AS t WHERE id > ?2 AND id <= ?3 {own}
                       AND NOT EXISTS (
                         SELECT 1 FROM search_rows WHERE relation = ?1 AND id = t.id)
                     ORDER BY id"
                ),
                params![relation.relation.0, after, last],
            )?;
            Ok(Some(last))
        })
    }

    pub fn publish_text_site(&self, index: crate::search::Index, definition: &[u8]) -> Result<()> {
        self.finish_text_rebuild(index)?;
        self.write_op(|db| {
            db.execute(
                "INSERT INTO text_sites VALUES (?,?)",
                params![index.id, definition],
            )?;
            Ok(())
        })
    }

    /// Retains the existence and column classes separately so each read
    /// can join them in its own label dictionary.
    pub fn text_class(&self, index: crate::search::Index, components: &[u32]) -> Result<u32> {
        self.write_op(|db| {
            let bytes = to_bytes(&components)?;
            db.execute(
                "INSERT OR IGNORE INTO text_classes(idx,components) VALUES (?,?)",
                params![index.id, bytes],
            )?;
            db.query(
                "SELECT n FROM text_classes WHERE idx=? AND components=?",
                params![index.id, bytes],
                |r| r.get(0),
            )?
            .pop()
            .ok_or(Error::Format("Missing text class"))
        })
    }
}

impl Snapshot<'_> {
    /// A retired ordinal stays scan-only until an explicit reset.
    pub fn text_site_retired(&self, id: u32) -> Result<bool> {
        self.unpublished_for(id, Unpublish::Retire)
    }

    /// Reports a reset whose last cleanup transaction has yet to commit.
    pub fn text_site_reset_pending(&self, id: u32) -> Result<bool> {
        self.unpublished_for(id, Unpublish::Reset)
    }

    fn unpublished_for(&self, id: u32, reason: Unpublish) -> Result<bool> {
        Ok(has_search_formats(self.db)?
            && !self
                .db
                .query(
                    "SELECT 1 FROM search_formats WHERE idx=? AND ready=?",
                    params![id, reason as i32],
                    |_| Ok(()),
                )?
                .is_empty())
    }

    /// Resolves retirement by the complete directory definition. A changed
    /// search or storage format receives its own ordinal.
    pub fn retired_directory_text_site(&self, definition: &[u8]) -> Result<Option<u32>> {
        if !self.has_directory_text_sites()? {
            return Ok(None);
        }
        Ok(self
            .db
            .query(
                "SELECT idx FROM search_formats JOIN directory_text_sites USING(idx)
             WHERE ready=-1 AND definition=?",
                [definition],
                |r| r.get(0),
            )?
            .pop())
    }

    // Older spaces can lack these tables. Look up their names in the
    // snapshot instead of walking the schema for every search site.
    fn has_directory_text_sites(&self) -> Result<bool> {
        Ok(!self
            .db
            .query(
                "SELECT 1 FROM temp.pragma_table_info('directory_text_sites', 'main')
             CROSS JOIN temp.pragma_table_info('search_formats', 'main') LIMIT 1",
                [],
                |_| Ok(()),
            )?
            .is_empty())
    }

    fn has_text_publications(&self) -> Result<bool> {
        Ok(!self
            .db
            .query(
                "SELECT 1 FROM temp.pragma_table_info('text_sites', 'main') LIMIT 1",
                [],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// Finds interrupted builds and retirements even when the current plan
    /// no longer uses those directory ordinals.
    pub fn unfinished_directory_text_sites(&self, lineage: &[u8; 32]) -> Result<Vec<u32>> {
        if !self.has_directory_text_sites()? {
            return Ok(Vec::new());
        }
        self.db.query(
            "SELECT idx FROM search_formats JOIN directory_text_sites USING(idx)
             WHERE ready!=1 AND substr(definition,1,32)=?",
            [lineage],
            |r| r.get(0),
        )
    }

    /// Includes installed roots so a directory write retires any root
    /// publication that did not participate in the write.
    pub fn published_text_sites(
        &self,
        lineage: &[u8; 32],
    ) -> Result<std::collections::BTreeMap<Vec<u8>, u32>> {
        if !self.has_text_publications()? {
            return Ok(Default::default());
        }
        Ok(self
            .db
            .query(
                "SELECT definition,idx FROM text_sites JOIN search_formats USING(idx)
                 WHERE ready=1 AND substr(definition,1,32)=?",
                [lineage],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .into_iter()
            .collect())
    }

    /// Resolves a published site inside the same snapshot as its postings.
    pub fn text_site(&self, definition: &[u8]) -> Result<Option<u32>> {
        if !self.has_text_publications()? {
            return Ok(None);
        }
        Ok(self
            .db
            .query(
                "SELECT idx FROM text_sites JOIN search_formats USING(idx)
                 WHERE ready=1 AND definition=?",
                [definition],
                |r| r.get(0),
            )?
            .pop())
    }

    /// Looks up a live row's durable entry order independently of postings.
    pub fn text_number(&self, relation: u32, id: &[u8; 32]) -> Result<Option<u64>> {
        Ok(self
            .db
            .query(
                "SELECT n FROM search_rows WHERE relation=? AND id=?",
                params![relation, id],
                |r| r.get(0),
            )?
            .pop())
    }

    /// Gives a full-projection check its independent input order for SEARCH-46.
    /// The check reads no postings, scores, or term statistics.
    pub fn text_numbers(
        &self,
        index: crate::search::Index,
        owner: &[u8; 32],
    ) -> Result<std::collections::BTreeMap<[u8; 32], u64>> {
        Ok(self
            .db
            .query(
                "SELECT r.id,r.n FROM search_members m JOIN search_rows r ON m.n=r.n
             JOIN search_parts p ON m.part=p.part WHERE m.idx=? AND substr(p.vals,1,32)=?",
                params![index.id, owner],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .into_iter()
            .collect())
    }

    /// Classes of the nonempty parts in this snapshot.
    pub fn text_classes(&self, index: crate::search::Index) -> Result<Vec<(u32, Vec<u32>)>> {
        self.text_classes_for(index, &[])
    }

    /// Restricts contribution classes to the requested collection owner.
    pub fn text_classes_for(
        &self,
        index: crate::search::Index,
        equality: &[u8],
    ) -> Result<Vec<(u32, Vec<u32>)>> {
        let parts = self.db.query(
            "SELECT DISTINCT c.n,c.components FROM search_parts p
             JOIN text_classes c ON p.conf=c.n AND p.idx=c.idx WHERE p.idx=? AND p.vals=?",
            params![index.id, equality],
            |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?;
        parts
            .into_iter()
            .map(|(n, v)| Ok((n, from_bytes(&v)?)))
            .collect()
    }

    /// The classes that rows hold under a part's key or under one of their
    /// [`tested`](crate::search::Document::tested) keys, with the components.
    pub fn text_presence(
        &self,
        index: crate::search::Index,
        vals: &[u8],
    ) -> Result<Vec<(u32, Vec<u32>)>> {
        let classes = self.db.query(
            "SELECT DISTINCT c.n,c.components FROM search_presence p
             JOIN text_classes c ON p.conf=c.n AND p.idx=c.idx WHERE p.idx=? AND p.vals=?",
            params![index.id, vals],
            |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?;
        classes
            .into_iter()
            .map(|(n, v)| Ok((n, from_bytes(&v)?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    use super::*;

    #[test]
    fn a_parked_read_leaves_the_blob_count_upgrade_to_its_writer() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        Store::open(&path)?.park()?;
        let db = rusqlite::Connection::open(&path)?;
        db.execute("DELETE FROM meta WHERE k='wide_blob_counts'", [])?;
        drop(db);

        let read = ParkedRead::open(&path)?;
        let marker = || {
            rusqlite::Connection::open(&path)?.query_row(
                "SELECT count(*) FROM meta WHERE k='wide_blob_counts' AND v=X'01'",
                [],
                |row| row.get::<_, i32>(0),
            )
        };
        assert_eq!(marker()?, 0);
        read.catch_up(|_| Ok(()))?;
        assert_eq!(marker()?, 1);
        Ok(())
    }

    #[test]
    fn an_ambiguous_legacy_blob_count_stops_the_upgrade_before_reclamation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        Store::open(&path).unwrap().park().unwrap();
        for refs in [1_i64 << 60, (1_i64 << 60) + 5] {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.execute("DELETE FROM meta WHERE k='wide_blob_counts'", [])
                .unwrap();
            db.execute(
                "INSERT OR REPLACE INTO blobs(hash, refs, bytes) VALUES (zeroblob(32), ?, zeroblob(601))",
                [refs],
            ).unwrap();
            drop(db);
            assert!(matches!(
                ParkedRead::open(&path).unwrap().catch_up(|_| Ok(())),
                Err(Error::Format("Ambiguous blob reference count"))
            ));
            assert!(matches!(
                Store::open(&path),
                Err(Error::Format("Ambiguous blob reference count"))
            ));
            let db = rusqlite::Connection::open(&path).unwrap();
            let kept: i64 = db
                .query_row("SELECT refs FROM blobs", [], |r| r.get(0))
                .unwrap();
            assert_eq!(kept, refs);
            db.execute(
                "INSERT INTO meta (k, v) VALUES ('wide_blob_counts', X'02')",
                [],
            )
            .unwrap();
            drop(db);
            assert!(ParkedRead::open(&path).is_err());
            assert!(matches!(
                Store::open(&path),
                Err(Error::Format("Unknown blob count format"))
            ));
        }
    }

    #[test]
    fn a_deferred_posting_still_checks_the_document() {
        use crate::search::{Document, Index, RowKey};
        use commonfabric_core_oplib::text::Text;
        let index = Index { id: 42, fields: 1 };
        let mut store = Store::open_in_memory().unwrap();
        store.write(|w| w.create_text_index(index)).unwrap();
        let key = RowKey {
            relation: 1,
            id: vec![1],
        };
        let other = RowKey {
            relation: 1,
            id: vec![2],
        };
        let row = Document {
            key: &key,
            position: 1,
            existence: 2,
            contribution: 2,
            equality: &[],
            fields: &[Text::from("test")],
            tested: &[],
        };
        for invalid in [
            Document { key: &other, ..row },
            Document { fields: &[], ..row },
        ] {
            let result = store.write(|w| {
                w.posting_budget.set(Some(0));
                w.change_text_index(index, Some(&row), Some(&invalid))
            });
            assert!(matches!(
                result,
                Err(Error::Format(
                    "Text search row has a mismatched identity or field count"
                ))
            ));
        }
    }

    #[test]
    fn the_headers_of_the_plans_come_from_their_index() {
        let store = Store::open_in_memory().unwrap();
        let explain = |form: &str, column| {
            let sql = format!("{form} {PLAN_HEADERS}");
            let rows = store.db.query(&sql, [], |row| row.get::<_, String>(column));
            rows.unwrap()
        };
        assert_eq!(
            explain("EXPLAIN QUERY PLAN", 3),
            ["SCAN plans USING INDEX plans_header"]
        );
        let computed = explain("EXPLAIN", 1)
            .into_iter()
            .filter(|step| step.contains("Func"))
            .collect::<Vec<_>>();
        assert!(
            computed.is_empty(),
            "substr runs in the query: {computed:?}"
        );
    }

    #[test]
    fn memory_uses_the_deployment_schema_with_an_in_memory_pager() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Store::open(dir.path().join("space.sqlite")).unwrap();
        let memory = Store::open_in_memory().unwrap();
        let schema = |store: &Store| {
            store
                .db
                .query(
                    "SELECT name,sql FROM sqlite_schema ORDER BY name",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .unwrap()
        };
        assert_eq!(schema(&memory), schema(&disk));
        assert_eq!(
            memory
                .db
                .query("PRAGMA database_list", [], |row| row.get::<_, String>(2))
                .unwrap(),
            [""]
        );
        assert_eq!(
            memory
                .db
                .query("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                .unwrap(),
            ["memory"]
        );
        assert_eq!(
            memory
                .db
                .query("PRAGMA temp_store", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            [2]
        );
    }

    #[test]
    fn t_store_7_configures_every_connection_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings");
        for version in [1_u8, 2] {
            let mut store = Store::open(&path).unwrap();
            let mut reader = store.reader().unwrap();
            // Open another connection through exactly the same path as the worker.
            let checkpoint = Database::open(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
            for db in [store.db.as_ref(), reader.db.as_ref(), &checkpoint] {
                let mode = db
                    .query("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                    .unwrap();
                assert_eq!(mode, ["wal"]);
                for (pragma, expected) in [
                    ("synchronous", 2),
                    ("secure_delete", 1),
                    ("auto_vacuum", 2),
                    ("busy_timeout", 30_000),
                    ("wal_autocheckpoint", 0),
                    #[cfg(target_os = "macos")]
                    ("fullfsync", 1),
                    #[cfg(target_os = "macos")]
                    ("checkpoint_fullfsync", 1),
                ] {
                    assert_eq!(
                        db.query(&format!("PRAGMA {pragma}"), [], |row| row.get::<_, i64>(0))
                            .unwrap(),
                        [expected],
                        "{pragma}",
                    );
                }
            }
            if version == 2 {
                let prior = reader
                    .read(|snapshot| {
                        snapshot
                            .db
                            .query("SELECT v FROM meta WHERE k = 'durability'", [], |row| {
                                row.get::<_, [u8; 1]>(0)
                            })
                    })
                    .unwrap();
                assert_eq!(prior, [[1]]);
            }
            drop(reader);
            drop(checkpoint);
            store.take_work();
            store
                .transact(|db, _| {
                    db.execute(
                        "INSERT OR REPLACE INTO meta VALUES ('durability', ?)",
                        [[version]],
                    )?;
                    Ok(())
                })
                .unwrap();
            let work = store.take_work();
            assert!(work.syncs > 0, "{work:?}");
            #[cfg(target_os = "macos")]
            assert_eq!(work.full_syncs, work.syncs, "{work:?}");
            store.reset_wal().unwrap();
            let checkpoint_work = store.take_checkpoint_work().unwrap();
            assert!(checkpoint_work.syncs > 0, "{checkpoint_work:?}");
            #[cfg(target_os = "macos")]
            assert!(checkpoint_work.full_syncs > 0, "{checkpoint_work:?}");
            store.park().unwrap();
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn t_store_7_commit_fails_if_fullfsync_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("failed-fullfsync");
        let mut store = Store::open(&path).unwrap();
        let write = |store: &mut Store, value: &str| {
            store.transact(|db, _| {
                db.execute(
                    "INSERT OR REPLACE INTO meta VALUES ('durability', ?)",
                    [value],
                )?;
                Ok(())
            })
        };
        let read = |db: &Database| {
            db.query("SELECT v FROM meta WHERE k = 'durability'", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
        };
        write(&mut store, "before").unwrap();
        store.take_work();
        let error = probe::with_failed_fullfsync(probe::FullSyncFailure::Commit, || {
            write(&mut store, "failed")
        })
        .unwrap_err();
        assert!(
            matches!(error, Error::Sqlite(rusqlite::Error::SqliteFailure(error, _))
            if error.extended_code == rusqlite::ffi::SQLITE_IOERR_FSYNC)
        );
        let work = store.take_work();
        assert_eq!(work.syncs, 1, "{work:?}");
        assert_eq!(work.full_syncs, 1, "{work:?}");
        assert_eq!(work.transactions, 0, "{work:?}");
        assert_eq!(read(&store.db), ["before"]);

        // Keep the WAL through close so reopening rebuilds the index from it.
        let mut reader = store.reader().unwrap();
        reader
            .db
            .db
            .set_db_config(
                rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
                true,
            )
            .unwrap();
        reader
            .read(|snapshot| {
                drop(store);
                assert_eq!(read(snapshot.db), ["before"]);
                Ok(())
            })
            .unwrap();
        drop(reader);
        std::fs::remove_file(dir.path().join("failed-fullfsync-shm")).unwrap();
        let reopened = Store::open(&path).unwrap();
        assert_eq!(read(&reopened.db), ["before"]);
    }

    /// A store with rows whose last byte tells which write they come from.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn scattered(path: &Path) -> Store {
        let store = Store::open_locked(path, None, true).unwrap();
        store
            .db
            .batch("CREATE TABLE IF NOT EXISTS scattered (n INTEGER PRIMARY KEY, v BLOB)")
            .unwrap();
        store
    }

    /// Writes every `step`th row below `rows`, each in a page of its own.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn fill(store: &mut Store, step: u32, rows: u32, byte: u8) -> Result<()> {
        store.transact_bounded(COMMIT_PAGES, |db, _| {
            db.execute(
                "INSERT OR REPLACE INTO scattered
                 WITH RECURSIVE k(n) AS (VALUES (0) UNION ALL SELECT n + ?1 FROM k WHERE n < ?2)
                 SELECT n, CAST(zeroblob(3000) || char(?3) AS BLOB) FROM k WHERE n < ?2",
                params![step, rows, byte],
            )?;
            Ok(())
        })
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn filled(db: &Database, byte: u8) -> u32 {
        db.query(
            "SELECT count(*) FROM scattered WHERE substr(v, 3001) = CAST(char(?) AS BLOB)",
            [byte],
            |row| row.get(0),
        )
        .unwrap()[0]
    }

    /// Changes the rows in the pages of the database file that end with `byte`.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn lose_rows(path: &Path, page_size: u64, byte: u8, other: u8) {
        use std::os::unix::fs::FileExt;

        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        for page in 1..file.metadata().unwrap().len() / page_size {
            // The last byte of a row is the last one of its page.
            let at = (page + 1) * page_size - 1;
            let mut last = [0];
            file.read_exact_at(&mut last, at).unwrap();
            if last == [byte] {
                file.write_all_at(&[other], at).unwrap();
            }
        }
    }

    /// Opens the database file without its log.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn without_log(path: &Path) -> Store {
        for suffix in ["-wal", "-shm", "-synced"] {
            let log = lock::sidecar(path, suffix);
            if log.exists() {
                std::fs::remove_file(log).unwrap();
            }
        }
        scattered(path)
    }

    /// The kernel reports a failed write once. A portion that passed over the
    /// error would let the next sync succeed without the data.
    #[cfg(target_os = "linux")]
    #[test]
    fn t_store_32_a_large_write_fails_if_the_disk_refuses_a_portion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portions");
        let mut store = scattered(&path);
        let refused = |write: &mut dyn FnMut() -> Result<()>| {
            let error =
                probe::with_failed_fullfsync(probe::FullSyncFailure::Portion, write).unwrap_err();
            assert!(
                matches!(&error, Error::Sqlite(rusqlite::Error::SqliteFailure(error, _))
                if error.extended_code == rusqlite::ffi::SQLITE_IOERR_WRITE),
                "{error:?}"
            );
        };
        // 800 rows need more than one portion of the log.
        refused(&mut || fill(&mut store, 1, 800, b'a'));
        assert_eq!(filled(&store.db, b'a'), 0);
        fill(&mut store, 1, 800, b'a').unwrap();
        store.checkpointer().unwrap().backfill().unwrap();
        // 100 rows fit in one, but lie in more than 32 places of the store.
        probe::with_failed_fullfsync(probe::FullSyncFailure::Portion, || {
            fill(&mut store, 8, 800, b'b')
        })
        .unwrap();
        refused(&mut || store.checkpointer().unwrap().backfill());
        drop(store);
        let store = scattered(&path);
        store.checkpointer().unwrap().backfill().unwrap();
        drop(store);
        let store = without_log(&path);
        assert_eq!(
            [filled(&store.db, b'a'), filled(&store.db, b'b')],
            [700, 100]
        );
    }

    /// SQLite's writes and syncs have to reach the coordination of all spaces.
    #[cfg(target_os = "linux")]
    #[test]
    fn t_store_32_sqlite_writes_in_portions_and_announces_small_commits() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = scattered(&dir.path().join("announced"));
        fill(&mut store, 1, 800, b'a').unwrap();
        store.checkpointer().unwrap().backfill().unwrap();

        let disk = portions::tests::OwnDisk::new();
        // The first commit after a complete copy also syncs a new log header.
        fill(&mut store, 8, 800, b'b').unwrap();
        assert_eq!(disk.counts(), [2, 0]);
        fill(&mut store, 8, 8, b'c').unwrap();
        assert_eq!(disk.counts(), [3, 0]);
        // More than 1 MiB is a large write itself.
        fill(&mut store, 1, 800, b'd').unwrap();
        assert_eq!(disk.counts(), [3, 0]);
        store.checkpointer().unwrap().backfill().unwrap();
        let [_, copied] = disk.counts();
        // 800 pages in one place are 3 MiB.
        assert!((3..=6).contains(&copied), "{copied} portions");

        fill(&mut store, 8, 800, b'e').unwrap();
        let [commits, _] = disk.counts();
        let waited = disk.beside_a_stalled_commit(|| {
            store.checkpointer().unwrap().backfill().unwrap();
        });
        let [after, scattered] = disk.counts();
        assert_eq!(after, commits + 1);
        // 100 places, and those of the indexes above them.
        let portions = u32::try_from(scattered - copied).unwrap();
        assert!((3..=4).contains(&portions), "{portions} portions");
        assert!(waited >= portions::tests::OwnDisk::PATIENCE * portions);

        let waited = disk.beside_a_stalled_commit(|| fill(&mut store, 1, 800, b'f').unwrap());
        assert!(
            waited >= portions::tests::OwnDisk::PATIENCE * 2,
            "{waited:?}"
        );
    }

    /// The kernel can report a page that a copy lost to the next copy, which
    /// starts after the frames of the first.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn t_store_33_after_a_failed_copy_the_whole_log_counts_again() {
        let mut failures = vec![probe::FullSyncFailure::Copy];
        if cfg!(target_os = "linux") {
            failures.push(probe::FullSyncFailure::Portion);
        }
        for failure in failures {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("lost");
            let other = scattered(&dir.path().join("other"));
            let mut store = scattered(&path);
            fill(&mut store, 1, 100, b'a').unwrap();
            let mut before = store.reader().unwrap();
            before
                .read(|snapshot| {
                    filled(snapshot.db, b'a');
                    fill(&mut store, 2, 100, b'b')?;
                    // This copy ends at the snapshot, without a sync of the store.
                    store.checkpointer()?.backfill()
                })
                .unwrap();
            lose_rows(&path, store.page_size, b'a', b'z');
            let count = |reader: &mut Reader| {
                let rows = |snapshot: &Snapshot<'_>| Ok(b"abz".map(|b| filled(snapshot.db, b)));
                reader.read(rows).unwrap()
            };
            assert_eq!(count(&mut before), [0, 50, 50], "{failure:?}");
            store.db.batch("PRAGMA shrink_memory").unwrap();
            assert_eq!(filled(&store.db, b'z'), 50);

            let copy = |store: &Store| store.checkpointer().unwrap().backfill();
            let refused = probe::with_failed_fullfsync(failure, || copy(&store));
            assert!(matches!(refused, Err(Error::Sqlite(_))), "{refused:?}");
            // SQLite shares one page memory between the connections of a process,
            // so another one can take the pages that this one has. It then reads
            // the rows from the log.
            other.db.batch("PRAGMA shrink_memory").unwrap();
            assert_eq!(
                b"abz".map(|byte| filled(&store.db, byte)),
                [50, 50, 0],
                "{failure:?}"
            );
            // The store does not know which pages stayed in memory.
            let refused = fill(&mut store, 100, 100, b'c');
            assert!(
                matches!(refused, Err(Error::CheckpointClosed)),
                "{refused:?}"
            );
            assert!(copy(&store).is_err());
            drop(store);

            // The first reader still has the index of the log open.
            let mut store = scattered(&path);
            assert_eq!(
                count(&mut store.reader().unwrap()),
                [50, 50, 0],
                "{failure:?}"
            );
            fill(&mut store, 100, 100, b'c').unwrap();
            copy(&store).unwrap();
            drop((before, store));
            let store = without_log(&path);
            assert_eq!(
                b"abc".map(|byte| filled(&store.db, byte)),
                [50, 49, 1],
                "{failure:?}"
            );
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn t_store_7_commit_outcome_is_indeterminate_if_wal_cleanup_fails() {
        for failure in [
            probe::FullSyncFailure::CommitAndCleanup,
            probe::FullSyncFailure::CommitAndCleanupSync,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = Store::open(dir.path().join("unconfirmed-abort")).unwrap();
            write_position(&mut store, 1).unwrap();
            store.take_work();

            let error = probe::with_failed_fullfsync(failure, || write_position(&mut store, 2))
                .unwrap_err();
            assert!(
                matches!(error, Error::CommitOutcomeIndeterminate),
                "{failure:?}: {error:?}"
            );
            assert_eq!(store.take_work().transactions, 0, "{failure:?}");
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn t_store_13_commit_outcome_is_indeterminate_if_its_record_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unrecorded");
        let mut store = Store::open_locked(&path, None, true).unwrap();
        write_position(&mut store, 1).unwrap();
        let error = probe::with_failed_fullfsync(probe::FullSyncFailure::SyncedRecord, || {
            write_position(&mut store, 2)
        })
        .unwrap_err();
        assert!(
            matches!(error, Error::CommitOutcomeIndeterminate),
            "{error:?}"
        );
        drop(store);
        // The commit reached the disk before its record failed.
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.reader().unwrap().read(read_position).unwrap(),
            [2_u64.to_le_bytes()]
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn t_store_13_a_checkpoint_syncs_the_record_and_a_commit_only_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recorded");
        let mut store = Store::open(&path).unwrap();
        write_position(&mut store, 1).unwrap();
        store.take_work();
        let record = lock::sidecar(&path, "-synced");
        let before = std::fs::read(&record).unwrap();
        write_position(&mut store, 2).unwrap();
        assert_ne!(std::fs::read(&record).unwrap(), before);
        assert_eq!(store.take_work().syncs, 1);
        let syncs = |store: &Store| {
            store.take_checkpoint_work().unwrap();
            store.checkpointer().unwrap().backfill().unwrap();
            store.take_checkpoint_work().unwrap().syncs
        };
        // The WAL, the record, and the database file.
        assert_eq!(syncs(&store), 3);
        assert_eq!(syncs(&store), 0);
        std::fs::remove_file(record).unwrap();
        write_position(&mut store, 3).unwrap();
        assert_eq!(syncs(&store), 2);
    }

    #[test]
    fn t_store_8_commits_511_pages_and_one_padding_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("padding");
        // SQLite's unix VFS configures powersafe overwrite from the URI.
        let uri = format!("file:{}?psow=0", path.display());
        let db = Database::open(
            Path::new(&uri),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        db.batch(
            "PRAGMA page_size = 4096;
             PRAGMA powersafe_overwrite = 0;
             PRAGMA cache_spill = OFF;
             PRAGMA journal_mode = WAL;
             CREATE TABLE payload (bytes BLOB);
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
        let length = 509 * (4096 - 4) + 1000;
        transaction(&db, 4096, |db| {
            // The insertion dirties 509 overflow pages, the table leaf, and
            // the database header. The final frame is repeated for padding.
            db.execute("INSERT INTO payload VALUES (zeroblob(?))", [length])?;
            Ok(())
        })
        .unwrap();
        let wal = std::fs::read(dir.path().join("padding-wal")).unwrap();
        let frame = 4096 + WAL_FRAME_HEADER as usize;
        let header = WAL_HEADER as usize;
        assert_eq!(wal.len(), header + 512 * frame);
        let commit = header + 510 * frame;
        let padding = commit + frame;
        assert_ne!(&wal[commit + 4..commit + 8], &[0; 4]);
        assert_eq!(&wal[commit..commit + 8], &wal[padding..padding + 8]);
        assert_eq!(
            &wal[commit + WAL_FRAME_HEADER as usize..padding],
            &wal[padding + WAL_FRAME_HEADER as usize..],
        );
        let reader = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            reader
                .query_row("SELECT length(bytes) FROM payload", [], |row| row
                    .get::<_, i32>(0))
                .unwrap(),
            length
        );
    }

    /// A log of this length has no room for a small transaction.
    const NO_ROOM: u32 = WAL_PAGE_BOUND as u32 - WAL_BATCH_FRAMES as u32;

    fn write_position(store: &mut Store, position: u64) -> Result<()> {
        store.transact(|db, _| {
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES ('position', ?)",
                [position.to_le_bytes()],
            )?;
            Ok(())
        })
    }

    fn read_position(snapshot: &Snapshot<'_>) -> Result<Vec<[u8; 8]>> {
        snapshot
            .db
            .query("SELECT v FROM meta WHERE k = 'position'", [], |row| {
                row.get(0)
            })
    }

    #[test]
    fn projection_reader_borrows_the_writer_membership_and_read_gate() -> Result<()> {
        use crate::{
            events::PrincipalId,
            members::{Role, Subject},
        };
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space"))?;
        let owner = PrincipalId([1; 32]);
        store.set_member(Subject::Principal(owner), Some(Role::Owner))?;
        write_position(&mut store, 1)?;
        {
            let reader = store.projection_reader()?;
            assert_eq!(
                reader.store().members().me(owner),
                store.members().me(owner)
            );
            assert_eq!(reader.store().read(read_position)?, [1_u64.to_le_bytes()]);
            store.finish_projection(reader);
        }
        write_position(&mut store, 2)?;
        let reused = store.projection_reader()?;
        assert_eq!(reused.store().read(read_position)?, [2_u64.to_le_bytes()]);
        reused.store().take_work();
        assert_eq!(
            reused.store().read_projection(read_position)?,
            [2_u64.to_le_bytes()]
        );
        assert_eq!(reused.store().take_work().rows_read, 1);
        store.finish_projection(reused);
        store.require_closed_readers()?;
        assert_eq!(store.read(read_position)?, [2_u64.to_le_bytes()]);
        assert_eq!(
            store.read(|snapshot| snapshot.me(owner))?,
            store.members().me(owner)
        );
        Ok(())
    }

    #[test]
    fn membership_stays_at_the_pinned_position_across_a_concurrent_grant() -> Result<()> {
        use crate::{
            events::PrincipalId,
            members::{Role, Subject},
        };
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space"))?;
        let actor = PrincipalId([2; 32]);
        store.set_member(Subject::Principal(PrincipalId([1; 32])), Some(Role::Owner))?;
        store.set_member(Subject::Everyone, Some(Role::Reader))?;
        let mut reader = store.reader()?;
        let old = store.members().me(actor);
        reader.read(|snapshot| {
            let position = snapshot.image_positions()?;
            std::thread::scope(|scope| {
                scope
                    .spawn(|| store.set_member(Subject::Principal(actor), Some(Role::Writer)))
                    .join()
                    .unwrap()
            })?;
            assert_ne!(old, store.members().me(actor));
            assert_eq!(snapshot.me(actor)?, old);
            assert_eq!(snapshot.image_positions()?, position);
            Ok(())
        })?;
        assert_eq!(
            reader.read(|snapshot| snapshot.me(actor))?,
            store.members().me(actor)
        );
        Ok(())
    }

    #[test]
    fn reused_readers_release_snapshots_on_success_and_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("reuse")).unwrap();
        write_position(&mut store, 1).unwrap();
        store
            .read(|outer| {
                outer.db().run(|db| {
                    db.pragma_update(None, "mmap_size", 256 * 1024 * 1024)?;
                    Ok(())
                })?;
                assert_eq!(read_position(outer)?, store.read(read_position)?);
                Ok(())
            })
            .unwrap();
        let mapping = store
            .idle_reader
            .borrow()
            .as_ref()
            .unwrap()
            .db
            .query("PRAGMA mmap_size", [], |row| row.get::<_, u64>(0))
            .unwrap();
        assert_eq!(mapping, [0]);
        write_position(&mut store, 2).unwrap();
        assert_eq!(store.read(read_position).unwrap(), [2_u64.to_le_bytes()]);
        let failed: Result<()> = store.read(|_| Err(Error::Format("Failed read")));
        assert!(failed.is_err());
        assert!(store.idle_reader.borrow().is_none());
        assert_eq!(store.read(read_position).unwrap(), [2_u64.to_le_bytes()]);
        store.park().unwrap();
    }

    #[test]
    fn t_store_8_drains_readers_that_overlap_the_high_water_crossing() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("drain")).unwrap();
        write_position(&mut store, 0).unwrap();
        store.fill_wal_for_test(NO_ROOM).unwrap();
        let before = store.wal_bytes().unwrap();
        let (started, ready) = mpsc::channel();
        thread::scope(|scope| {
            for _ in 0..2 {
                let mut reader = store.reader().unwrap();
                let gate = reader.gate.clone();
                let started = started.clone();
                scope.spawn(move || {
                    reader
                        .read(|snapshot| {
                            assert_eq!(read_position(snapshot)?, [0_u64.to_le_bytes()]);
                            started.send(()).unwrap();
                            gate.wait_for_pause();
                            assert_eq!(read_position(snapshot)?, [0_u64.to_le_bytes()]);
                            Ok(())
                        })
                        .unwrap();
                });
            }
            drop(started);
            for _ in 0..2 {
                ready.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            write_position(&mut store, 9000).unwrap();
            assert!(store.wal_bytes().unwrap() < before);
        });
        assert_eq!(
            store.reader().unwrap().read(read_position).unwrap(),
            [9000_u64.to_le_bytes()],
        );
    }

    #[test]
    fn t_store_8_a_stuck_reader_returns_checkpoint_busy_and_releases_the_pause() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("stuck")).unwrap();
        write_position(&mut store, 0).unwrap();
        let mut stuck = store.reader().unwrap();
        stuck
            .read(|snapshot| {
                store.fill_wal_for_test(NO_ROOM)?;
                let start = Instant::now();
                let result = write_position(&mut store, 9000);
                assert!(matches!(result, Err(Error::CheckpointBusy)), "{result:?}");
                assert!(start.elapsed() < Duration::from_secs(35));
                assert!(!store.readers.is_paused());
                assert_eq!(read_position(snapshot)?, [0_u64.to_le_bytes()]);
                Ok(())
            })
            .unwrap();
        write_position(&mut store, 9001).unwrap();
        assert_eq!(stuck.read(read_position).unwrap(), [9001_u64.to_le_bytes()]);
    }

    fn write_pages(store: &mut Store, frames: i32, pages: u64) -> Result<()> {
        let bytes = store.page_size * pages;
        store.transact_bounded(frames, |db, _| {
            db.execute(
                "INSERT OR REPLACE INTO meta VALUES ('test/pages', randomblob(?))",
                [bytes],
            )?;
            Ok(())
        })
    }

    /// Prepares a read that a commit can end and that never ends by itself.
    fn read_forever(store: &Store) -> impl FnOnce(&mpsc::Sender<()>) -> Result<()> + use<> {
        let mut reader = store.reader().unwrap();
        reader.let_commits_end(true);
        move |started| {
            reader.read(|snapshot| {
                read_position(snapshot)?;
                started.send(()).unwrap();
                let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n)
                               SELECT count(*) FROM n";
                // An evaluation can also take an error of the store for a gap.
                let _ = snapshot.db.query(endless, [], |_| Ok(()));
                Ok(())
            })
        }
    }

    #[test]
    fn t_store_36_a_parked_reader_defers_an_optional_reset_but_allows_a_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space");
        let mut store = Store::open(&path)?;
        write_position(&mut store, 0)?;
        let parked = ParkedRead::open(&path)?;
        write_position(&mut store, 1)?;
        assert!(matches!(store.reset_wal(), Err(Error::CheckpointBusy)));
        write_position(&mut store, 2)?;
        assert_eq!(read_position(&parked.snapshot())?, [0_u64.to_le_bytes()]);
        drop(parked);
        store.reset_wal()?;
        assert_eq!(store.read(read_position)?, [2_u64.to_le_bytes()]);
        Ok(())
    }

    #[test]
    fn t_store_36_a_small_commit_goes_through_while_reads_keep_a_log_full() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        let (mut first, mut second) = (store.reader().unwrap(), store.reader().unwrap());
        first
            .read(|first| {
                read_position(first)?;
                second.read(|second| {
                    read_position(second)?;
                    store.fill_wal_for_test(HIGH_WATER_PAGES + 1)?;
                    assert!(store.wal_bytes()? > store.wal_length(HIGH_WATER_PAGES));
                    write_position(&mut store, 1)?;
                    assert!(store.wal_bytes()? <= store.wal_length(WAL_PAGE_BOUND as u32));
                    assert!(!store.readers.is_paused());
                    assert_eq!(read_position(first)?, [0_u64.to_le_bytes()]);
                    assert_eq!(read_position(second)?, [0_u64.to_le_bytes()]);
                    Ok(())
                })
            })
            .unwrap();
        // With no read in the way, the next one empties the log.
        store.take_checkpoint_work().unwrap();
        write_position(&mut store, 2).unwrap();
        assert!(store.wal_bytes().unwrap() < store.wal_length(HIGH_WATER_PAGES));
        assert_eq!(first.read(read_position).unwrap(), [2_u64.to_le_bytes()]);
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn t_store_36_a_commit_ends_a_long_read_before_the_log_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        store.fill_wal_for_test(END_READS_PAGES).unwrap();
        // Each statement is too short to ask while it runs.
        let mut reader = store.reader().unwrap();
        reader.let_commits_end(true);
        reader.set_checkpoint_timeout_for_test(Duration::ZERO);
        let (started, ready) = mpsc::channel();
        thread::scope(|scope| {
            let read = scope.spawn(move || {
                reader.read(|snapshot| {
                    read_position(snapshot)?;
                    started.send(()).unwrap();
                    while read_position(snapshot).is_ok() {}
                    Ok(())
                })
            });
            ready.recv().unwrap();
            write_position(&mut store, 1).unwrap();
            let ended = read.join().unwrap();
            assert!(matches!(ended, Err(Error::ReadEnded)), "{ended:?}");
        });
        assert!(store.wal_bytes().unwrap() < store.wal_length(HIGH_WATER_PAGES));
    }

    #[test]
    fn t_store_36_a_commit_without_room_ends_the_long_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        for (length, frames, pages) in [
            (NO_ROOM, WAL_BATCH_FRAMES, 1),
            (HIGH_WATER_PAGES, COMMIT_PAGES, 1000),
        ] {
            store.fill_wal_for_test(length).unwrap();
            let read = read_forever(&store);
            let (started, ready) = mpsc::channel();
            thread::scope(|scope| {
                let read = scope.spawn(move || read(&started));
                ready.recv().unwrap();
                write_pages(&mut store, frames, pages).unwrap();
                let ended = read.join().unwrap();
                assert!(matches!(ended, Err(Error::ReadEnded)), "{ended:?}");
            });
            assert!(store.wal_bytes().unwrap() < store.wal_length(HIGH_WATER_PAGES));
        }
    }

    #[test]
    fn t_store_36_a_commit_over_its_budget_does_not_pass_the_bound_of_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        let mut reader = store.reader().unwrap();
        let pages = WAL_BATCH_FRAMES as u64 + 100;
        reader
            .read(|snapshot| {
                read_position(snapshot)?;
                store.fill_wal_for_test(NO_ROOM - WAL_BATCH_FRAMES as u32)?;
                let refused = write_pages(&mut store, WAL_BATCH_FRAMES, pages);
                assert!(matches!(refused, Err(Error::WalBudgetExceeded)));
                assert!(store.wal_bytes()? <= store.wal_bound_bytes());
                Ok(())
            })
            .unwrap();
        // The second try of such a commit may write more, and finds the log full.
        write_pages(&mut store, COMMIT_PAGES, pages).unwrap();
        assert!(store.wal_bytes().unwrap() < store.wal_length(HIGH_WATER_PAGES));
    }

    #[test]
    fn t_store_36_an_ended_read_gets_through_beside_commits_that_do_not_stop() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        let first = read_forever(&store);
        let mut second = store.reader().unwrap();
        let gate = second.gate.clone();
        let commits = std::sync::atomic::AtomicU64::new(0);
        let (started, ready) = mpsc::channel();
        thread::scope(|scope| {
            let read = scope.spawn(|| {
                assert!(matches!(first(&started), Err(Error::ReadEnded)));
                second
                    .read(|snapshot| {
                        let position = read_position(snapshot)?;
                        let before = commits.load(Ordering::Relaxed);
                        while commits.load(Ordering::Relaxed) == before && !gate.is_paused() {
                            thread::yield_now();
                        }
                        assert_eq!(read_position(snapshot)?, position);
                        Ok(())
                    })
                    .unwrap();
            });
            ready.recv().unwrap();
            store.fill_wal_for_test(HIGH_WATER_PAGES).unwrap();
            while !read.is_finished() {
                write_pages(&mut store, WAL_BATCH_FRAMES, WAL_BATCH_FRAMES as u64 / 2).unwrap();
                assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
                commits.fetch_add(1, Ordering::Relaxed);
            }
            read.join().unwrap();
        });
    }

    /// The second read would otherwise wait for the commit, and the commit for
    /// the first.
    #[test]
    fn t_store_36_a_read_inside_of_one_that_has_to_end_does_not_wait() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        let (mut outer, mut inner) = (store.reader().unwrap(), store.reader().unwrap());
        outer.let_commits_end(true);
        let gate = outer.gate.clone();
        let outer = RefCell::new(outer);
        store.fill_wal_for_test(NO_ROOM).unwrap();
        let (started, ready) = mpsc::channel();
        thread::scope(|scope| {
            let read = scope.spawn(move || {
                Reader::with_snapshot(&outer, 0, || {
                    outer.borrow_mut().read(read_position).unwrap();
                    started.send(()).unwrap();
                    gate.wait_for_pause();
                    assert!(inner.read(read_position).is_err());
                })
            });
            ready.recv().unwrap();
            write_position(&mut store, 1).unwrap();
            assert!(matches!(read.join().unwrap(), Err(Error::ReadEnded)));
        });
    }

    #[test]
    fn t_store_36_work_that_can_wait_neither_ends_a_long_read_nor_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        write_position(&mut store, 0).unwrap();
        let mut reader = store.reader().unwrap();
        reader.let_commits_end(true);
        let (sender, ended) = mpsc::channel::<()>();
        reader
            .read(|snapshot| {
                read_position(snapshot)?;
                assert!(store.is_read());
                assert!(store.after_long_reads(move || {
                    let _ = &sender;
                    true
                }));
                assert!(matches!(store.reset_wal(), Err(Error::CheckpointBusy)));
                assert_eq!(ended.try_recv(), Err(mpsc::TryRecvError::Empty));
                Ok(())
            })
            .unwrap();
        assert_eq!(ended.recv(), Err(mpsc::RecvError));
        assert!(!store.is_read() && !store.after_long_reads(|| true));
        store.reset_wal().unwrap();
    }
}
