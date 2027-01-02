//! Materialized execution state local to the single writer thread.

use super::*;
use commonfabric_core_exec::{RowKey, World};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{image, sequencer::RowKey as StoredKey};
use std::{collections::HashMap, rc::Rc};
use tokio::sync::{Semaphore, SemaphorePermit};

#[cfg(test)]
thread_local! {
    pub(super) static EXPIRED_PER_BATCH: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    static DECODER_THREADS: Arc<DecoderThreads> = Default::default();
    static READER_THREADS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
}

#[cfg(test)]
type DecoderThreads = std::sync::Mutex<std::collections::HashSet<std::thread::ThreadId>>;

#[cfg(test)]
fn observe_decoder(
    ids: &DecoderThreads,
    loader: std::thread::ThreadId,
    batch: &binding::ScanBatch<'_>,
) {
    let current = std::thread::current().id();
    if current != loader && matches!(batch, binding::ScanBatch::Rows(_)) {
        ids.lock().unwrap().insert(current);
    }
}

// A dormant reader can outlive any number of inserts and deletes.
const MAX_DIRTY_ROWS: usize = 1024;
// All viewers share one allowance for ordinary projections.
const MAX_CACHED_PROJECTION_BYTES: usize = 16 * 1024 * 1024;
const MAX_CACHED_PROJECTION_ROWS: usize = 24_576;
const MAX_CACHED_PROJECTIONS: usize = 8;
// Larger projections reserve their bytes. All spaces and workers compete for
// the same bytes without waiting for permits.
const MAX_ACTIVE_ROWS: usize = 49_152;
const MAX_ACTIVE_BYTES: usize = 128 * 1024 * 1024;
const ACTIVE_BUDGET: usize = 2 * MAX_ACTIVE_BYTES;
static ACTIVE_BYTES: Semaphore = Semaphore::const_new(ACTIVE_BUDGET);
// Projections without a subscription have an allowance of their own, so that
// they never take room from a reader with an open page. It holds five copies
// of a board with 29,000 rows, which take 91 MB each.
const DORMANT_BUDGET: usize = 512 * 1024 * 1024;
#[cfg(not(test))]
static DORMANT_BYTES: Semaphore = Semaphore::const_new(DORMANT_BUDGET);

#[cfg(not(test))]
fn dormant_bytes() -> &'static Semaphore {
    &DORMANT_BYTES
}

/// Each test thread has an allowance of its own, so that a test can fill it.
#[cfg(test)]
fn dormant_bytes() -> &'static Semaphore {
    thread_local! {
        static BYTES: &'static Semaphore =
            Box::leak(Box::new(Semaphore::const_new(DORMANT_BUDGET)));
    }
    BYTES.with(|bytes| *bytes)
}

type Viewer = (LineageId, [u8; 32], [u8; 32]);

#[derive(Default)]
pub struct Worlds {
    pub(super) windows: std::collections::VecDeque<super::window::Page>,
    pub(super) uploads: BTreeMap<u64, (commonfabric_core_exec::Datum, LabelDictionary)>,
    pub(super) batch: collaborative::Batch,
    /// The labels that the last event of the writer needs and the space lacks.
    pub(super) new_classes: Vec<commonfabric_core_kernel::FactoredLabel>,
    pub(super) active: BTreeMap<(SessionId, u32), Viewer>,
    entries: BTreeMap<(Viewer, Option<SessionId>), Box<Projection>>,
    clock: u64,
    touched: BTreeSet<StoredKey>,
    /// The rows written since the editor streams were read, or `None` if this
    /// state has not followed every batch since then.
    unread: Option<BTreeSet<StoredKey>>,
}

// Each reader checks visibility and references and builds a disposable
// execution world from the stored rows.
// An edit rebuilds the projection or updates the activated list and its
// stored rows together. A loaded relation takes its rows from the root.
#[derive(Default)]
pub(super) struct PageRows {
    rows: BTreeMap<StoredKey, image::Row>,
    bytes: usize,
}

/// Decoded storage rows for the last instance that received an event. No
/// reader's authority, role bindings, expiry decision or session values survive
/// the turn. The image still selects the live slots for each projection.
#[derive(Default)]
pub(crate) struct EventRows {
    head: Option<EventHead>,
    rows: PageRows,
}

#[derive(PartialEq)]
struct EventHead {
    instance: [u8; 32],
    plan: PlanHash,
    unlogged: u64,
    generation: u64,
    batch: u64,
}

impl EventRows {
    /// A different writer, a restore or an update can change the meaning of
    /// any field or label number without a corresponding row change.
    pub(crate) fn begin(
        &mut self,
        instance: [u8; 32],
        plan: PlanHash,
        unlogged: u64,
        at: &image::Positions,
    ) {
        let head = EventHead {
            instance,
            plan,
            unlogged,
            generation: at.generation,
            batch: at.batch,
        };
        if self.head.as_ref() != Some(&head) {
            self.rows = PageRows::default();
            self.head = Some(head);
        }
    }

    pub(crate) fn committed(&mut self, report: &BatchReport) {
        let Some(head) = &mut self.head else { return };
        if report.wal_retried
            || !report.removed.is_empty()
            || head.generation != report.durable.generation
            || head.batch.checked_add(1) != Some(report.durable.batch)
        {
            *self = Self::default();
            return;
        }
        for &key in &report.changed {
            self.rows.forget(key);
        }
        head.batch = report.durable.batch;
    }

    /// Only a raw image row can be reused. Its labels are resolved again
    /// with the dictionary of this event.
    pub(crate) fn read(
        &mut self,
        relation: RelationKey,
        header: &image::Row,
        load: impl FnOnce() -> Option<image::Row>,
    ) -> Option<image::Row> {
        let key = (relation, header.id);
        if let Some(row) = self.rows.rows.get(&key)
            && row.owner == header.owner
            && row.partition == header.partition
            && row.version == header.version
        {
            return Some(row.clone());
        }
        self.rows.forget(key);
        let row = load()?;
        self.rows.remember_up_to(
            key,
            &row,
            MAX_CACHED_PROJECTION_ROWS,
            MAX_CACHED_PROJECTION_BYTES,
        );
        Some(row)
    }
}

/// One bounded set of durable candidates at the release's exact head.
/// It carries no reader's clearance, policy or execution state.
pub(super) struct ReleasedPage {
    head: (u64, u64),
    relation: RelationKey,
    owner: [u8; 32],
    count: usize,
    prefix: Option<Prefix>,
    pages: PageRows,
}

/// The facts of a single inspection. They stay with its projection until
/// the sequencer can establish that an edit preserves them.
#[derive(Clone)]
pub(super) struct Prefix {
    relation: RelationKey,
    plan: PlanHash,
    writer: (u64, i64),
    time: u64,
    seek: Option<commonfabric_core_exec::eval::indexed::InstancePrefix>,
}

impl Prefix {
    // SQLite data versions are comparable only on the same connection.
    // The store numbers its writer again on every unlogged row change.
    fn writer(store: &Store) -> Option<(u64, i64)> {
        Some((
            store.unlogged_row_writes(),
            store.plan_cache_position().ok()?.2,
        ))
    }

    fn unchanged(&self, store: &Store, relation: RelationKey) -> Option<Self> {
        if self.relation != relation || self.writer != Self::writer(store)? {
            return None;
        }
        let index = self.seek.as_ref()?.index();
        // The caller has compared every header, including occurrence,
        // ownership, all labels and the visibility of every index.
        let indexes = store.image_indexes(relation).ok()?;
        indexes
            .get(&index)?
            .iter()
            .all(|k| !matches!(k.column, image::OrderColumn::Field(_)))
            .then(|| self.clone())
    }
}

impl ReleasedPage {
    pub(super) fn prefix(
        &self,
        plan: PlanHash,
        time: u64,
    ) -> Option<&commonfabric_core_exec::eval::indexed::InstancePrefix> {
        let proof = self.prefix.as_ref()?;
        (proof.plan == plan && proof.time <= time).then_some(())?;
        proof.seek.as_ref()
    }

    pub(super) fn at(&self, root: &image::Root, k: RelationKey, owner: &[u8; 32]) -> bool {
        let pos = root.positions();
        self.head == (pos.generation, pos.batch) && self.relation == k && &self.owner == owner
    }

    pub(super) fn count(&self) -> usize {
        self.count
    }
}

impl PageRows {
    pub(super) const LIMIT: usize = 256;
    const BYTES: usize = 1024 * 1024;

    /// Reads candidates from the same sequenced image as the rest of the
    /// projection. A relation that the writer has loaded is complete, so
    /// each viewer can use it without keeping a separate copy of the row.
    pub(super) fn get(
        &mut self,
        root: &image::Root,
        snapshot: &binding::Snapshot,
        relation: RelationKey,
        id: &[u8; 32],
    ) -> binding::Result<Option<image::Row>> {
        if let Some(source) = root.relation(relation) {
            let Some(slot) = source.slot(id) else {
                return Ok(None);
            };
            return source
                .unindexed_row(slot)
                .map(Some)
                .ok_or(binding::Error::Format("Unreadable window row"));
        }
        let key = (relation, *id);
        if let Some(row) = self.rows.get(&key) {
            return Ok(Some(row.clone()));
        }
        let Some(stored) = snapshot.get(relation, id)? else {
            return Ok(None);
        };
        let row = image::Row::from(stored);
        self.remember(key, &row);
        Ok(Some(row))
    }

    // A small record still allocates a tree node. Include that allowance
    // even inside arrays, and count optional upload evidence on blob handles.
    fn value_bytes(value: &Stored) -> usize {
        match value {
            Stored::Record(fields) => {
                size_of::<Stored>()
                    + if fields.is_empty() {
                        0
                    } else {
                        1024 + 128 * fields.len()
                    }
                    + fields.values().map(Self::value_bytes).sum::<usize>()
            }
            Stored::Array(items) => {
                size_of::<Stored>()
                    + items
                        .iter()
                        .map(|v| {
                            v.as_ref()
                                .map_or(size_of::<Option<Stored>>(), Self::value_bytes)
                        })
                        .sum::<usize>()
            }
            Stored::Union(_, Some(v)) => size_of::<Stored>() + Self::value_bytes(v),
            Stored::Blob(blob) => {
                value.decoded_bytes() + blob.upload.as_deref().map_or(0, std::mem::size_of_val)
            }
            _ => value.decoded_bytes(),
        }
    }

    // Include map slots, labels, occurrence keys and external payloads.
    // Cloning the occurrence key keeps only its used bytes.
    fn cost(row: &image::Row) -> usize {
        2 * size_of::<(StoredKey, image::Row)>()
            + row.occurrence.as_ref().map_or(0, Vec::len)
            + 128
                * (row.fields.len()
                    + row.field_labels.len()
                    + row.reference_labels.len()
                    + row.visibility.len())
            + row.fields.values().map(Self::value_bytes).sum::<usize>()
    }

    fn forget(&mut self, key: StoredKey) {
        if let Some(row) = self.rows.remove(&key) {
            self.bytes -= Self::cost(&row);
        }
    }

    pub(super) fn read_page(
        &mut self,
        root: &image::Root,
        snapshot: &binding::Snapshot,
        shared: Option<&ReleasedPage>,
        relation: RelationKey,
        id: &[u8; 32],
    ) -> binding::Result<Option<image::Row>> {
        let key = (relation, *id);
        if let Some(row) = shared.and_then(|p| p.pages.rows.get(&key)) {
            self.remember(key, row);
            return Ok(Some(row.clone()));
        }
        self.get(root, snapshot, relation, id)
    }

    fn remember(&mut self, key: StoredKey, row: &image::Row) {
        self.remember_up_to(key, row, Self::LIMIT, Self::BYTES);
    }

    fn remember_up_to(&mut self, key: StoredKey, row: &image::Row, count: usize, bytes: usize) {
        if self.rows.len() < count && !self.rows.contains_key(&key) {
            let cost = Self::cost(row);
            if self.bytes + cost <= bytes {
                self.bytes += cost;
                self.rows.insert(key, row.clone());
            }
        }
    }
}

/// The label classes that each decoded row uses. `check_local` checks every
/// class of a projection, so a class has to leave the projection together with
/// its last row. Most rows use one of a few sets of classes, so the rows share
/// the sets. `sets` has the number of rows of each set, and `classes` has the
/// number of sets of each class.
#[derive(Default)]
struct ClassUses {
    rows: HashMap<[u8; 32], Rc<[u32]>>,
    sets: BTreeMap<Rc<[u32]>, usize>,
    classes: BTreeMap<u32, usize>,
    scratch: Vec<u32>,
}

impl ClassUses {
    fn record(&mut self, row: &image::Row) {
        self.scratch.clear();
        self.scratch.extend(row_classes(row));
        if self.scratch.is_empty() {
            self.release(&row.id);
            return;
        }
        self.scratch.sort_unstable();
        self.scratch.dedup();
        let set = match self.sets.get_key_value(&self.scratch[..]) {
            Some((set, _)) => set.clone(),
            None => {
                for &class in &self.scratch {
                    *self.classes.entry(class).or_default() += 1;
                }
                Rc::from(&self.scratch[..])
            }
        };
        *self.sets.entry(set.clone()).or_default() += 1;
        if let Some(old) = self.rows.insert(row.id, set) {
            self.leave(&old);
        }
    }

    /// Removes a row, and returns the classes that no other row uses.
    fn release(&mut self, id: &[u8; 32]) -> Vec<u32> {
        match self.rows.remove(id) {
            Some(set) => self.leave(&set),
            None => vec![],
        }
    }

    fn leave(&mut self, set: &[u32]) -> Vec<u32> {
        let count = self.sets.get_mut(set).expect("counted set");
        *count -= 1;
        if *count > 0 {
            return vec![];
        }
        self.sets.remove(set);
        let mut unused = set.to_vec();
        unused.retain(|class| {
            let count = self.classes.get_mut(class).expect("counted class");
            *count -= 1;
            let last = *count == 0;
            if last {
                self.classes.remove(class);
            }
            last
        });
        unused
    }

    fn bytes(&self) -> usize {
        // Include an allowance for the empty slots of the table and for the
        // tree nodes.
        self.rows.capacity() * 64
            + self.scratch.capacity() * size_of::<u32>()
            + self.classes.len() * 128
            + self
                .sets
                .keys()
                .map(|set| 128 + size_of_val(&**set))
                .sum::<usize>()
    }
}

#[derive(Default)]
pub(super) struct Projection {
    pub(super) pages: PageRows,
    pub instance: [u8; 32],
    session: Option<SessionId>,
    answers: Option<AnswerReaders>,
    last_use: u64,
    retained_bytes: usize,
    reservation: Option<SemaphorePermit<'static>>,
    // The reservation is from the allowance for readers without a subscription.
    dormant: bool,
    pub history: collaborative::History,
    pub world: World,
    pub dictionary: LabelDictionary,
    pub classes: BTreeMap<u32, TimedLabel>,
    /// The classes of the states of calls, and, for a plan with calls, the
    /// classes of everything else.
    pub(super) states: BTreeMap<RowKey, calls::Classes>,
    others: BTreeSet<u32>,
    pub(super) loaded: BTreeSet<RelationId>,
    // Complete for this reader only. No partial window belongs in this set.
    pub(super) activated: BTreeSet<RelationId>,
    pub(super) inspected: BTreeMap<RelationId, usize>,
    pub(super) prefix: Option<Prefix>,
    references: BTreeMap<[u8; 32], RelationId>,
    /// The decoded rows of a load whose references `settle` still checks.
    unsettled: client::Unsettled,
    /// The label classes of the existence of all rows decoded so far.
    existence: BTreeSet<u32>,
    /// Whether a decoded row refers to another one.
    refers: bool,
    /// This leaves out the states of calls. A session checks the classes in
    /// `states` for these, and the removal of a state loads the rows again.
    class_uses: ClassUses,
    dirty: BTreeSet<StoredKey>,
    expiry: Option<i64>,
    pub expired: BTreeSet<RelationId>,
    pub head: (u64, u64),
    position: Option<commonfabric_core_kernel::MemoPosition>,
    pub(super) plan: Option<PlanHash>,
    inputs: BrowserPolicy,
    grants: (usize, usize),
    time: u64,
}

pub(super) fn load(store: &Store) -> HostResult<MemoryImage> {
    Ok(MemoryImage::new(store.read(|s| s.image_positions())?))
}

/// Promotes the relations of a verified read or write set, and those that their
/// rows can reference.
pub(super) fn promote(
    dependencies: &engine::Dependencies,
    image: &mut MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    mut relations: BTreeSet<RelationId>,
) -> HostResult<()> {
    demand::include_targets(plan, &mut relations);
    promote_with(dependencies, image, store, plan, relations, None, None).map(|_| ())
}

/// Promotes exactly these relations and returns the work of it.
pub(super) fn promote_counted(
    dependencies: &engine::Dependencies,
    image: &mut MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    relations: BTreeSet<RelationId>,
) -> HostResult<binding::Work> {
    let mut work = binding::Work::default();
    promote_with(
        dependencies,
        image,
        store,
        plan,
        relations,
        None,
        Some(&mut work),
    )?;
    Ok(work)
}

pub(super) type Output = (views::Image, BTreeMap<Id, PlanHash>, Option<mounts::Places>);

pub(super) struct Hydration<'a, 'plan> {
    pub worlds: &'a mut Worlds,
    pub query: &'a projection::Read<'a>,
    pub verified: &'a commonfabric_core_exec::VerifiedPlan<'plan>,
    pub demand: &'a mut Demand,
}

/// How many threads load the rows of a plan's relations at most.
pub(crate) fn loaders() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
}

pub(super) fn promote_with(
    dependencies: &engine::Dependencies,
    image: &mut MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    mut relations: BTreeSet<RelationId>,
    hydration: Option<Hydration<'_, '_>>,
    mut record: Option<&mut binding::Work>,
) -> HostResult<Option<Output>> {
    relations.retain(|&r| image.sequenced().relation(key(plan, r)).is_none());
    if relations.is_empty() {
        return Ok(None);
    }
    let arena = image.accounting();

    let mut account = |work| {
        if let Some(target) = record.as_deref_mut() {
            *target += work;
        } else {
            store.add_work(work);
        }
    };
    let parallel = if relations.len() > 1 {
        let (parallel, work) = store.read_counted(|s| {
            for &r in &relations {
                if !s.multiple_ranges(key(plan, r))? {
                    return Ok(false);
                }
            }
            Ok(true)
        })?;
        account(work);
        parallel
    } else {
        false
    };
    let width = if parallel {
        store.readers_for(loaders()).max(1)
    } else {
        1
    };
    let pending = relations.into_iter().collect::<Vec<_>>();
    // A separate projection reads the installed image. Only those rows need
    // their decoded blobs again. A fused projection consumes each batch here.
    let (mut hydration, follow_up) = match hydration {
        Some(h) => {
            let query = h.query;
            let reader = query
                .host
                .reader(query.actor.principal, query.policy.instance);
            // The fused scan has no issuer with which to select private answers.
            if !h.demand.join_responses
                && !columns::private(plan)
                && !reader.selection.scoped()
                // The scan does not know whose state a stored one is.
                && h.demand.calls.is_empty()
                && h.worlds.touched.is_empty()
                && (width == 1 || pending.len() <= width)
            {
                (Some(h), None)
            } else {
                (None, Some((reader, query.policy.time)))
            }
        }
        None => (None, None),
    };
    let reuse = |r, row: &image::Row| {
        follow_up.as_ref().is_some_and(|(reader, time)| {
            row.expiry.is_none_or(|end| end >= 0 && end as u64 >= *time)
                && reader.visible(plan, r, row)
        })
    };
    let principal = hydration.as_ref().map(|h| h.query.actor.principal);
    let batch_size = if width == 1 && hydration.is_some() {
        pending.len()
    } else {
        width
    };
    for batch in pending.chunks(batch_size) {
        let mut scan = hydration
            .as_ref()
            .map(|h| h.begin(plan, image.sequenced(), batch.len()))
            .transpose()?;
        let loaded = if width == 1 || batch.len() == 1 {
            let mut relations = Vec::with_capacity(batch.len());
            for &r in batch {
                let relation = key(plan, r);
                let mut columns = checked(client::storage_columns(plan, r))?;
                columns.indexes = store.image_indexes(relation)?;
                let refs = std::sync::Mutex::new(Vec::new());
                #[cfg(test)]
                let loader = std::thread::current().id();
                #[cfg(test)]
                let decoders = DECODER_THREADS.with(Arc::clone);
                let mut accepted = Ok(());
                let (loaded, work) = store.read_counted(|s| {
                    s.load_inline(
                        &arena,
                        relation,
                        &columns,
                        |row| reuse(r, row),
                        |batch| {
                            #[cfg(test)]
                            observe_decoder(&decoders, loader, &batch);
                            collect_targets(&refs, &batch);
                            #[cfg(test)]
                            if matches!(batch, binding::ScanBatch::Rows(_)) {
                                EXPIRED_PER_BATCH.with_borrow_mut(|counts| counts.push(0));
                            }
                            if let Some(scan) = &mut scan
                                && accepted.is_ok()
                            {
                                let p = scan.query.actor.principal;
                                accepted = scan.accept(Batch::visible(
                                    r,
                                    plan.relations[&r].scope,
                                    p,
                                    batch,
                                ));
                            }
                        },
                    )
                })?;
                accepted?;
                relations.push((
                    relation,
                    loaded,
                    refs.into_inner().expect("load handles"),
                    work,
                ));
            }
            relations
        } else {
            std::thread::scope(|scope| -> HostResult<_> {
                let mut tasks = Vec::new();
                // Bound the backlog when the writer decodes visible values
                // more slowly than the snapshot readers produce them.
                let (tx, rx) = std::sync::mpsc::sync_channel(width);
                for &r in batch {
                    let relation = key(plan, r);
                    let mut columns = checked(client::storage_columns(plan, r))?;
                    columns.indexes = store.image_indexes(relation)?;
                    let mut reader = store.relation_reader()?;
                    let tx = tx.clone();
                    let arena = &arena;
                    let asked = binding::asked();
                    let visibility = plan.relations[&r].scope;
                    #[cfg(test)]
                    READER_THREADS.set(READER_THREADS.get() + 1);
                    #[cfg(test)]
                    let decoders = DECODER_THREADS.with(Arc::clone);
                    tasks.push(std::thread::Builder::new().spawn_scoped(scope, move || {
                        let refs = std::sync::Mutex::new(Vec::new());
                        #[cfg(test)]
                        let loader = std::thread::current().id();
                        let load = || {
                            reader.load_relation(
                                arena,
                                relation,
                                &columns,
                                |row| reuse(r, row),
                                |batch| {
                                    #[cfg(test)]
                                    observe_decoder(&decoders, loader, &batch);
                                    collect_targets(&refs, &batch);
                                    if let Some(p) = principal {
                                        let message = Batch::visible(r, visibility, p, batch);
                                        let _ = tx.send(message);
                                    }
                                },
                            )
                        };
                        let loaded = asked.during(load)?;
                        Ok::<_, binding::Error>((
                            relation,
                            loaded,
                            refs.into_inner().expect("load handles"),
                            reader.take_work(),
                        ))
                    })?);
                }
                drop(tx);
                let accepted = scan
                    .as_mut()
                    .map(|scan| rx.into_iter().try_for_each(|b| scan.accept(b)));
                let mut loaded = Vec::with_capacity(batch.len());
                for task in tasks {
                    loaded.push(task.join().map_err(|_| "Relation loader failed")??);
                }
                accepted.transpose()?;
                Ok(loaded)
            })?
        };
        let prepared = match (scan, hydration.as_mut()) {
            (Some(scan), Some(h)) => {
                let mut projection = scan.finish()?;
                let output = h
                    .query
                    .evaluate(h.verified, h.demand, &mut projection, h.worlds)?;
                Some((projection, output))
            }
            _ => None,
        };
        // Only publish the projection after ordered installation validates
        // every reader against the sequenced position.
        for (key, relation, refs, work) in loaded {
            account(work);
            image.install_loaded_relation(relation, &[])?;
            let mut handles = dependencies.lock().expect("handle table");
            for (id, targets) in refs {
                handles.replace(engine::Owner::Row((key, id)), targets);
            }
        }
        if let (Some((projection, output)), Some(h)) = (prepared, hydration.as_mut()) {
            let p = h.query.actor.principal;
            h.worlds.retain_projection(
                plan,
                (plan.header.lineage, h.query.policy.instance, p.0),
                Box::new(projection),
            );
            return Ok(Some(output));
        }
    }
    Ok(None)
}

type RowTargets = Vec<([u8; 32], BTreeSet<Target>)>;

fn collect_targets(refs: &std::sync::Mutex<RowTargets>, batch: &binding::ScanBatch<'_>) {
    if let binding::ScanBatch::Rows(rows) = batch {
        let mut refs = refs.lock().expect("load handles");
        for row in *rows {
            let targets = engine::targets(&row.fields);
            if !targets.is_empty() {
                refs.push((row.id, targets));
            }
        }
    }
}

enum Batch {
    Ids(RelationId, Vec<[u8; 32]>),
    Rows(Vec<ConfirmedRow>),
}

impl Batch {
    fn visible(
        relation: RelationId,
        scope: Scope,
        p: PrincipalId,
        batch: binding::ScanBatch<'_>,
    ) -> Self {
        match batch {
            binding::ScanBatch::Headers(headers) => Self::Ids(
                relation,
                headers
                    .filter_map(|(id, part, owner)| visible_to(scope, part, owner, p).then_some(id))
                    .collect(),
            ),
            binding::ScanBatch::Rows(rows) => Self::Rows(
                rows.iter()
                    .filter(|row| visible_to(scope, row.partition, row.owner, p))
                    .map(|row| confirmed_row(relation, row.clone().into()))
                    .collect(),
            ),
        }
    }
}

struct ProjectionScan<'a> {
    plan: &'a ExecutablePlan,
    query: &'a projection::Read<'a>,
    projection: Projection,
    pending: usize,
    remaining: usize,
    queued: Vec<Vec<ConfirmedRow>>,
}

impl<'a> Hydration<'a, '_> {
    fn begin(
        &self,
        plan: &'a ExecutablePlan,
        root: &image::Root,
        pending: usize,
    ) -> HostResult<ProjectionScan<'a>> {
        let loaded = loaded_relations(plan, root);
        let loaded = required_relations(plan, &loaded, &self.demand.optional);
        let mut projection = Projection {
            session: columns::session_local(plan).then_some(self.query.actor.id),
            loaded,
            head: (root.positions().generation, root.positions().batch),
            ..Default::default()
        };
        projection
            .dictionary
            .advance_positions(self.query.policy.position)?;
        projection.load(
            plan,
            self.query.policy,
            self.query.labels,
            root,
            self.query.host.viewer(
                self.query.actor,
                self.query.policy.instance,
                columns::Source::Store(self.query.store),
            ),
            vec![],
        )?;
        projection.mark_current(self.verified.hash(), self.query.policy, self.query.labels);
        Ok(ProjectionScan {
            plan,
            query: self.query,
            projection,
            pending,
            remaining: 0,
            queued: Vec::new(),
        })
    }
}

impl ProjectionScan<'_> {
    // References can name later ranges or other relations. Once the final
    // header arrives, each batch can be applied and dropped on the writer.
    fn accept(&mut self, batch: Batch) -> HostResult<()> {
        match batch {
            Batch::Ids(relation, ids) => {
                self.pending = self
                    .pending
                    .checked_sub(1)
                    .ok_or("Unexpected relation headers")?;
                self.projection.loaded.insert(relation);
                self.remaining += ids.len();
                let references = &mut self.projection.references;
                let expected = references.len() + ids.len();
                references.extend(ids.into_iter().map(|id| (id, relation)));
                if references.len() != expected {
                    return Err("Duplicate row identity".into());
                }
                if self.pending == 0 {
                    for rows in std::mem::take(&mut self.queued) {
                        self.apply(rows)?;
                    }
                }
            }
            Batch::Rows(mut rows) if self.pending != 0 => {
                // Expired rows still count against the headers, but the
                // executor skips their fields before resolving references.
                let time = self.query.policy.time;
                let expired = rows
                    .extract_if(.., |r| {
                        r.row
                            .expiry
                            .is_some_and(|end| end < 0 || (end as u64) < time)
                    })
                    .collect::<Vec<_>>();
                if !expired.is_empty() {
                    self.apply(expired)?;
                }
                if !rows.is_empty() {
                    self.queued.push(rows);
                }
            }
            Batch::Rows(rows) => self.apply(rows)?,
        }
        Ok(())
    }

    fn apply(&mut self, rows: Vec<ConfirmedRow>) -> HostResult<()> {
        self.remaining = self
            .remaining
            .checked_sub(rows.len())
            .ok_or("Unexpected row count")?;
        self.projection
            .update(self.plan, self.query.policy, self.query.labels, rows, true)
    }

    fn finish(mut self) -> HostResult<Projection> {
        if self.pending != 0 || self.remaining != 0 {
            return Err("Incomplete relation".into());
        }
        self.projection
            .settle(self.plan, self.query.policy, self.query.actor.principal)?;
        Ok(self.projection)
    }
}

#[cfg(test)]
thread_local! {
    /// How often this thread loaded the rows of a page.
    pub(super) static LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The rows of a loaded relation that one reader may see.
type Range<'r> = (RelationId, &'r image::RelationImage, Vec<image::Slot>);

fn loaded_relations(plan: &ExecutablePlan, root: &image::Root) -> BTreeSet<RelationId> {
    plan.relations
        .keys()
        .copied()
        .filter(|&r| root.relation(key(plan, r)).is_some())
        .collect()
}

/// A list that the view can defer may still supply the target of a reference
/// in another loaded row. The image can gain relations after the page opens.
fn required_relations(
    plan: &ExecutablePlan,
    loaded: &BTreeSet<RelationId>,
    optional: &BTreeSet<RelationId>,
) -> BTreeSet<RelationId> {
    let mut required = loaded - optional;
    if required.len() != loaded.len() {
        demand::include_targets(plan, &mut required);
        required.retain(|r| loaded.contains(r));
    }
    required
}

pub(super) fn rows(
    root: &image::Root,
    plan: &ExecutablePlan,
    reader: impl Into<Reader>,
    relations: impl IntoIterator<Item = RelationId>,
) -> HostResult<Vec<ConfirmedRow>> {
    let reader = reader.into();
    let mut rows = Vec::new();
    for relation in relations {
        let source = root
            .relation(key(plan, relation))
            .ok_or("Unloaded relation")?;
        for slot in source.slots() {
            if let Some(row) = source.unindexed_row(slot)
                && reader.visible(plan, relation, &row)
            {
                rows.push(ConfirmedRow { relation, row });
            }
        }
    }
    Ok(rows)
}

/// Return a projection to the cache only after the read has finished
/// building its secondary indexes.
pub(super) struct Projected<'a> {
    cache: &'a mut Worlds,
    plan: &'a ExecutablePlan,
    key: Viewer,
    projection: Option<Box<Projection>>,
}

impl std::ops::Deref for Projected<'_> {
    type Target = Projection;

    fn deref(&self) -> &Projection {
        self.projection.as_deref().expect("live projection")
    }
}

impl std::ops::DerefMut for Projected<'_> {
    fn deref_mut(&mut self) -> &mut Projection {
        self.projection.as_deref_mut().expect("live projection")
    }
}

impl Projected<'_> {
    /// Only an event's disposable projection can contain an incomplete list.
    pub(super) fn event_row(
        &mut self,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        relation: RelationId,
        row: &image::Row,
    ) -> HostResult<()> {
        let plan = self.plan;
        let rows = vec![confirmed_row(relation, row.clone())];
        self.register(&rows)?;
        self.update(plan, policy, labels, rows, true)
    }

    /// A mounted member needs its own label dictionary throughout recursion.
    pub(super) fn into_parts(mut self) -> (World, LabelDictionary) {
        let projection = self.projection.take().expect("live projection");
        (projection.world, projection.dictionary)
    }

    /// Account for omitted scan work and every label needed for admission,
    /// including labels on rows outside the selected window or branch.
    pub(super) fn inspect(
        &mut self,
        query: &projection::Read,
        mut relations: BTreeSet<RelationId>,
    ) -> HostResult<()> {
        relations.retain(|r| !self.inspected.contains_key(r));
        if relations.is_empty() {
            return Ok(());
        }
        let directory = query.host.installations[&query.policy.instance]
            .selection
            .directory
            .as_ref()
            .ok_or("Missing directory")?;
        let classes = std::cell::RefCell::new(BTreeSet::new());
        let mut counts = BTreeMap::new();
        let mut fallback = BTreeSet::new();
        let mut expiry = ProviderExpiry::default();
        let time = query.policy.time;
        if !binding::is_unwanted()
            && let Some(page) = &query.host.released_page
            && let Some(plan) = self.projection.as_ref().and_then(|entry| entry.plan)
            && page.prefix(plan, time).is_some()
            && relations.contains(&page.relation.relation)
            && page.at(
                query.root,
                key(self.plan, page.relation.relation),
                &directory.collection_instance(page.relation.relation),
            )
        {
            let r = page.relation.relation;
            counts.insert(r, page.count());
            classes.borrow_mut().insert(0);
            relations.remove(&r);
            self.projection
                .as_deref_mut()
                .expect("live projection")
                .prefix
                .clone_from(&page.prefix);
        }
        let writer = (relations.len() == 1
            && !self.plan.interface.index_reads.is_empty()
            && relations
                .iter()
                .all(|r| matches!(self.plan.relations[r].scope, Scope::PerSpace)))
        .then(|| Prefix::writer(query.store))
        .flatten();
        let mut candidate = None;
        let needs_inspection = !relations.is_empty();
        let inspect = |s: &binding::Snapshot| {
            for r in relations {
                let k = key(self.plan, r);
                let scope = directory.collection_scope(
                    r,
                    self.plan.relations[&r].scope,
                    query.actor.principal,
                );
                // An expiry outside the page can change the next window.
                let end = s.scoped_expiry(k, scope, (time as i64).saturating_sub(1))?;
                expiry.include(ProviderExpiry::row(end, time));
                if !s.uses_derived_labels(k, scope)? {
                    fallback.insert(r);
                    continue;
                }
                let fields = &self.plan.relations[&r].fields;
                let reads = |id| fields.contains_key(&FieldId(id));
                s.projection_admitted(k, scope, reads, |id| {
                    classes.borrow_mut().insert(id);
                    true
                })?;
                counts.insert(r, query.collection_len(s, k, scope)?);
                if end.is_none()
                    && scope.partition == 0
                    && scope.owner == query.policy.instance
                    && writer.is_some()
                    && classes.borrow().iter().eq([&0])
                {
                    candidate = Some(k);
                }
                // A page of candidates cannot tell a row that is gone from one
                // that the page left out. A link without a target needs both
                // lists.
                for (&id, field) in &self.plan.relations[&r].fields {
                    let mut targets = BTreeSet::new();
                    if demand::include_type_targets(self.plan, vec![field.ty.ty], &mut targets)
                        .is_none()
                    {
                        candidate = None;
                        fallback.insert(r);
                        break;
                    }
                    if targets.is_empty() {
                        continue;
                    }
                    candidate = None;
                    let target = *targets.first().expect("nonempty targets");
                    if targets.len() != 1
                        || r == target
                        || !matches!(
                            self.plan.types[field.ty.ty.0 as usize],
                            TypeDef::Reference {
                                kind: RefKind::RowRef { .. }
                            }
                        )
                        || !s.collection_references(
                            k,
                            scope,
                            id.0,
                            key(self.plan, target),
                            directory.collection_scope(
                                target,
                                self.plan.relations[&target].scope,
                                query.actor.principal,
                            ),
                        )?
                    {
                        fallback.insert(r);
                        break;
                    }
                }
            }
            Ok(())
        };
        if needs_inspection {
            query.store.read_accounted(inspect)?;
        }
        let projection = self.projection.as_deref_mut().expect("live projection");
        if let (Some(relation), Some(plan), Some(writer)) = (candidate, projection.plan, writer) {
            projection.prefix = Some(Prefix {
                relation,
                plan,
                writer,
                time,
                seek: None,
            });
        }
        for id in classes.into_inner() {
            projection.others.insert(id);
            if let std::collections::btree_map::Entry::Vacant(e) = projection.classes.entry(id) {
                e.insert(
                    projection
                        .dictionary
                        .intern(portable_class(query.labels, id)?)?,
                );
            }
        }
        projection.inspected.extend(counts);
        projection.expiry = projection.expiry.into_iter().chain(expiry.0).min();
        if !fallback.is_empty() {
            demand::include_targets(self.plan, &mut fallback);
            fallback
                .retain(|r| !projection.loaded.contains(r) && !projection.activated.contains(r));
            self.activate(query, fallback)?;
        }
        Ok(())
    }

    /// Restore the selected arm into the bounded viewer cache. The sequencer
    /// still promotes the complete relation before a writer can mutate it.
    pub(super) fn activate(
        &mut self,
        query: &projection::Read,
        relations: BTreeSet<RelationId>,
    ) -> HostResult<()> {
        let policy = query.policy;
        let mut reader = query.host.reader(query.actor.principal, policy.instance);
        reader.answers = self.projection.as_ref().and_then(|p| p.answers);
        let directory = reader
            .selection
            .directory
            .as_ref()
            .ok_or("Missing directory")?;
        let plan = self.plan;
        // On failure the guard must discard even the successful updates.
        let mut projection = self.projection.take().expect("live projection");
        let (shared, relations): (BTreeSet<_>, BTreeSet<_>) = relations
            .into_iter()
            .partition(|&r| query.root.relation(key(plan, r)).is_some());
        let ranges = projection.share(plan, &reader, query.root, &shared)?;
        // A field can point into a later batch or another collection.
        // Register those targets before decoding any values. Other rows
        // supply their own IDs during the value scan.
        let fields = relations
            .iter()
            .flat_map(|r| plan.relations[r].fields.values().map(|f| f.ty.ty))
            .collect();
        let mut targets = BTreeSet::new();
        if demand::include_type_targets(plan, fields, &mut targets).is_none() {
            targets.clone_from(&relations);
        }
        let mut failure = None;
        let result = query.store.read_accounted(|s| {
            for &r in relations.intersection(&targets) {
                let scope =
                    directory.collection_scope(r, plan.relations[&r].scope, query.actor.principal);
                let ids = s.collection_ids(key(plan, r), scope)?;
                for id in ids {
                    if projection.references.insert(id, r).is_some() {
                        return Err(binding::Error::Format("Duplicate row identity"));
                    }
                }
            }
            for &r in &relations {
                let scope =
                    directory.collection_scope(r, plan.relations[&r].scope, query.actor.principal);
                let mut count = 0;
                s.scan_selected(key(plan, r), Some(scope), |batch| {
                    count += batch.len();
                    let mut rows = Vec::with_capacity(batch.len());
                    for row in batch {
                        let row = image::Row::from(row);
                        if !reader.visible(plan, r, &row) {
                            return Err(binding::Error::Format("Unexpected collection owner"));
                        }
                        // Keep the stored form of a short collection in
                        // the same bounded cache as an indexed page. The
                        // browser's admission check needs every field label.
                        if count <= holds::MAX_ROWS {
                            projection.pages.remember((key(plan, r), row.id), &row);
                        }
                        rows.push(confirmed_row(r, row));
                    }
                    if !targets.contains(&r) {
                        projection.register(&rows).map_err(|error| {
                            failure = Some(error);
                            binding::Error::Format("Duplicate row identity")
                        })?;
                    }
                    projection
                        .update(plan, policy, query.labels, rows, true)
                        .map_err(|error| {
                            failure = Some(error);
                            binding::Error::Format("Invalid collection")
                        })
                })?;
                projection.inspected.insert(r, count);
            }
            Ok(())
        });
        if let Some(error) = failure {
            return Err(error);
        }
        result?;
        projection.decode(plan, policy, query.labels, ranges)?;
        projection.activated.extend(relations);
        projection.settle(plan, policy, query.actor.principal)?;
        if projection.world.rows.len() > PageRows::LIMIT {
            projection.pages = PageRows::default();
        }
        self.projection = Some(projection);
        Ok(())
    }

    pub(super) fn split(&mut self) -> (&mut Projection, &mut Worlds) {
        (
            self.projection.as_deref_mut().expect("live projection"),
            self.cache,
        )
    }
}

impl Drop for Projected<'_> {
    fn drop(&mut self) {
        if let Some(projection) = self.projection.take() {
            self.cache
                .retain_projection(self.plan, self.key, projection);
        }
    }
}

pub(super) enum Collection {
    Complete(Vec<ConfirmedRow>),
    TooLong,
}

impl Worlds {
    /// Reuses only a complete collection from this reader's projection.
    /// A partial index page never establishes the size of its collection.
    pub(super) fn collection(
        &self,
        read: &projection::Read,
        verified: &commonfabric_core_exec::VerifiedPlan,
        relation: RelationId,
        limit: usize,
    ) -> Option<Collection> {
        let plan = verified.executable();
        let viewer = (
            plan.header.lineage,
            read.policy.instance,
            read.actor.principal.0,
        );
        let session = columns::session_local(plan).then_some(read.actor.id);
        let entry = self.entries.get(&(viewer, session))?;
        let pos = read.root.positions();
        if entry.head != (pos.generation, pos.batch)
            || entry.plan != Some(verified.hash())
            || !entry.dirty.is_empty()
        {
            return None;
        }
        let reader = read.host.reader(read.actor.principal, read.policy.instance);
        if reader.selection.directory.is_none() || plan.relations[&relation].scope == Scope::PerUser
        {
            // A configured page can have many owners. A personal input has a
            // different owner from the shared collection. The complete
            // projection has already selected the reader's identifiers.
            if !entry.loaded.contains(&relation) {
                return None;
            }
            let source = read.root.relation(key(plan, relation))?;
            let mut rows = Vec::new();
            for (id, &r) in &entry.references {
                if r != relation {
                    continue;
                }
                if rows.len() == limit {
                    return Some(Collection::TooLong);
                }
                let row = source.unindexed_row(source.slot(id)?)?;
                if !reader.visible(plan, r, &row) {
                    return None;
                }
                rows.push(confirmed_row(r, row));
            }
            return Some(Collection::Complete(rows));
        }
        if entry.loaded.contains(&relation) {
            return None;
        }
        let count = *entry.inspected.get(&relation)?;
        if count > limit {
            return Some(Collection::TooLong);
        }
        let k = key(plan, relation);
        let rows = entry
            .pages
            .rows
            .iter()
            .filter(|((source, _), _)| *source == k)
            .map(|(_, row)| confirmed_row(relation, row.clone()))
            .collect::<Vec<_>>();
        (rows.len() == count).then_some(Collection::Complete(rows))
    }

    /// Drops every projection after a source install or a failed batch, and
    /// registers the subscriptions that remain.
    pub(crate) fn reset<B: Bindings>(&mut self, host: &ExecSpaceCore<B>) {
        *self = Self::default();
        host.bindings.restore_subscriptions(self);
    }

    fn subscribed(&self, viewer: Viewer, session: Option<SessionId>) -> bool {
        self.active
            .iter()
            .any(|(&(id, _), &key)| key == viewer && session.is_none_or(|current| current == id))
    }

    /// Whether this state keeps a large projection that the session reads.
    pub(super) fn keeps_large(&self, session: SessionId) -> bool {
        self.active
            .range((session, 0)..=(session, u32::MAX))
            .flat_map(|(_, &viewer)| [(viewer, Some(session)), (viewer, None)])
            .filter_map(|key| self.entries.get(&key))
            .any(|entry| entry.reservation.is_some())
    }

    pub(super) fn set_subscription(&mut self, sub: (SessionId, u32), viewer: Option<Viewer>) {
        let previous = match viewer {
            Some(key) => self.active.insert(sub, key),
            None => self.active.remove(&sub),
        };
        if let Some(previous) = previous {
            for session in [Some(sub.0), None] {
                let key = (previous, session);
                if !self.subscribed(previous, session)
                    && let Some(mut entry) = self
                        .entries
                        .extract_if(key..=key, |_, e| e.reservation.is_some())
                        .next()
                        .map(|(_, entry)| entry)
                    && self.reserve_dormant(&mut entry)
                {
                    self.entries.insert(key, entry);
                }
            }
        }
    }

    /// Reserves room for a large projection that no subscription reads. The
    /// ones of this space that were used least recently make room for it, if
    /// they hold enough. The indexes of filters go before any of them, as they
    /// cost less to build again. A projection that belongs to a connection has
    /// no later reader.
    fn reserve_dormant(&mut self, projection: &mut Projection) -> bool {
        if projection.session.is_some() {
            return false;
        }
        while !projection.reserve(true) {
            let mut others = self.entries.values_mut().filter(|entry| entry.dormant);
            if projection.forget_filters() > 0 || others.any(|entry| entry.forget_filters() > 0) {
                continue;
            }
            let dormant = self.entries.iter().filter(|(_, entry)| entry.dormant);
            let held = dormant.clone().map(|(_, entry)| entry.reserved());
            let room = dormant_bytes().available_permits() + held.sum::<usize>();
            let own = if projection.dormant {
                projection.reserved()
            } else {
                0
            };
            if projection.retained_bytes > room + own {
                return false;
            }
            let Some((&oldest, _)) = dormant.min_by_key(|(_, entry)| entry.last_use) else {
                return false;
            };
            self.entries.remove(&oldest);
        }
        true
    }

    fn retain_projection(
        &mut self,
        plan: &ExecutablePlan,
        key: Viewer,
        mut projection: Box<Projection>,
    ) {
        // Composed arguments and refusal flags belong to this reader and cut.
        if !projection.world.member_unavailable.is_empty()
            || !projection.world.member_queries.is_empty()
            || !projection.world.member_arrays.is_empty()
            || !projection.world.withheld.is_empty()
        {
            return;
        }
        projection.world.instance_roles = Default::default();
        projection.world.unread_states = Default::default();
        roots::Roots::detach(plan, &mut projection.world);
        self.entries.remove(&(key, projection.session));
        let mut rows = projection.world.rows.len() + projection.pages.rows.len();
        if rows > MAX_ACTIVE_ROWS {
            return;
        }
        // The row table accounts for only dirty rows after the first read.
        // Secondary indexes may grow even on a read with no changed rows.
        let beside = projection.pages.bytes
            + projection.prefix.as_ref().map_or(0, |_| 64 * size_of::<Id>())
            // Expired rows are still reference targets even though they
            // have no decoded row in the world.
            + projection.references.len() * size_of::<([u8; 32], RelationId)>()
            + projection.expired.len() * size_of::<RelationId>()
            + projection.classes.len() * 128
            + projection.states.len() * size_of::<(RowKey, calls::Classes)>()
            + projection.others.len() * 16
            + projection.class_uses.bytes();
        projection.retained_bytes = projection.world.projection_bytes() + beside;
        let fits =
            |bytes| rows <= MAX_CACHED_PROJECTION_ROWS && bytes <= MAX_CACHED_PROJECTION_BYTES;
        let subscribed = self.subscribed(key, projection.session);
        // A large projection that belongs to a connection has no later reader.
        let large = |p: &Projection| {
            p.retained_bytes <= MAX_ACTIVE_BYTES
                && if p.session.is_some() {
                    subscribed
                } else {
                    !columns::session_local(plan)
                }
        };
        let admit =
            |p: &mut Projection| fits(p.retained_bytes) || large(p) && p.reserve(!subscribed);
        let admitted = admit(&mut projection)
            || projection.forget_filters() > 0 && admit(&mut projection)
            || !subscribed && large(&projection) && self.reserve_dormant(&mut projection);
        if !admitted {
            return;
        }
        let reserved = !fits(projection.retained_bytes);
        let mut bytes = projection.retained_bytes;
        if reserved {
            rows = 0;
            bytes = 0;
        } else {
            projection.reservation = None;
            projection.dormant = false;
        }
        for entry in self
            .entries
            .values()
            .filter(|entry| entry.reservation.is_none())
        {
            rows += entry.world.rows.len() + entry.pages.rows.len();
            bytes += entry.retained_bytes;
        }
        // Building an index again costs less than decoding an image again.
        for entry in self.entries.values_mut() {
            if bytes > MAX_CACHED_PROJECTION_BYTES && entry.reservation.is_none() {
                bytes -= entry.forget_filters();
            }
        }
        if bytes > MAX_CACHED_PROJECTION_BYTES && !reserved {
            bytes -= projection.forget_filters();
        }
        loop {
            let full = self.entries.len() >= MAX_CACHED_PROJECTIONS;
            if !full && rows <= MAX_CACHED_PROJECTION_ROWS && bytes <= MAX_CACHED_PROJECTION_BYTES {
                break;
            }
            let Some((&oldest, _)) = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.reservation.is_none() || full && entry.dormant)
                .min_by_key(|((viewer, session), p)| {
                    (self.subscribed(*viewer, *session), p.last_use)
                })
            else {
                // Every slot already belongs to a subscribed large reader.
                return;
            };
            let evicted = self.entries.remove(&oldest).unwrap();
            if evicted.reservation.is_none() {
                rows -= evicted.world.rows.len() + evicted.pages.rows.len();
                bytes -= evicted.retained_bytes;
            }
        }
        self.clock += 1;
        projection.last_use = self.clock;
        self.entries.insert((key, projection.session), projection);
    }

    /// A binding change can replace seeded rows without a row edit.
    pub(crate) fn invalidate_bindings(&mut self) {
        self.windows.clear();
        self.entries.clear();
    }

    pub(super) fn invalidate_instance(&mut self, instance: [u8; 32]) {
        self.entries
            .retain(|((_, owner, _), _), _| *owner != instance);
    }

    pub(super) fn observe(&mut self, result: &EventOverlay) {
        self.batch.decide(result.commit_decision.applied());
        self.mark_changed(
            result
                .upserts
                .iter()
                .map(|(r, row)| (*r, row.id))
                .chain(result.deletes.iter().copied()),
        );
    }

    pub(super) fn mark_changed(&mut self, rows: impl Iterator<Item = StoredKey>) {
        for k in rows {
            self.touched.insert(k);
            if let Some(unread) = &mut self.unread {
                unread.insert(k);
            }
            self.entries.retain(|((lineage, _, _), _), entry| {
                if *lineage == k.0.lineage {
                    entry.dirty.insert(k);
                }
                entry.dirty.len() <= MAX_DIRTY_ROWS
            });
        }
    }

    /// A role can close an editor on a row that the event did not write.
    /// Recheck all streams even when every label class already existed.
    pub(super) fn roles_changed(&mut self) {
        self.unread = None;
    }

    /// Takes the rows written since the last call, if they are all known.
    pub(crate) fn take_unread(&mut self) -> Option<BTreeSet<StoredKey>> {
        self.unread
            .replace(Default::default())
            .filter(|rows| rows.len() <= MAX_DIRTY_ROWS)
    }

    /// A page that already evaluated a whole list benefits from promoting
    /// it once. Only reuse a stored row when the page read a partial window
    /// at this head and has no outstanding edits to the collection.
    pub(super) fn window_row(
        &self,
        root: &image::Root,
        plan: PlanHash,
        instance: [u8; 32],
        key: StoredKey,
    ) -> Option<&image::Row> {
        let (k, _) = key;
        if root.relation(k).is_some() {
            return None;
        }
        let pos = root.positions();
        self.entries.values().find_map(|entry| {
            if entry.head != (pos.generation, pos.batch)
                || entry.plan != Some(plan)
                || entry.instance != instance
                || entry.activated.contains(&k.relation)
                || entry.loaded.contains(&k.relation)
                || entry.dirty.iter().any(|(r, _)| *r == k)
            {
                return None;
            }
            let row = entry.pages.rows.get(&key)?;
            let count = *entry.inspected.get(&k.relation)?;
            let kept = entry.pages.rows.keys().filter(|(r, _)| *r == k).count();
            (row.partition == 0 && row.owner == instance && kept < count).then_some(row)
        })
    }

    /// Refresh the decoded copy only when the edit leaves all admission
    /// evidence, ownership, expiry and the inspected count intact. An
    /// index ordered by payload fields still needs a fresh seek.
    pub(super) fn refresh_pages(
        &mut self,
        store: &Store,
        k: RelationKey,
        before: image::Row,
    ) -> Option<ReleasedPage> {
        if before.partition != 0 {
            return None;
        }
        let key = (k, before.id);
        let after = image::Row::from(store.read_accounted(|s| s.get(k, &before.id)).ok()??);
        if PageRows::cost(&after) > PageRows::cost(&before) {
            return None;
        }
        let mut updated = before.clone();
        updated.fields.clone_from(&after.fields);
        updated.version = after.version;
        if updated != after {
            return None;
        }
        let mut shared = None;
        for entry in self.entries.values_mut() {
            if entry.instance == before.owner
                && !entry.loaded.contains(&k.relation)
                && !entry.activated.contains(&k.relation)
                && let Some(&count) = entry.inspected.get(&k.relation)
                && entry.pages.rows.get(&key) == Some(&before)
                && entry.dirty.remove(&key)
            {
                entry.pages.forget(key);
                entry.pages.remember(key, &after);
                if entry.dirty.iter().any(|(r, _)| *r == k) {
                    continue;
                }
                let page = shared.get_or_insert_with(|| ReleasedPage {
                    prefix: entry.prefix.as_ref().and_then(|p| p.unchanged(store, k)),
                    head: entry.head,
                    relation: k,
                    owner: after.owner,
                    count,
                    pages: PageRows::default(),
                });
                for (&key, row) in &entry.pages.rows {
                    if key.0 == k && row.partition == 0 && row.owner == after.owner {
                        page.pages.remember(key, row);
                    }
                }
            }
        }
        shared
    }

    /// Collections already read in full by an open page. A partial index
    /// window never asks the space to load the rest of the relation.
    pub(super) fn activated(&self, relation: RelationKey) -> Option<PlanHash> {
        self.entries.iter().find_map(|(&(viewer, session), entry)| {
            (viewer.0 == relation.lineage
                && entry.activated.contains(&relation.relation)
                && self.subscribed(viewer, session))
            .then_some(entry.plan)
            .flatten()
        })
    }

    pub(super) fn committed(&mut self, report: &BatchReport) {
        // A later handler can consume a predecessor's dirty keys even if
        // it declines. WAL retries reuse overlays without rerunning those
        // handlers, so the durable changes cannot identify stale entries.
        if report.wal_retried {
            self.entries.clear();
            self.unread = None;
        }
        self.advance(report.durable.generation, report.durable.batch);
    }

    fn advance(&mut self, generation: u64, batch: u64) {
        self.batch.finish();
        // Only complete entries with a contiguous edit stream can advance.
        // A failed rebuild may still hold the current batch's scratch rows.
        self.entries.retain(|_, entry| {
            if entry.position.is_none()
                || entry.head.0 != generation
                || entry.head.1.checked_add(1) != Some(batch)
            {
                return false;
            }
            entry.head = (generation, batch);
            true
        });
        self.touched.clear();
    }

    /// Ends a batch that did not go through a sequencer.
    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        self.batch.finish();
        self.touched.clear();
    }

    /// How many subscriptions there are, and how many copies serve them.
    #[cfg(test)]
    pub(crate) fn sharing(&self) -> (usize, usize) {
        (self.active.len(), self.entries.len())
    }

    /// The rows of each kept copy with their positions, and the label classes
    /// that it checks, for a comparison.
    #[cfg(test)]
    pub(super) fn copies(&self) -> Vec<Vec<String>> {
        let rows = |entry: &Projection| {
            let mut checked = entry.row_classes();
            checked.retain(|&id| id != 0);
            let missing: Vec<_> = entry.world.tombstones.keys().collect();
            let mut rows = vec![format!(
                "{:?} {:?} {checked:?} {:?} {missing:?}",
                entry.references, entry.expired, entry.states
            )];
            for relation in &entry.activated {
                let stored = entry
                    .pages
                    .rows
                    .iter()
                    .filter(|((key, _), _)| key.relation == *relation);
                rows.push(format!(
                    "{relation:?} {} {:?}",
                    entry.inspected[relation],
                    stored.collect::<Vec<_>>()
                ));
            }
            for (key, row) in &entry.world.rows {
                let position = entry.world.row_order.get(key).map(|order| order.0);
                let owner = entry.world.partitions.get(key);
                let fields = row
                    .fields
                    .iter()
                    .map(|(field, value)| (field, &value.value));
                let fields: Vec<_> = fields.collect();
                rows.push(format!("{key:?} {position:?} {owner:?} {fields:?}"));
            }
            rows
        };
        self.entries.values().map(|entry| rows(entry)).collect()
    }

    pub(super) fn project<'a, 'r, 'store: 'r>(
        &'a mut self,
        verified: &commonfabric_core_exec::VerifiedPlan<'a>,
        viewer: impl Into<columns::Viewer<'r, 'store>>,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        root: &image::Root,
        overlay: Option<&OverlayView>,
    ) -> HostResult<Projected<'a>> {
        let all = BTreeSet::new();
        self.project_without(&all, verified, viewer, policy, labels, root, overlay)
    }

    /// The rows of all relations in `root`, except that the `optional` ones can
    /// be missing. The caller looks at `loaded` and `activated` for those.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn project_without<'a, 'r, 'store: 'r>(
        &'a mut self,
        optional: &BTreeSet<RelationId>,
        verified: &commonfabric_core_exec::VerifiedPlan<'a>,
        viewer: impl Into<columns::Viewer<'r, 'store>>,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        root: &image::Root,
        overlay: Option<&OverlayView>,
    ) -> HostResult<Projected<'a>> {
        let plan = verified.executable();
        let loaded = loaded_relations(plan, root);
        let viewer = viewer.into();
        let reader = &viewer.reader;
        let cache_key = (plan.header.lineage, policy.instance, reader.principal.0);
        let session = if reader.answers.is_some() || columns::session_local(plan) {
            viewer.session()
        } else {
            None
        };
        // Session-scoped worlds never share decoded rows or dirty keys.
        let mut projection = self
            .entries
            .remove(&(cache_key, session))
            .unwrap_or_default();
        let entry = &mut *projection;
        // A list from the store is the same in the root, which has its changes.
        let moved = entry.activated.extract_if(.., |r| loaded.contains(r));
        entry.loaded.extend(moved);
        let required = required_relations(plan, &loaded, optional);
        let missing = &required - &entry.loaded;
        let head = (root.positions().generation, root.positions().batch);
        let position = entry.position;
        let mut changed_input = false;
        // The clock and consumed-claim cursor feed clearance checks. All
        // other authenticated inputs must still describe this exact image.
        entry.inputs.time = policy.time;
        entry.inputs.position.grants = policy.position.grants;
        let mut rebuild = entry.head != head
            || entry.answers != reader.answers
            || !entry.loaded.is_subset(&loaded)
            // `load` binds the inputs, fills in rows that are not stored and
            // restores the fields of a session. A row of the running event can be
            // the target of a missing row.
            || !missing.is_empty()
                && (!self.touched.is_empty()
                    || reader.selection.directory.is_none()
                    || !plan.interface.field_scopes.is_empty()
                    || policy.inputs.values().any(|f| missing.contains(&f.relation)))
            || entry.dirty.iter().any(|(k, _)| {
                !entry.activated.contains(&k.relation)
                    && !entry.loaded.contains(&k.relation)
                    && entry.inspected.contains_key(&k.relation)
            })
            || entry.plan != Some(verified.hash())
            || entry.time > policy.time
            || entry.inputs != *policy
            || entry.grants != labels.grant_revision()
            || position.is_none_or(|p| {
                p.grants > policy.position.grants
                    || (p != policy.position && policy.position != labels.position())
            })
            || entry.expiry.is_some_and(|t| t < policy.time as i64);
        let own = |&&(k, id): &&StoredKey| {
            entry.activated.contains(&k.relation)
                && !loaded.contains(&k.relation)
                && !self.touched.contains(&(k, id))
        };
        let own: Vec<_> = entry.dirty.iter().filter(own).copied().collect();
        // Then loading the relations again reads less.
        rebuild |= own.len() > entry.world.rows.len();
        let mut stored = if rebuild {
            BTreeMap::new()
        } else {
            viewer.stored(&own)?
        };
        if rebuild {
            entry.dirty.clear();
            entry.dirty.extend(
                self.touched
                    .iter()
                    .filter(|(r, _)| r.lineage == plan.header.lineage),
            );
        }
        let mut changed = Vec::new();
        let mut unused = BTreeSet::new();
        for &(k, id) in &entry.dirty {
            let shared =
                required.contains(&k.relation) || (!rebuild && entry.loaded.contains(&k.relation));
            if !shared && (rebuild || !entry.activated.contains(&k.relation)) {
                continue;
            }
            let row_key = RowKey {
                relation: k.relation,
                id: Id::from_bytes(id),
            };
            let was_visible = entry.references.remove(&id).is_some();
            unused.extend(entry.class_uses.release(&id));
            let prior = entry.world.rows.remove(&row_key);
            entry.world.partitions.remove(&row_key);
            let current = if self.touched.contains(&(k, id)) {
                overlay
                    .ok_or("Uncommitted view read")?
                    .get(k, &id)?
                    .map(image::Row::from)
            } else if shared {
                let source = root.relation(k).ok_or("Missing loaded relation")?;
                source.slot(&id).and_then(|slot| source.row(slot))
            } else {
                stored.remove(&(k, id))
            };
            let current = current.filter(|row| reader.visible(plan, k.relation, row));
            // Rows that refer to a missing row have to be decoded again when it
            // comes back, or when it gets other readers.
            if let Some(row) = &current {
                if let Some(prior) = prior {
                    let class = row.labels.existence;
                    let same = match entry.classes.get(&class) {
                        Some(label) if class != 0 => prior.existence == *label,
                        _ => class == 0 && prior.existence == entry.dictionary.public(),
                    };
                    let expired = row
                        .expiry
                        .is_some_and(|end| end < 0 || (end as u64) < policy.time);
                    rebuild |= entry.refers && (!same || expired);
                } else if !entry.world.tombstones.is_empty() {
                    let mut home = row_key.clone();
                    rebuild |= plan.relations.keys().any(|&relation| {
                        home.relation = relation;
                        entry.world.tombstones.contains_key(&home)
                    });
                }
            }
            // Other rows can still refer to a disappearing target. Inspection
            // takes classes from the store, where a scoped field has a label that
            // no decoded row uses. Rehydrate when a row-level update cannot
            // retire that state.
            if was_visible
                && (current.is_none()
                    || (entry.inspected.contains_key(&k.relation)
                        && !cursor::local_fields(plan, k.relation)
                        && entry.classes.keys().any(|&class| class != 0))
                    || entry.expired.contains(&k.relation))
            {
                rebuild = true;
            }
            // The stored copy supplies the labels for browser admission.
            // A disappearance rebuilds the list above. A replacement must
            // drop the old copy even if the new one exceeds the byte limit.
            if !shared
                && !rebuild
                && let Some(row) = &current
            {
                let count = entry
                    .inspected
                    .get_mut(&k.relation)
                    .expect("activated list");
                *count += usize::from(!was_visible);
                entry.pages.forget((k, id));
                if *count <= holds::MAX_ROWS {
                    entry.pages.remember((k, id), row);
                }
            }
            let current = current.map(|row| confirmed_row(k.relation, row));
            if !current.as_ref().is_some_and(|row| row.placed(policy.time)) {
                entry.world.row_order.remove(&row_key);
            }
            if let Some(row) = current {
                if reader.selection.directory.is_some()
                    && policy.inputs.values().any(|f| f.relation == k.relation)
                {
                    // Only an in-place replacement preserves the singleton
                    // lookup, including its uniqueness and reference targets.
                    if !was_visible
                        || row.expired(policy.time)
                        || !entry.world.inputs.values().any(|(key, _)| *key == row_key)
                    {
                        rebuild = true;
                    }
                    changed_input = true;
                }
                changed.push(row);
            }
        }
        let directory = reader
            .selection
            .directory
            .as_ref()
            .filter(|_| changed_input);
        if !rebuild {
            if let Some(directory) = directory {
                // Binding fills missing fields and appends synthetic defaults
                // for absent singletons. Keep only the actual replacements.
                let count = changed.len();
                directory.bind(plan, policy, &mut changed)?;
                changed.truncate(count);
            }
            viewer.restore(plan, Some(verified.hash()), policy.instance, &mut changed)?;
            // Both steps can replace the label of a field, so only their result
            // tells whether a class has lost its last use.
            for row in &changed {
                if calls::caller(plan, row.relation).is_none() {
                    for class in row_classes(&row.row) {
                        unused.remove(&class);
                    }
                }
            }
            rebuild = unused
                .iter()
                .any(|class| !policy.bindings.values().any(|bound| bound == class));
        }
        if rebuild {
            // The new copy has only the shared relations that the caller needs.
            changed.retain(|row| required.contains(&row.relation));
            *entry = Projection {
                plan: Some(verified.hash()),
                session,
                answers: reader.answers,
                loaded: required,
                head,
                dirty: std::mem::take(&mut entry.dirty),
                ..Default::default()
            };
        }
        entry.dictionary.advance_positions(policy.position)?;
        if rebuild {
            let reader = viewer.reader.principal;
            entry.load(plan, policy, labels, root, viewer, changed)?;
            entry.settle(plan, policy, reader)?;
        } else {
            if !entry.world.integrity.is_empty()
                && (entry.time != policy.time || position != Some(policy.position))
            {
                // Write destinations also hold a copy of each resolved floor.
                checked(commonfabric_core_exec::cfc::resolve(
                    plan,
                    policy,
                    &entry.classes,
                    &mut entry.dictionary,
                    &mut entry.world,
                ))?;
            }
            let ranges = entry.share(plan, reader, root, &missing)?;
            entry.register(&changed)?;
            entry.update(plan, policy, labels, changed, true)?;
            entry.decode(plan, policy, labels, ranges)?;
            entry.settle(plan, policy, reader.principal)?;
            if let Some(directory) = directory {
                directory.apply_references(
                    plan,
                    reader.principal,
                    &mut entry.world,
                    &mut entry.dictionary,
                )?;
                crate::directory::application::inputs::attach(plan, policy, &mut entry.world)
                    .ok_or("Invalid collection binding")?;
            }
        }
        entry.mark_current(verified.hash(), policy, labels);
        if let Some(overlay) = overlay
            && collaborative::enabled(plan)
        {
            self.batch
                .project(entry, plan, labels, overlay.durable_snapshot())?;
        }
        Ok(Projected {
            cache: self,
            plan,
            key: cache_key,
            projection: Some(projection),
        })
    }
}

impl Prefix {
    pub(super) fn keep_prefix(
        &mut self,
        relation: RelationKey,
        reader: &commonfabric_core_exec::eval::Evaluator,
    ) {
        if self.relation == relation
            && let Some(seek) = reader.instance_prefix()
        {
            self.seek = Some(seek);
        }
    }
}

impl Projection {
    /// The classes of the rows that are no states of calls.
    pub(super) fn row_classes(&self) -> Vec<u32> {
        match self.states.is_empty() {
            true => self.classes.keys().copied().collect(),
            false => self.others.iter().copied().collect(),
        }
    }

    /// The next expiry of a loaded row after an evaluation at `time`.
    pub(super) fn next_expiry(&self, time: u64) -> ProviderExpiry {
        ProviderExpiry::row(self.expiry, time)
    }

    fn reserved(&self) -> usize {
        self.reservation.as_ref().map_or(0, |r| r.num_permits())
    }

    /// Drops the indexes of filters, which a later read builds again, and gives
    /// back their bytes. Returns how many there were.
    fn forget_filters(&mut self) -> usize {
        let freed = self.world.forget_filters();
        self.retained_bytes -= freed;
        if let Some(permit) = &mut self.reservation {
            let surplus = permit.num_permits().saturating_sub(self.retained_bytes);
            drop(permit.split(surplus));
        }
        freed
    }

    // Hold the reservation through evaluation. A larger result competes
    // only for the additional bytes and cannot evict another reader. A change
    // between the two allowances reserves all bytes in the new one first.
    fn reserve(&mut self, dormant: bool) -> bool {
        let allowance = if dormant {
            dormant_bytes()
        } else {
            &ACTIVE_BYTES
        };
        let bytes = self.retained_bytes;
        let held = if self.dormant == dormant {
            self.reserved()
        } else {
            0
        };
        if bytes > held {
            let Ok(extra) = allowance.try_acquire_many((bytes - held) as u32) else {
                return false;
            };
            match &mut self.reservation {
                Some(permit) if held > 0 => permit.merge(extra),
                reservation => *reservation = Some(extra),
            }
        } else if bytes < held {
            drop(self.reservation.as_mut().unwrap().split(held - bytes));
        }
        self.dormant = dormant;
        true
    }

    fn mark_current(&mut self, hash: PlanHash, policy: &BrowserPolicy, labels: &LabelStore) {
        self.instance = policy.instance;
        self.dirty.clear();
        self.position = Some(policy.position);
        self.plan = Some(hash);
        self.inputs.clone_from(policy);
        self.grants = labels.grant_revision();
        self.time = policy.time;
    }

    fn register(&mut self, rows: &[ConfirmedRow]) -> HostResult<()> {
        for row in rows {
            if self.references.insert(row.row.id, row.relation).is_some() {
                return Err("Duplicate row identity".into());
            }
        }
        Ok(())
    }

    /// Registers the visible rows of `relations`, so that rows can refer to them
    /// before `decode` reads their fields. The caller adds the changed rows.
    fn share<'r>(
        &mut self,
        plan: &ExecutablePlan,
        reader: &Reader,
        root: &'r image::Root,
        relations: &BTreeSet<RelationId>,
    ) -> HostResult<Vec<Range<'r>>> {
        let mut ranges = vec![];
        for &relation in relations {
            let source = root
                .relation(key(plan, relation))
                .ok_or("Missing loaded relation")?;
            let mut slots = vec![];
            for slot in source.slots() {
                let row = calls::header(plan, relation, source, slot).ok_or("Missing live row")?;
                let key = (key(plan, relation), row.id);
                if reader.visible(plan, relation, &row) && !self.dirty.contains(&key) {
                    if self.references.insert(row.id, relation).is_some() {
                        return Err("Duplicate row identity".into());
                    }
                    slots.push(slot);
                }
            }
            self.loaded.insert(relation);
            ranges.push((relation, source, slots));
        }
        Ok(ranges)
    }

    fn decode(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        ranges: Vec<Range>,
    ) -> HostResult<()> {
        const BATCH: usize = 256;
        for (relation, source, slots) in ranges {
            for chunk in slots.chunks(BATCH) {
                let rows = chunk.iter().map(|&slot| {
                    let row = source.unindexed_row(slot).ok_or("Missing live row")?;
                    Ok(ConfirmedRow { relation, row })
                });
                self.update(plan, policy, labels, rows.collect::<HostResult<_>>()?, true)?;
            }
        }
        Ok(())
    }

    /// The caller calls `settle` after the last row. Rows of relations that are
    /// still read from the store can follow.
    ///
    /// Registers all visible targets before decoding any fields. Input
    /// binding needs just the live singleton headers. Their fields, including
    /// references into later batches, go through the same decoder as the rest.
    fn load(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        root: &image::Root,
        viewer: columns::Viewer,
        mut changed: Vec<ConfirmedRow>,
    ) -> HostResult<()> {
        #[cfg(test)]
        LOADS.set(LOADS.get() + 1);
        let reader = &viewer.reader;
        let hash = self.plan;
        let restore = |rows: &mut [ConfirmedRow]| viewer.restore(plan, hash, policy.instance, rows);
        restore(&mut changed)?;
        const BATCH: usize = 256;
        let inputs = policy
            .inputs
            .values()
            .map(|f| f.relation)
            .collect::<BTreeSet<_>>();
        let mut headers = vec![];
        let mut ranges = vec![];
        for &relation in &self.loaded {
            let key = key(plan, relation);
            let source = root.relation(key).ok_or("Missing loaded relation")?;
            let mut slots = vec![];
            let input = inputs.contains(&relation);
            for slot in source.slots() {
                let row = calls::header(plan, relation, source, slot).ok_or("Missing live row")?;
                if !reader.visible(plan, relation, &row) || self.dirty.contains(&(key, row.id)) {
                    continue;
                }
                if self.references.insert(row.id, relation).is_some() {
                    return Err("Duplicate row identity".into());
                }
                if input {
                    if reader.selection.directory.is_some() {
                        headers.push(ConfirmedRow {
                            relation,
                            row: source.unindexed_row(slot).ok_or("Missing input")?,
                        });
                        continue;
                    }
                    headers.push(ConfirmedRow { relation, row });
                }
                slots.push(slot);
            }
            ranges.push((relation, source, slots));
        }
        self.register(&changed)?;
        let header = |r: &ConfirmedRow| ConfirmedRow {
            relation: r.relation,
            row: image::Row {
                id: r.row.id,
                labels: r.row.labels,
                expiry: r.row.expiry,
                ..Default::default()
            },
        };
        let singletons = changed.iter().filter(|r| inputs.contains(&r.relation));
        if let Some(directory) = &reader.selection.directory {
            headers.extend(singletons.cloned());
            directory.bind(plan, policy, &mut headers)?;
            headers.retain(|r| plan.relations[&r.relation].scope != Scope::PerSession);
            restore(&mut headers)?;
            // Bind the singleton keys first. Their fields can refer to rows
            // in later batches, so decode them with the full visible index.
            self.update(
                plan,
                policy,
                labels,
                headers.iter().map(header).collect(),
                false,
            )?;
            self.update(plan, policy, labels, headers, true)?;
            directory.apply_references(
                plan,
                reader.principal,
                &mut self.world,
                &mut self.dictionary,
            )?;
            crate::directory::application::inputs::attach(plan, policy, &mut self.world)
                .ok_or("Invalid collection binding")?;
        } else {
            headers.extend(singletons.map(header));
            // The relations of the inputs are loaded before a view is read. For
            // any other one, a missing row can still be stored.
            let mut defaults = viewer.user_defaults(plan, policy, labels, |r| {
                !self.loaded.contains(&r) || headers.iter().any(|row| row.relation == r)
            })?;
            restore(&mut defaults)?;
            self.register(&defaults)?;
            headers.extend(defaults.iter().map(header));
            changed.extend(defaults);
            restore(&mut headers)?;
            self.update(plan, policy, labels, headers, false)?;
        }
        for (relation, source, slots) in ranges {
            for chunk in slots.chunks(BATCH) {
                let mut rows = Vec::with_capacity(chunk.len());
                for &slot in chunk {
                    let row = source.unindexed_row(slot).ok_or("Missing live row")?;
                    rows.push(ConfirmedRow { relation, row });
                }
                restore(&mut rows)?;
                self.update(plan, policy, labels, rows, true)?;
            }
        }
        if reader.selection.directory.is_some() {
            changed.retain(|r| !inputs.contains(&r.relation));
        }
        if !changed.is_empty() {
            self.update(plan, policy, labels, changed, true)?;
        }
        if viewer.session().is_some() && !plan.interface.field_scopes.is_empty() {
            // The VM requires evidence of an authenticated override lookup
            // even when a collection is empty or every value is the default.
            composition::Frame::prepare(plan, &mut self.world, &mut self.dictionary)?;
        }
        Ok(())
    }

    fn update(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        changed: Vec<ConfirmedRow>,
        incremental: bool,
    ) -> HostResult<()> {
        for row in &changed {
            self.existence.insert(row.row.labels.existence);
            if incremental && calls::caller(plan, row.relation).is_none() {
                self.class_uses.record(&row.row);
            }
            if let Some(t) = row.row.expiry {
                if t >= policy.time as i64 {
                    self.expiry = Some(self.expiry.map_or(t, |old| old.min(t)));
                } else {
                    #[cfg(test)]
                    EXPIRED_PER_BATCH.with_borrow_mut(|counts| {
                        if let Some(count) = counts.last_mut() {
                            *count += 1;
                        }
                    });
                    self.expired.insert(row.relation);
                }
            }
        }
        if calls::any(plan) {
            self.others.extend(policy.bindings.values());
            for ConfirmedRow { relation, row } in &changed {
                if calls::caller(plan, *relation).is_some() {
                    let key = RowKey {
                        relation: *relation,
                        id: Id::from_bytes(row.id),
                    };
                    self.states.insert(key, calls::classes(row));
                } else {
                    self.others.extend(row_classes(row));
                }
            }
        }
        for (id, label) in table(labels, policy, &changed)? {
            if let std::collections::btree_map::Entry::Vacant(e) = self.classes.entry(id) {
                e.insert(self.dictionary.intern(label)?);
            }
        }
        if !incremental {
            self.world = checked(client::materialize(
                policy,
                plan,
                changed,
                &mut self.dictionary,
                &self.classes,
            ))?;
        } else {
            let targets = client::Targets {
                held: &self.references,
                missing: client::MissingTarget::Unknown,
            };
            let unsettled = checked(client::decode_rows(
                &mut self.world,
                policy,
                plan,
                changed,
                &self.classes,
                &self.dictionary.public(),
                targets,
            ))?;
            self.refers |= !unsettled.unheld.is_empty() || !unsettled.held.is_empty();
            self.unsettled.unheld.extend(unsettled.unheld);
            self.unsettled.held.extend(unsettled.held);
        }
        Ok(())
    }

    /// Ends a load. A reader who may not know of a row gets the same whether it
    /// exists or not, and only the row itself says who may know of it. So the
    /// references wait until every row of the load is decoded (DATA-15).
    fn settle(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        reader: PrincipalId,
    ) -> HostResult<()> {
        let mut unsettled = std::mem::take(&mut self.unsettled);
        if unsettled.unheld.is_empty() && unsettled.held.is_empty() {
            return Ok(());
        }
        let reader = BrowserSession {
            principal: did(&reader.0),
            id: vec![],
        };
        let (reader, _) = checked(policy.session(&reader, 0, &self.dictionary))?;
        // A reader who may know of every row finds each target that exists.
        let mut classes = self.existence.iter().filter(|&&class| class != 0);
        let finds_all = classes.all(|class| {
            self.classes.get(class).is_some_and(|label| {
                self.dictionary.can_access_id(reader.clearance(), label) == Ok(true)
            })
        });
        // The header retains identifiers after a row has expired.
        if finds_all && self.expired.is_empty() {
            unsettled.held.clear();
        }
        let targets = client::Targets {
            held: &self.references,
            missing: client::MissingTarget::Gone {
                loaded: &|r| self.loaded.contains(&r) || self.activated.contains(&r),
                reader: reader.clearance(),
            },
        };
        checked(client::settle_rows(
            &mut self.world,
            policy,
            plan,
            unsettled.unheld.into_iter().chain(unsettled.held),
            &mut self.dictionary,
            targets,
        ))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked_tasks() -> HostResult<(
        ExecutablePlan,
        commonfabric_core_compiler::PlanLock,
        RelationId,
        RelationId,
    )> {
        use commonfabric_core_compiler as compiler;

        let source = r#"import {type Confidential, type CurrentPrincipal, type Default, pattern, type PatternState} from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
interface Task { title: string }
interface Link { task?: Task }
interface State { pairs: Link[]; tasks: Confidential<Default<Task[], []>, Own> }
export const Links = pattern((s: PatternState<State>) => ({
  titles: s.pairs.map((l) => l.task?.title ?? "none"),
}));"#;
        let request = compiler::CompileRequest {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), source.into())].into(),
            lock: None,
            lock_mode: compiler::LockMode::Init,
            limits: Default::default(),
            edits: Default::default(),
        };
        let compiled = compiler::compile_in_process(&request);
        let compiler::CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compiled
        else {
            panic!("{compiled:?}")
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
        let lock = compiled.updated_lock;
        let [links, tasks] = ["pairs", "tasks"]
            .map(|name| RelationId(lock.relations.active[&format!("entry#Links.{name}")]));
        Ok((plan, lock, links, tasks))
    }

    #[test]
    fn a_partial_list_keeps_the_references_of_omitted_fields() -> HostResult<()> {
        let (plan, lock, links, tasks) = linked_tasks()?;
        let field = FieldId(lock.fields[&links.0].active["task"]);
        let slot = FieldUse {
            relation: links,
            field,
        };
        let mut values = client::TabValues::default();
        let row = client::tab_lists::TabRow {
            id: Id::from_bytes([1; 32]),
            fields: Default::default(),
        };
        values.lists.insert(links, vec![row]);
        assert!(!demand::stated_rows(&plan, &values).contains_key(&slot));
        let target = RowKey {
            relation: tasks,
            id: Id::from_bytes([2; 32]),
        };
        let reference = commonfabric_core_exec::Reference::Field {
            row: target,
            field: FieldId(lock.fields[&tasks.0].active["title"]),
            writable: false,
        };
        let value = commonfabric_core_exec::Value::Reference(reference);
        let field_value =
            commonfabric_core_exec::Datum::new(value, LabelDictionary::new().public());
        values.lists.get_mut(&links).unwrap()[0]
            .fields
            .insert(field, field_value);
        assert_eq!(
            demand::stated_rows(&plan, &values)[&slot],
            BTreeSet::from([[2; 32]])
        );
        values.lists.insert(links, vec![]);
        assert!(demand::stated_rows(&plan, &values)[&slot].is_empty());
        Ok(())
    }

    /// Bob has an optional reference to a task of Ana's, which Bob may not know
    /// of. A load decodes the reference before the task. Bob gets the same
    /// whether Ana's task still exists or not.
    #[test]
    fn a_reference_waits_for_the_last_row_of_its_load() -> HostResult<()> {
        use commonfabric_core_kernel::{Atom, Label};

        let (plan, lock, links, tasks) = linked_tasks()?;
        let field = |relation: RelationId, name: &str| lock.fields[&relation.0].active[name];

        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let mut labels = LabelStore::open(&store)?;
        let [ana, bob] = ["ana", "bob"].map(|name| {
            let label = Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                ..Default::default()
            };
            labels.write(&mut store, |tx| tx.intern_class(label))
        });
        let (ana, bob) = (ana?, bob?);
        let policy = BrowserPolicy {
            position: labels.position(),
            // The only policy that depends on the reader.
            bindings: plan.policies.iter().map(|(&id, _)| (id, bob)).collect(),
            access: commonfabric_core_exec::cfc::Access {
                facts: vec![Atom::User("bob".into())],
                ..Default::default()
            },
            ..Default::default()
        };
        let row = |relation, id: u8, field: u32, value, class| {
            let mut row = image::Row {
                id: [id; 32],
                version: 1,
                fields: [(field, value)].into(),
                field_labels: [(field, class)].into(),
                ..Default::default()
            };
            if relation == tasks {
                row.labels.existence = class;
            }
            ConfirmedRow { relation, row }
        };
        let target = field(links, "task");
        let read = |present: bool, activated: bool, expired: bool| -> HostResult<_> {
            let mut load = Projection::default();
            load.loaded.insert(links);
            let whole = if activated {
                &mut load.activated
            } else {
                &mut load.loaded
            };
            whole.insert(tasks);
            load.dictionary.advance_positions(policy.position)?;
            load.update(&plan, &policy, &labels, vec![], false)?;
            let link = row(links, 1, target, Stored::Ref([2; 32]), bob);
            let title = field(tasks, "title");
            let class = if expired { 0 } else { ana };
            let mut task = row(tasks, 2, title, Stored::Text(b"Ana's".to_vec()), class);
            task.row.expiry = expired.then_some(-1);
            let rows = [vec![link], if present { vec![task] } else { vec![] }];
            for rows in &rows {
                load.register(rows)?;
            }
            for rows in rows {
                load.update(&plan, &policy, &labels, rows, true)?;
            }
            load.settle(&plan, &policy, PrincipalId([2; 32]))?;
            let key = RowKey {
                relation: links,
                id: Id::from_bytes([1; 32]),
            };
            let link = load.world.rows[&key].fields[&FieldId(target)].clone();
            Ok((*link.value).clone())
        };
        for activated in [false, true] {
            for (present, expired) in [(true, false), (false, false), (true, true)] {
                let value = read(present, activated, expired)?;
                assert_eq!(value, commonfabric_core_exec::Value::Undefined);
            }
        }
        Ok(())
    }

    #[test]
    fn a_class_is_unused_when_its_last_row_leaves() {
        let mut uses = ClassUses::default();
        let row = |id: u8, classes: &[u32]| {
            let mut row = fixture::confirmed(1, 1).row;
            row.id = [id; 32];
            row.labels = Default::default();
            row.field_labels = (1..).zip(classes.iter().copied()).collect();
            row
        };
        uses.record(&row(1, &[7, 5, 7]));
        uses.record(&row(2, &[5, 7]));
        uses.record(&row(3, &[7, 9]));
        assert_eq!(uses.sets.len(), 2);
        assert!(uses.release(&[1; 32]).is_empty());
        assert!(uses.release(&[1; 32]).is_empty());
        // Another set still has class 7.
        assert_eq!(uses.release(&[2; 32]), [5]);
        // A new version of a row replaces the classes of the old one.
        uses.record(&row(3, &[9]));
        assert_eq!(uses.release(&[3; 32]), [9]);
        assert!(uses.sets.is_empty() && uses.classes.is_empty());
    }

    #[test]
    fn the_size_of_the_class_uses_follows_the_classes_of_each_set() {
        let mut uses = ClassUses::default();
        let mut row = fixture::confirmed(1, 1).row;
        row.field_labels = (1..=1000).map(|id| (id, id)).collect();
        uses.record(&row);
        let classes = uses.rows[&row.id].len();
        assert!(classes >= 1000);
        let bytes = uses.bytes();
        let scratch = uses.scratch.capacity();
        assert!(scratch >= classes);
        assert_eq!(
            bytes,
            uses.rows.capacity() * 64 + (1 + classes) * 128 + (classes + scratch) * 4
        );
        uses.record(&row);
        assert_eq!(uses.bytes(), bytes);
    }

    #[test]
    fn a_role_change_rechecks_editors_outside_the_written_rows() {
        let mut worlds = Worlds::default();
        assert_eq!(worlds.take_unread(), None);
        assert_eq!(worlds.take_unread(), Some(BTreeSet::new()));
        worlds.roles_changed();
        assert_eq!(worlds.take_unread(), None);
        assert_eq!(worlds.take_unread(), Some(BTreeSet::new()));
    }

    #[test]
    fn event_rows_follow_only_contiguous_batches_of_one_instance() {
        let relation = key(&fixture::fixture(), fixture::REL);
        let instance = [1; 32];
        let plan = PlanHash([2; 32]);
        let mut at = image::Positions::default();
        let mut kept = EventRows::default();
        kept.begin(instance, plan, 0, &at);
        let row = image::Row {
            id: [3; 32],
            owner: instance,
            ..Default::default()
        };
        let load = || Some(row.clone());
        let missing = || None;
        let cached = || panic!("Reloaded an unchanged row");
        assert_eq!(kept.read(relation, &row, load), Some(row.clone()));
        let mut report = BatchReport::default();
        report.durable.batch = 1;
        report.changed.push((relation, [4; 32]));
        kept.committed(&report);
        at.batch = 1;
        kept.begin(instance, plan, 0, &at);
        assert_eq!(kept.read(relation, &row, cached), Some(row.clone()));
        report.durable.batch = 2;
        report.changed.push((relation, row.id));
        kept.committed(&report);
        assert!(kept.read(relation, &row, missing).is_none());
        at.batch = 2;
        for (owner, version, writes, generation, batch) in [
            (instance, plan, 0, 0, 4),
            (instance, plan, 0, 1, 4),
            (instance, plan, 1, 1, 4),
            (instance, PlanHash([5; 32]), 1, 1, 4),
            ([6; 32], PlanHash([5; 32]), 1, 1, 4),
        ] {
            assert!(kept.read(relation, &row, load).is_some());
            at.generation = generation;
            at.batch = batch;
            kept.begin(owner, version, writes, &at);
            assert!(kept.read(relation, &row, missing).is_none());
        }
    }

    #[test]
    fn a_prefix_expires_on_an_unlogged_write_or_another_connection() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("db");
        let mut store = Store::open(&path)?;
        let source = fixture::fixture();
        store.install_plan(&source)?;
        let relation = key(&source, fixture::REL);
        let prior = Prefix::writer(&store).unwrap();
        let reader = store.projection_reader()?;
        assert_ne!(Prefix::writer(reader.store()).unwrap(), prior);
        store.finish_projection(reader);

        let mut row = empty([42; 32], [1; 32], 0, &store.indexes(relation)?);
        row.version = 1;
        row.fields.insert(fixture::KEY.0, Stored::Int(1));
        store.write(|w| w.upsert(relation, &row))?;
        let written = Prefix::writer(&store).unwrap();
        assert_ne!(prior, written);

        rusqlite::Connection::open(path)?.execute_batch("PRAGMA user_version = 1")?;
        assert_ne!(Prefix::writer(&store).unwrap(), written);
        Ok(())
    }

    #[test]
    fn page_rows_follow_the_reader_and_reload_an_edited_row() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let source = fixture::fixture();
        store.install_plan(&source)?;
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let relation = key(&source, fixture::REL);
        let labels = LabelStore::open(&store)?;
        let policy = BrowserPolicy {
            instance: [1; 32],
            position: labels.position(),
            ..Default::default()
        };
        let image = MemoryImage::new(Default::default());
        let mut worlds = Worlds::default();
        let id = [42; 32];
        let mut row = empty(id, [1; 32], 0, &store.indexes(relation)?);
        row.version = 1;
        row.fields.insert(fixture::KEY.0, Stored::Int(1));
        store.write(|w| w.upsert(relation, &row))?;
        let read = |worlds: &mut Worlds, store: &Store, viewer| -> HostResult<_> {
            let mut projection = worlds.project(
                &plan,
                PrincipalId([viewer; 32]),
                &policy,
                &labels,
                image.sequenced(),
                None,
            )?;
            projection.inspected.insert(fixture::REL, 1);
            let (found, work) = store
                .read_counted(|s| projection.pages.get(image.sequenced(), s, relation, &id))?;
            Ok((found.map(|r| r.version), work.rows_decoded))
        };
        assert_eq!(read(&mut worlds, &store, 1)?, (Some(1), 1));
        assert_eq!(read(&mut worlds, &store, 1)?, (Some(1), 0));
        assert_eq!(read(&mut worlds, &store, 2)?, (Some(1), 1));
        row.version = 2;
        row.fields.insert(fixture::KEY.0, Stored::Int(2));
        store.write(|w| w.upsert(relation, &row))?;
        worlds.mark_changed([(relation, id)].into_iter());
        for viewer in [1, 2] {
            assert_eq!(read(&mut worlds, &store, viewer)?, (Some(2), 1));
        }
        let window = |worlds: &Worlds| {
            worlds
                .window_row(
                    image.sequenced(),
                    plan.hash(),
                    policy.instance,
                    (relation, id),
                )
                .map(|row| row.version)
        };
        assert_eq!(window(&worlds), None);
        for entry in worlds.entries.values_mut() {
            entry.inspected.insert(fixture::REL, 2);
        }
        assert_eq!(window(&worlds), Some(2));
        let before = image::Row::from(row.clone());
        row.version = 3;
        row.fields.insert(fixture::KEY.0, Stored::Int(3));
        store.write(|w| w.upsert(relation, &row))?;
        worlds.mark_changed([(relation, id)].into_iter());
        assert_eq!(window(&worlds), None);
        let released = worlds.refresh_pages(&store, relation, before).unwrap();
        assert_eq!(window(&worlds), Some(3));
        assert!(released.at(image.sequenced(), relation, &[1; 32]));
        assert!(!released.at(image.sequenced(), relation, &[2; 32]));
        assert_eq!(released.count(), 2);
        let (fresh, work) = store.read_counted(|s| {
            PageRows::default().read_page(image.sequenced(), s, Some(&released), relation, &id)
        })?;
        assert_eq!(fresh.unwrap().version, 3);
        assert_eq!(work.rows_decoded, 0);
        for viewer in [1, 2] {
            assert_eq!(read(&mut worlds, &store, viewer)?, (Some(3), 0));
        }
        let before = image::Row::from(row.clone());
        row.version = 4;
        row.owner = [2; 32];
        store.write(|w| w.upsert(relation, &row))?;
        worlds.mark_changed([(relation, id)].into_iter());
        assert!(worlds.refresh_pages(&store, relation, before).is_none());
        assert_eq!(read(&mut worlds, &store, 1)?, (Some(4), 1));
        Ok(())
    }

    #[test]
    fn a_window_reads_promoted_rows_without_another_store_lookup() -> HostResult<()> {
        let mut store = Store::open_in_memory()?;
        let plan = fixture::fixture();
        store.install_plan(&plan)?;
        let relation = key(&plan, fixture::REL);
        let row = fixture::confirmed(1, 2).row;
        let head = store.read(|s| s.image_positions())?;
        let mut image = MemoryImage::new(head.clone());
        let columns = client::storage_columns(&plan, fixture::REL).unwrap();
        let data = image
            .accounting()
            .build_relation(relation, &columns, [row.clone()])?;
        image.install_relation(data, &head, &[])?;
        let mut pages = PageRows::default();
        let (_, empty) = store.read_counted(|_| Ok(()))?;
        let ((found, missing), work) = store.read_counted(|s| {
            let root = image.sequenced();
            Ok((
                pages.get(root, s, relation, &row.id)?,
                pages.get(root, s, relation, &[99; 32])?,
            ))
        })?;
        assert_eq!(found.as_ref(), Some(&row));
        assert!(missing.is_none());
        assert_eq!(work.rows_read, empty.rows_read);
        assert_eq!(work.read_steps, empty.read_steps);
        assert!(pages.rows.is_empty());

        pages.remember((relation, row.id), &fixture::confirmed(1, 1).row);
        let current = store.read(|s| pages.get(image.sequenced(), s, relation, &row.id))?;
        assert_eq!(current, Some(row));
        Ok(())
    }

    #[test]
    fn page_rows_distinguish_absent_ids_from_storage_errors() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let source = fixture::fixture();
        store.install_plan(&source)?;
        let mut pages = PageRows::default();
        let image = MemoryImage::new(Default::default());
        let absent = store
            .read(|s| pages.get(image.sequenced(), s, key(&source, fixture::REL), &[1; 32]))?;
        assert!(absent.is_none());
        let unknown = key(&source, RelationId(u32::MAX));
        assert!(
            store
                .read(|s| pages.get(image.sequenced(), s, unknown, &[1; 32]))
                .is_err()
        );
        assert!(pages.rows.is_empty());
        Ok(())
    }

    #[test]
    fn page_rows_bound_large_payloads_including_nested_records() {
        let relation = key(&fixture::fixture(), fixture::REL);
        let mut pages = PageRows::default();
        let mut row = image::Row::default();
        for field in [
            Stored::Bytes(vec![0; PageRows::BYTES]),
            Stored::Array(vec![Some(Stored::Record([(0, Stored::Unit)].into())); 2048]),
        ] {
            row.fields.insert(0, field);
            pages.remember((relation, row.id), &row);
            assert!(pages.rows.is_empty());
            assert_eq!(pages.bytes, 0);
        }
        row.fields.insert(
            0,
            Stored::Array(vec![Some(Stored::Record([(0, Stored::Unit)].into()))]),
        );
        pages.remember((relation, row.id), &row);
        assert_eq!(pages.rows.len(), 1);
        assert!(pages.bytes >= 1024);
        // A window and the full list can use the same stored row.
        let retained = pages.bytes;
        pages.remember((relation, row.id), &row);
        assert_eq!(pages.bytes, retained);
        pages.forget((relation, row.id));
        assert_eq!(pages.bytes, 0);
        let mut pages = PageRows::default();
        row.fields.clear();
        for id in 0..=PageRows::LIMIT {
            row.id[..8].copy_from_slice(&(id as u64).to_le_bytes());
            pages.remember((relation, row.id), &row);
        }
        assert_eq!(pages.rows.len(), PageRows::LIMIT);
        assert!(pages.bytes > 0 && pages.bytes <= PageRows::BYTES);
    }

    #[test]
    fn write_io_budget_one_relation_hydrates_on_the_caller() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let plan = fixture::fixture();
        store.install_plan(&plan)?;
        let mut image = load(&store)?;
        let before = binding::thread_io();
        let workers = READER_THREADS.get();
        promote(
            &Default::default(),
            &mut image,
            &store,
            &plan,
            [fixture::REL].into(),
        )?;
        assert!(
            image
                .sequenced()
                .relation(key(&plan, fixture::REL))
                .is_some()
        );
        assert_eq!(READER_THREADS.get(), workers);
        assert_eq!(binding::thread_io().opens, before.opens);
        Ok(())
    }

    #[test]
    fn hydration_counts_probes_and_preserves_blobs_and_reference_labels() -> HostResult<()> {
        for sizes in [&[512usize][..], &[1025], &[1025, 1], &[1025, 513]] {
            let dir = tempfile::tempdir()?;
            let mut store = Store::open(dir.path().join("db"))?;
            let mut plan = fixture::fixture();
            let text = TypeId(plan.types.len() as u32);
            plan.types.push(TypeDef::String);
            let mut def = plan.relations[&fixture::REL].clone();
            let mut field = def.fields[&fixture::KEY].clone();
            field.ty = fixture::field(text);
            def.fields.insert(FieldId(1), field.clone());
            field.ty = fixture::field(fixture::REF);
            def.fields.insert(FieldId(2), field);
            plan.types[fixture::ROW.0 as usize] = TypeDef::Row {
                fields: def.fields.iter().map(|(&k, v)| (k, v.ty.clone())).collect(),
            };
            // A labeled row reference names a single target relation.
            plan.relations.insert(fixture::REL, def.clone());
            if sizes.len() == 2 {
                def.row_type = TypeId(plan.types.len() as u32);
                plan.types.push(plan.types[fixture::ROW.0 as usize].clone());
                plan.relations.insert(RelationId(1), def);
            }
            store.install_plan(&plan)?;
            let blob = Stored::Text(vec![b'x'; 2048]);
            let target = [9; 32];
            for (&r, &size) in plan.relations.keys().zip(sizes) {
                let indexes = store.indexes(key(&plan, r))?;
                let mut row = Row {
                    version: 1,
                    fields: [
                        (0, Stored::Int(7)),
                        (1, blob.clone()),
                        (2, Stored::Ref(target)),
                    ]
                    .into(),
                    reference_labels: [(
                        2,
                        binding::ReferenceLabels {
                            link: 3,
                            supplier: 4,
                            requirement: 5,
                        },
                    )]
                    .into(),
                    ..empty([0; 32], [0; 32], 0, &indexes)
                };
                for start in (0..size).step_by(128) {
                    store.write(|w| {
                        for i in start..(start + 128).min(size) {
                            row.id[..8].copy_from_slice(&(i as u64).to_be_bytes());
                            w.upsert(key(&plan, r), &row)?;
                        }
                        Ok(())
                    })?;
                }
            }
            let mut image = load(&store)?;
            let deps = engine::Dependencies::default();
            let readers = READER_THREADS.get();
            DECODER_THREADS.with(|ids| ids.lock().unwrap().clear());
            let before = binding::thread_io();
            let work = promote_counted(
                &deps,
                &mut image,
                &store,
                &plan,
                plan.relations.keys().copied().collect(),
            )?;
            let parallel = sizes.len() > 1
                && sizes.iter().all(|&n| n > 512)
                && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
            assert_eq!(READER_THREADS.get() - readers, if parallel { 2 } else { 0 });
            assert_eq!(
                DECODER_THREADS.with(|ids| ids.lock().unwrap().len()),
                if parallel { 3 } else { 0 }
            );
            let total = sizes.iter().sum::<usize>();
            assert_eq!(work.rows_decoded, total as u64);
            if !parallel {
                let after = binding::thread_io();
                assert_eq!(after.opens, before.opens);
                assert_eq!(work.bytes_read, after.bytes_read - before.bytes_read);
            }
            assert_eq!(deps.lock().unwrap().count(&Target::Handle(target)), total);
            for (&r, &size) in plan.relations.keys().zip(sizes) {
                let loaded = image.sequenced().relation(key(&plan, r)).unwrap();
                assert_eq!(loaded.slots().count(), size);
                for slot in loaded.slots() {
                    assert_eq!(
                        loaded.reference_labels(slot, 2),
                        Some(image::ReferenceLabels {
                            link: 3,
                            supplier: 4,
                            requirement: 5
                        })
                    );
                    assert_eq!(loaded.field(slot, 2), Some(Stored::Ref(target)));
                }
                assert_eq!(
                    loaded.field(loaded.slots().last().unwrap(), 1),
                    Some(blob.clone())
                );
            }
        }
        Ok(())
    }

    impl Worlds {
        pub(crate) fn mark_projection(&mut self) -> Option<bool> {
            let projection = self.entries.values_mut().next()?;
            Some(
                projection
                    .classes
                    .insert(42, projection.dictionary.public())
                    .is_some(),
            )
        }

        /// Returns whether the projection retained its class table and how
        /// many rows it exposes at this head, time and plan.
        pub(crate) fn probe_projection(
            &mut self,
            batch: u64,
            time: u64,
            changed: bool,
        ) -> HostResult<(bool, usize)> {
            let labels = LabelStore::default();
            let policy = BrowserPolicy {
                time,
                position: labels.position(),
                ..Default::default()
            };
            let mut source = fixture::fixture();
            if changed {
                source.constants[0] = Constant::Value {
                    ty: fixture::INT,
                    value: Literal::Int { value: 99 },
                };
            }
            let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
            let positions = image::Positions {
                batch,
                ..Default::default()
            };
            let mut image = MemoryImage::new(positions.clone());
            let mut row = fixture::confirmed(1, 1).row;
            row.expiry = Some(10);
            let columns = client::storage_columns(&source, fixture::REL).unwrap();
            let relation =
                image
                    .accounting()
                    .build_relation(key(&source, fixture::REL), &columns, [row])?;
            image.install_relation(relation, &positions, &[])?;
            let projection = &mut *self.project(
                &plan,
                PrincipalId([9; 32]),
                &policy,
                &labels,
                image.sequenced(),
                None,
            )?;
            let reused = projection
                .classes
                .insert(42, projection.dictionary.public())
                .is_some();
            Ok((reused, projection.world.rows.len()))
        }
    }

    #[test]
    fn cached_integrity_clearances_follow_the_current_session_facts_and_time() -> HostResult<()> {
        let mut source = fixture::fixture();
        let id = PolicyId(1);
        let integrity = IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind: atom_kind::AUTHORED_BY,
                parameters: vec![AtomParameter::Context {
                    value: ContextValue::Principal,
                }],
                guards: Default::default(),
                evidence: Default::default(),
            },
        };
        let labels = LabelStore::default();
        let mut policy = BrowserPolicy {
            position: labels.position(),
            floors: [(id, integrity_floor(&integrity, "reader").unwrap())].into(),
            ..Default::default()
        };
        source.policies.insert(
            id,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: Default::default(),
                },
                integrity,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let image = MemoryImage::new(Default::default());
        let fact = Atom::User("reader".into());
        let label = FactoredLabel::new(
            Label {
                confidentiality: vec![vec![fact.clone()], vec![Atom::Expires(10)]],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "reader".into(),
                    message_id: None,
                }],
            },
            vec![],
        )?;
        let mut worlds = Worlds::default();
        for (time, granted, expected) in [
            (10, true, true),
            (10, false, false),
            (10, true, true),
            (11, true, false),
        ] {
            policy.time = time;
            policy.access.facts = granted.then(|| fact.clone()).into_iter().collect();
            let read = |cache: &mut Worlds| -> HostResult<bool> {
                let projection = &mut *cache.project(
                    &plan,
                    PrincipalId([9; 32]),
                    &policy,
                    &labels,
                    image.sequenced(),
                    None,
                )?;
                Ok(projection.world.integrity[&id].allows(&label))
            };
            assert_eq!(read(&mut Worlds::default())?, expected);
            assert_eq!(read(&mut worlds)?, expected);
        }
        Ok(())
    }

    #[test]
    fn only_claim_consumption_preserves_the_viewers_dictionary() -> HostResult<()> {
        use commonfabric_core_store::labels::{ConsumedClaim, Grant};
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let mut labels = LabelStore::open(&store)?;
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let image = MemoryImage::new(Default::default());
        let mut worlds = Worlds::default();
        let mut project = |viewer, labels: &LabelStore, policy_revision| -> HostResult<_> {
            let mut policy = BrowserPolicy {
                position: labels.position(),
                ..Default::default()
            };
            policy.position.policy += policy_revision;
            let projection = worlds.project(
                &plan,
                PrincipalId([viewer; 32]),
                &policy,
                labels,
                image.sequenced(),
                None,
            )?;
            Ok(projection.dictionary.public())
        };
        let original = project(1, &labels, 0)?;
        assert_ne!(original, project(2, &labels, 0)?);
        labels.write(&mut store, |tx| {
            tx.record_consumed_claim(ConsumedClaim {
                class: 0,
                id: [9; 32],
            })
        })?;
        assert_eq!(original, project(1, &labels, 0)?);
        labels.write(&mut store, |tx| {
            tx.record_grant(Grant {
                id: [1; 32],
                kind: "read".into(),
                resource: [8; 32],
                grantee: Atom::User("reader".into()),
                deadline: None,
            })
        })?;
        let granted = project(1, &labels, 0)?;
        assert_ne!(original, granted);
        labels.write(&mut store, |tx| tx.record_revocation([1; 32]))?;
        let revoked = project(1, &labels, 0)?;
        assert_ne!(granted, revoked);
        assert_ne!(revoked, project(1, &labels, 1)?);
        Ok(())
    }

    #[test]
    fn a_contiguous_relabel_drops_old_classes_and_a_grant_change_rebuilds() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let mut labels = LabelStore::open(&store)?;
        let private = labels.write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                ..Default::default()
            })
        })?;
        let mut policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let mut worlds = Worlds::default();
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let relation = key(&source, fixture::REL);
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let mut row = Row {
            id: [1; 32],
            partition: 0,
            owner: [0; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 1,
            occurrence: None,
            fields: [(fixture::KEY.0, Stored::Int(7))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: Default::default(),
        };
        row.labels.existence = private;
        for batch in [1, 2, 2] {
            let head = image::Positions {
                batch,
                ..Default::default()
            };
            let mut image = MemoryImage::new(head.clone());
            let data =
                image
                    .accounting()
                    .build_relation(relation, &columns, [row.clone().into()])?;
            image.install_relation(data, &head, &[])?;
            let mut guard = worlds.project(
                &plan,
                PrincipalId([9; 32]),
                &policy,
                &labels,
                image.sequenced(),
                None,
            )?;
            let projection = &mut *guard;
            assert_eq!(projection.world.rows.len(), 1);
            assert_eq!(projection.classes.contains_key(&private), batch == 1);
            if batch == 1 {
                row.version += 1;
                row.labels.existence = 0;
                let mut event = EventOverlay::new(EventOutcome::Accepted(vec![]));
                event.upserts.push((relation, row.clone()));
                drop(guard);
                worlds.observe(&event);
                worlds.advance(0, 2);
            } else {
                assert!(
                    projection
                        .classes
                        .insert(private, projection.dictionary.public())
                        .is_none()
                );
                policy.position.grants += 1;
            }
        }
        Ok(())
    }

    /// A call's state and another row can have the same class. The class leaves
    /// the checks of the other rows together with the last of these.
    #[test]
    fn the_class_of_a_call_does_not_stay_with_the_other_rows() -> HostResult<()> {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {rooms:Default<{name:string}[],[]>; marks:Default<number,0>}
const mark=handler<{by:number},State>(({by},s)=>{s.marks+=by;});
export const Page=pattern((s:PatternState<State>)=>{
 const marking=mark(s);
 return {marking,rooms:s.rooms,pending:once(marking,{by:1}).pending};
});"#;
        let compiled = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), code.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(bundle),
            ..
        } = compiled
        else {
            panic!("{compiled:?}")
        };
        let source = commonfabric_core_ir::plan::decode_executable(&bundle.plan_bytes).unwrap();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let relation = |state: bool| {
            let mut relations = source.relations.iter().filter(|(id, relation)| {
                calls::caller(&source, **id).is_some() == state
                    && relation
                        .fields
                        .values()
                        .all(|field| field.default.is_none())
            });
            *relations.next().unwrap().0
        };
        let (calls, rooms) = (relation(true), relation(false));
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let mut labels = LabelStore::open(&store)?;
        let by = |name: &str| client::supplied_label(name.into());
        let interned = labels.intern_labels(&mut store, &[by("ana"), by("bo")])?;
        let [ana, bo] = interned[..] else {
            panic!("Missing class")
        };
        let instance = [7; 32];
        let policy = BrowserPolicy {
            instance,
            position: labels.position(),
            ..Default::default()
        };
        let row = |id: u8, relation: RelationId, version, class| {
            let mut row = image::Row {
                id: [id; 32],
                owner: instance,
                version,
                ..Default::default()
            };
            row.labels.existence = class;
            for (field, def) in &source.relations[&relation].fields {
                let value = match &source.types[def.ty.ty.0 as usize] {
                    _ if def.ty.optional => continue,
                    TypeDef::Bytes => Stored::Bytes(instance.to_vec()),
                    TypeDef::String => Stored::Text("hall".into()),
                    _ => Stored::Int(1),
                };
                row.fields.insert(field.0, value);
            }
            row
        };
        let mut worlds = Worlds::default();
        // The classes of the room and of the call, those that a session checks
        // for the rooms, and how often the page loads its rows.
        for (batch, (room, call, checked, loads)) in (1..).zip([
            (ana, ana, vec![ana], 1),
            (bo, ana, vec![bo], 1),
            (bo, bo, vec![bo], 0),
            (bo, ana, vec![bo], 0),
        ]) {
            let head = image::Positions {
                batch,
                ..Default::default()
            };
            let mut image = MemoryImage::new(head.clone());
            for &id in source.relations.keys() {
                let rows = match id {
                    id if id == rooms => vec![row(1, rooms, batch as i64, room)],
                    id if id == calls => vec![row(2, calls, batch as i64, call)],
                    _ => vec![],
                };
                let columns = client::storage_columns(&source, id).unwrap();
                let data = (image.accounting()).build_relation(key(&source, id), &columns, rows)?;
                image.install_relation(data, &head, &[])?;
            }
            let read = |worlds: &mut Worlds| -> HostResult<_> {
                LOADS.set(0);
                let mut viewer = columns::Viewer::from(PrincipalId([9; 32]));
                viewer.reader.instance = Some(instance);
                let root = image.sequenced();
                let guard = worlds.project(&plan, viewer, &policy, &labels, root, None)?;
                let mut classes = guard.row_classes();
                classes.retain(|&class| class != 0);
                assert_eq!(guard.states.len(), 1);
                drop(guard);
                Ok((classes, worlds.copies(), LOADS.get()))
            };
            let (classes, kept, loaded) = read(&mut worlds)?;
            let (_, fresh, _) = read(&mut Worlds::default())?;
            assert_eq!(classes, checked, "{batch}");
            assert_eq!(kept, fresh, "{batch}");
            assert_eq!(loaded, loads, "{batch}");
            let edited = [
                (key(&source, rooms), [1; 32]),
                (key(&source, calls), [2; 32]),
            ];
            worlds.mark_changed(edited.into_iter());
            worlds.settle();
            worlds.advance(0, batch + 1);
        }
        Ok(())
    }

    /// One row refers to another, which is removed, comes back, and gets other
    /// readers. A kept projection tells the same as a new one.
    #[test]
    fn a_missing_row_is_gone_for_a_kept_projection_and_for_a_new_one() -> HostResult<()> {
        let mut source = fixture::fixture();
        let links = RelationId(1);
        let mut relation = source.relations[&fixture::REL].clone();
        relation.row_type = TypeId(source.types.len() as u32);
        let reference = fixture::field(fixture::REF);
        relation.fields.get_mut(&fixture::KEY).unwrap().ty = reference.clone();
        source.types.push(TypeDef::Row {
            fields: [(fixture::KEY, reference)].into(),
        });
        source.relations.insert(links, relation);
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let mut labels = LabelStore::open(&store)?;
        let label = Label {
            confidentiality: vec![vec![Atom::User("others".into())]],
            ..Default::default()
        };
        let others = labels.write(&mut store, |tx| tx.intern_class(label))?;
        let target = RowKey {
            relation: fixture::REL,
            id: Id::from_bytes(fixture::confirmed(1, 1).row.id),
        };
        let mut cache = Worlds::default();
        // The target's reader class and expiry, and whether this reader finds it.
        let steps = [
            (Some(0), None, true),
            // An edit can end the row without changing its readers.
            (Some(0), Some(4), false),
            (Some(0), Some(5), true),
            (None, None, false),
            (Some(0), None, true),
            (Some(others), None, false),
            // An edit of the target changes nothing for this reader.
            (Some(others), None, false),
            (Some(0), None, true),
        ];
        for (batch, (class, expiry, found)) in (1..).zip(steps) {
            let policy = BrowserPolicy {
                position: labels.position(),
                time: 5,
                ..Default::default()
            };
            let head = image::Positions {
                batch,
                ..Default::default()
            };
            let mut image = MemoryImage::new(head.clone());
            let row = class.map(|class| {
                let mut row = fixture::confirmed(1, 1).row;
                row.version = batch as i64;
                row.labels.existence = class;
                row.expiry = expiry;
                row
            });
            let link = image::Row {
                id: [2; 32],
                fields: [(fixture::KEY.0, Stored::Ref(*target.id.as_bytes()))].into(),
                ..Default::default()
            };
            let changed = (key(&source, fixture::REL), *target.id.as_bytes());
            cache.mark_changed([changed].into_iter());
            cache.advance(0, batch);
            let rows = 1 + usize::from(
                row.is_some() && expiry.is_none_or(|end| end >= policy.time as i64),
            );
            for (r, row) in [(fixture::REL, row), (links, Some(link))] {
                let columns = client::storage_columns(&source, r).unwrap();
                let data = image
                    .accounting()
                    .build_relation(key(&source, r), &columns, row)?;
                image.install_relation(data, &head, &[])?;
            }
            let read = |worlds: &mut Worlds| {
                let root = image.sequenced();
                worlds
                    .project(&plan, PrincipalId([9; 32]), &policy, &labels, root, None)
                    .map(|p| {
                        let world = &p.world;
                        (world.rows.len(), !world.tombstones.contains_key(&target))
                    })
            };
            // The loaded link still needs its target when the page defers the list.
            let deferred = Worlds::default()
                .project_without(
                    &[fixture::REL].into(),
                    &plan,
                    PrincipalId([9; 32]),
                    &policy,
                    &labels,
                    image.sequenced(),
                    None,
                )
                .map(|p| p.world.rows.len());
            assert_eq!(deferred?, rows, "deferred batch {batch}");
            assert_eq!(
                read(&mut Worlds::default())?,
                (rows, found),
                "batch {batch}"
            );
            assert_eq!(read(&mut cache)?, (rows, found), "batch {batch}");
        }
        Ok(())
    }

    #[test]
    fn projection_resolves_forward_references_only_to_visible_rows_across_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let mut plan = fixture::fixture();
        let relation = plan.relations.get_mut(&fixture::REL).unwrap();
        relation.fields.get_mut(&fixture::KEY).unwrap().ty = fixture::field(fixture::REF);
        let columns = client::storage_columns(&plan, fixture::REL).unwrap();
        let id = |n: u32| {
            let mut bytes = [0; 32];
            bytes[..4].copy_from_slice(&n.to_be_bytes());
            bytes
        };
        for partition in [0, 1] {
            let mut image = MemoryImage::new(Default::default());
            let rows = (0..513).map(|n| image::Row {
                id: id(n),
                partition: if n == 512 { partition } else { 0 },
                fields: [(fixture::KEY.0, Stored::Ref(id(512)))].into(),
                ..Default::default()
            });
            let relation = image
                .accounting()
                .build_relation(key(&plan, fixture::REL), &columns, rows)
                .unwrap();
            image
                .install_relation(relation, &Default::default(), &[])
                .unwrap();
            let principal = PrincipalId([9; 32]);
            let mut projection = Projection {
                loaded: [fixture::REL].into(),
                ..Default::default()
            };
            projection
                .dictionary
                .advance_positions(policy.position)
                .unwrap();
            let result = projection.load(
                &plan,
                &policy,
                &labels,
                image.sequenced(),
                principal.into(),
                vec![],
            );
            result.unwrap();
            projection.settle(&plan, &policy, principal).unwrap();
            if partition != 0 {
                // The rows stay. The one that they refer to is gone for them.
                let target = RowKey {
                    relation: fixture::REL,
                    id: Id::from_bytes(id(512)),
                };
                assert_eq!(projection.world.rows.len(), 512);
                assert!(projection.world.tombstones.contains_key(&target));
                continue;
            }
            let all = super::rows(image.sequenced(), &plan, principal, [fixture::REL]).unwrap();
            let expected = client::materialize(
                &policy,
                &plan,
                all,
                &mut projection.dictionary,
                &projection.classes,
            )
            .unwrap();
            assert_eq!(projection.world.rows.len(), 513);
            for (key, row) in &expected.rows {
                assert_eq!(&projection.world.rows[key], row);
            }
        }
    }

    #[test]
    fn reused_projections_respect_expiry_in_both_time_directions_and_retry_failed_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let mut image = MemoryImage::new(Default::default());
        let mut row = fixture::confirmed(1, 1).row;
        row.expiry = Some(10);
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let relation = image
            .accounting()
            .build_relation(key(&source, fixture::REL), &columns, [row])
            .unwrap();
        image
            .install_relation(relation, &Default::default(), &[])
            .unwrap();
        let mut cache = Worlds::default();
        let principal = PrincipalId([9; 32]);
        let mut policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        for (time, expected) in [(9, 1), (10, 1), (11, 0), (9, 1)] {
            policy.time = time;
            let projection = &mut *cache
                .project(&plan, principal, &policy, &labels, image.sequenced(), None)
                .unwrap();
            assert_eq!(projection.world.rows.len(), expected);
        }
        // A missing class must not leave a half-built world for the retry.
        policy.time = 8;
        policy.bindings.insert(PolicyId(1), u32::MAX);
        assert!(
            cache
                .project(&plan, principal, &policy, &labels, image.sequenced(), None)
                .is_err()
        );
        policy.bindings.clear();
        let retry = cache
            .project(&plan, principal, &policy, &labels, image.sequenced(), None)
            .unwrap();
        assert_eq!(retry.world.rows.len(), 1);
    }

    #[test]
    fn editing_a_private_control_reuses_the_other_rows_until_a_class_disappears() -> HostResult<()>
    {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let mut labels = LabelStore::open(&store)?;
        let private = labels.write(&mut store, |tx| tx.intern_class(private("reader")))?;
        let mut source = fixture::fixture();
        source.relations.get_mut(&fixture::REL).unwrap().scope = Scope::PerUser;
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let viewer = PrincipalId([9; 32]);
        let relation = key(&source, fixture::REL);
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let mut other = fixture::confirmed(1, 1).row;
        other.owner = viewer.0;
        other.partition = partition(viewer);
        let id = RowKey {
            relation: fixture::REL,
            id: Id::from_bytes(other.id),
        };
        let mut cache = Worlds::default();
        let mut saved = None;
        for batch in 1..=3 {
            let mut edited = other.clone();
            edited.id = [2; 32];
            edited.version = batch as i64;
            if batch < 3 {
                edited.labels.existence = private;
            }
            if batch > 1 {
                cache.mark_changed(std::iter::once((relation, edited.id)));
                cache.advance(0, batch);
            }
            let head = image::Positions {
                batch,
                ..Default::default()
            };
            let mut image = MemoryImage::new(head.clone());
            let data =
                image
                    .accounting()
                    .build_relation(relation, &columns, [other.clone(), edited])?;
            image.install_relation(data, &head, &[])?;
            let projection =
                cache.project(&plan, viewer, &policy, &labels, image.sequenced(), None)?;
            assert_eq!(projection.classes.contains_key(&private), batch < 3);
            let value = &projection.world.rows[&id].fields[&fixture::KEY].value;
            if let Some(prior) = &saved {
                assert_eq!(std::rc::Rc::ptr_eq(value, prior), batch == 2);
            }
            saved = Some(value.clone());
        }
        Ok(())
    }

    #[test]
    fn wal_retry_discards_a_predecessor_materialized_by_a_declined_event() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let source = fixture::fixture();
        store.install_plan(&source)?;
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let relation = key(&source, fixture::REL);
        let mut row = empty([1; 32], [0; 32], 0, &store.indexes(relation)?);
        row.fields.insert(fixture::KEY.0, Stored::Int(7));
        let mut image = load(&store)?;
        let head = image.sequenced().positions().clone();
        let mut columns = client::storage_columns(&source, fixture::REL).unwrap();
        columns.indexes = store.image_indexes(relation)?;
        let data = image.accounting().build_relation(relation, &columns, [])?;
        image.install_relation(data, &head, &[])?;
        let root = image.sequenced().clone();
        let labels = LabelStore::open(&store)?;
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let viewer = PrincipalId([9; 32]);
        let mut cache = Worlds::default();
        // Only the attempt containing the write exceeds the physical WAL budget.
        rusqlite::Connection::open(store.path())?.execute_batch(&format!(
            "CREATE TABLE padding(data BLOB);
             CREATE TRIGGER oversized AFTER INSERT ON change_index BEGIN
               INSERT INTO padding VALUES(zeroblob({}));
             END;",
            binding::COMMIT_PAGES * 4096,
        ))?;
        let event = |ingress| QueuedEvent {
            ingress,
            principal: viewer.0,
            target: vec![1],
            retry_key: None,
            plan_hash: plan.hash().0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 1,
            random_seed: [1; 32],
            provenance: None,
        };
        let report = Sequencer::open(&mut store, Default::default())?.submit_with_image(
            vec![event(1), event(2)],
            &mut |event: &QueuedEvent, view: &mut OverlayView<'_>| {
                let outcome = if event.ingress == 1 {
                    let mut write = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    write.upserts.push((relation, row.clone()));
                    write
                } else {
                    let projected = cache
                        .project(&plan, viewer, &policy, &labels, &root, Some(view))
                        .unwrap();
                    assert_eq!(projected.world.rows.len(), 1);
                    EventOverlay::new(EventOutcome::Refused(RefusalReason::Fault))
                };
                cache.observe(&outcome);
                Ok(outcome)
            },
            BatchOptions::default(),
            &mut image,
        )?;
        assert_eq!(
            report.outcomes[0].1,
            EventOutcome::Refused(RefusalReason::CommitPages)
        );
        assert_eq!(
            report.outcomes[1].1,
            EventOutcome::Refused(RefusalReason::Fault)
        );
        cache.committed(&report);
        let after = cache.project(&plan, viewer, &policy, &labels, image.sequenced(), None)?;
        assert!(after.world.rows.is_empty());
        Ok(())
    }

    #[test]
    fn projection_cache_reserves_room_for_oversized_collaborative_history() {
        use commonfabric_core_ir::collaborative::{Change, Edit};
        let mut projection = Projection::default();
        let key = RowKey {
            relation: fixture::REL,
            id: Id::from_bytes([1; 32]),
        };
        let state = projection
            .world
            .text
            .entry((key, fixture::KEY))
            .or_default();
        let change = Change {
            from: 0,
            to: 32 * 1024,
            insert: vec![65; 32 * 1024],
        };
        for _ in 0..=MAX_CACHED_PROJECTION_BYTES / (64 * 1024) {
            state
                .edits
                .push(Edit::new(change.to, vec![change.clone()]).unwrap());
        }
        let mut cache = Worlds::default();
        cache.retain_projection(
            &fixture::fixture(),
            (LineageId([1; 32]), [0; 32], [1; 32]),
            Box::new(projection),
        );
        assert!(cache.entries.values().all(|e| e.dormant));
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn projection_cache_reserves_room_for_oversized_expired_row_references() {
        let mut projection = Projection::default();
        projection.expired.insert(fixture::REL);
        for n in 0..=MAX_CACHED_PROJECTION_BYTES / size_of::<([u8; 32], RelationId)>() {
            let mut id = [0; 32];
            id[..size_of::<usize>()].copy_from_slice(&n.to_be_bytes());
            projection.references.insert(id, fixture::REL);
        }
        assert!(projection.world.rows.is_empty());
        let mut cache = Worlds::default();
        cache.retain_projection(
            &fixture::fixture(),
            (LineageId([1; 32]), [0; 32], [1; 32]),
            Box::new(projection),
        );
        assert!(cache.entries.values().all(|e| e.dormant));
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn projection_cache_reserves_room_after_a_seek_duplicates_long_keys() {
        use commonfabric_core_exec::Datum;
        use fixture::{HANDLER, KEY};

        let plan = fixture::seek_plan();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let first = fixture::baseline(&plan);
        let mut projection = Projection::default();
        let rows = (1..=6)
            .map(|n| {
                let mut row = fixture::confirmed(n, 1);
                let text = format!("{n}{}", "a".repeat(1024 * 1024 - 1));
                row.row
                    .fields
                    .insert(KEY.0, Stored::text(&Text::from(text.as_str())));
                row
            })
            .collect();
        projection
            .update(&plan, &first.policy, &LabelStore::default(), rows, false)
            .unwrap();
        assert!(projection.world.projection_bytes() < MAX_CACHED_PROJECTION_BYTES / 2);
        let labels = &mut projection.dictionary;
        let (session, _) = first.policy.session(&first.session, 0, labels).unwrap();
        let needle = Datum::new(Value::Text("miss".into()), labels.public());
        let arg = Datum::new(Value::Record([(KEY.0, needle)].into()), labels.public());
        Evaluator::new(
            &verified,
            &projection.world,
            &session,
            &SpaceIdentity::new(&[1; 32]),
            &Default::default(),
            &Default::default(),
        )
        .run_handler(HANDLER, vec![arg], 1, labels, 100_000)
        .unwrap();
        let mut cache = Worlds::default();
        cache.retain_projection(
            &plan,
            (plan.header.lineage, first.policy.instance, [1; 32]),
            Box::new(projection),
        );
        assert!(cache.entries.values().all(|e| e.dormant));
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn projection_cache_evicts_by_bytes_and_reserves_room_for_oversized_payloads() {
        let mut cache = Worlds::default();
        let mut plan = fixture::fixture();
        plan.types[fixture::INT.0 as usize] = TypeDef::String;
        let labels = LabelStore::default();
        let policy = BrowserPolicy::default();
        for (viewer, count) in [(1, 800), (2, 800), (3, 1600)] {
            let mut projection = Projection::default();
            let payload = Stored::text(&Text::from("a".repeat(12 * 1024).as_str()));
            let rows = (0..count as u32)
                .map(|n| {
                    let mut row = fixture::confirmed(viewer, 1);
                    row.row.id[..4].copy_from_slice(&n.to_be_bytes());
                    row.row.fields.insert(fixture::KEY.0, payload.clone());
                    row
                })
                .collect();
            projection
                .update(&plan, &policy, &labels, rows, false)
                .unwrap();
            cache.retain_projection(
                &plan,
                (plan.header.lineage, policy.instance, [viewer; 32]),
                Box::new(projection),
            );
            let mut ordinary = cache.entries.iter().filter(|(_, e)| !e.dormant);
            let (((_, _, principal), _), _) = ordinary.next().unwrap();
            assert_eq!(principal[0], viewer.min(2));
            assert!(ordinary.next().is_none());
            assert_eq!(cache.entries.len(), if viewer == 3 { 2 } else { 1 });
        }
    }

    #[test]
    fn projection_cache_bounds_total_rows_and_skips_oversized_worlds() -> HostResult<()> {
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let labels = LabelStore::default();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let mut cache = Worlds::default();
        for (viewer, count) in [
            (1, MAX_CACHED_PROJECTION_ROWS / 2),
            (2, MAX_CACHED_PROJECTION_ROWS / 2),
            (3, 1),
            (4, MAX_ACTIVE_ROWS + 1),
        ] {
            let mut image = MemoryImage::new(Default::default());
            let rows = (0..count).map(|n| {
                let mut row = fixture::confirmed(viewer, 1).row;
                row.id[..8].copy_from_slice(&(n as u64).to_le_bytes());
                row
            });
            let relation =
                image
                    .accounting()
                    .build_relation(key(&source, fixture::REL), &columns, rows)?;
            image.install_relation(relation, &Default::default(), &[])?;
            let p = PrincipalId([viewer; 32]);
            cache.active.insert(
                (SessionId(viewer.into()), 1),
                (source.header.lineage, policy.instance, p.0),
            );
            assert_eq!(
                cache
                    .project(&plan, p, &policy, &labels, image.sequenced(), None)?
                    .world
                    .rows
                    .len(),
                count
            );
            if viewer == 2 {
                assert_eq!(cache.entries.len(), 2);
            }
            assert!(
                cache
                    .entries
                    .values()
                    .map(|e| e.world.rows.len())
                    .sum::<usize>()
                    <= MAX_CACHED_PROJECTION_ROWS
            );
        }
        assert_eq!(
            cache
                .entries
                .keys()
                .map(|(viewer, _)| viewer.2[0])
                .collect::<Vec<_>>(),
            [2, 3]
        );
        Ok(())
    }

    #[test]
    fn oversized_world_outlives_its_last_subscription() -> HostResult<()> {
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let labels = LabelStore::default();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let mut image = MemoryImage::new(Default::default());
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let rows = (0..=MAX_CACHED_PROJECTION_ROWS).map(|n| {
            let mut row = fixture::confirmed(1, 1).row;
            row.id[..8].copy_from_slice(&(n as u64).to_le_bytes());
            row
        });
        let relation =
            image
                .accounting()
                .build_relation(key(&source, fixture::REL), &columns, rows)?;
        image.install_relation(relation, &Default::default(), &[])?;
        let principal = PrincipalId([1; 32]);
        let viewer = (source.header.lineage, policy.instance, principal.0);
        let read = |cache: &mut Worlds| -> HostResult<_> {
            let projection =
                cache.project(&plan, principal, &policy, &labels, image.sequenced(), None)?;
            Ok(
                projection.world.rows.values().next().unwrap().fields[&fixture::KEY]
                    .value
                    .clone(),
            )
        };
        let mut cache = Worlds::default();
        let unread = read(&mut cache)?;
        let entry = &cache.entries[&(viewer, None)];
        assert!(entry.dormant);
        assert_eq!(
            entry.reservation.as_ref().unwrap().num_permits(),
            entry.retained_bytes
        );
        let first = (SessionId(1), 1);
        let second = (SessionId(1), 2);
        cache.set_subscription(first, Some(viewer));
        cache.set_subscription(second, Some(viewer));
        let saved = read(&mut cache)?;
        assert!(std::rc::Rc::ptr_eq(&unread, &saved));
        let entry = &cache.entries[&(viewer, None)];
        assert!(!entry.dormant);
        assert_eq!(
            entry.reservation.as_ref().unwrap().num_permits(),
            entry.retained_bytes
        );
        cache.set_subscription(first, None);
        assert!(std::rc::Rc::ptr_eq(&saved, &read(&mut cache)?));
        cache.set_subscription(second, None);
        assert!(cache.entries[&(viewer, None)].dormant);
        assert!(std::rc::Rc::ptr_eq(&saved, &read(&mut cache)?));
        Ok(())
    }

    /// The rows that a filter over the collection keeps, how many rows its index
    /// read, and how many rows the filter tested (one more, for the lookup), for
    /// each of a series of images. A page that a press opens again reads them as the server does.
    fn filtered(
        cache: &mut Worlds,
        viewer: u8,
        images: &[(&[image::Row], Option<usize>)],
    ) -> HostResult<Vec<(usize, u64, u64)>> {
        use commonfabric_core_exec::eval::EvalCounters;
        use fixture::REL;
        let source = fixture::filter_plan("k7");
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let labels = LabelStore::default();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let viewer = PrincipalId([viewer; 32]);
        cache.set_subscription(
            (SessionId(viewer.0[0].into()), 1),
            Some((source.header.lineage, policy.instance, viewer.0)),
        );
        let columns = client::storage_columns(&source, REL).unwrap();
        let relation = key(&source, REL);
        let mut seen = vec![];
        for (rows, edited) in images {
            let mut image = MemoryImage::new(Default::default());
            let stored = rows.iter().cloned();
            let built = image
                .accounting()
                .build_relation(relation, &columns, stored)?;
            image.install_relation(built, &Default::default(), &[])?;
            cache.mark_changed(edited.iter().map(|&n| (relation, rows[n].id)));
            cache.touched.clear();
            let mut projected =
                cache.project(&plan, viewer, &policy, &labels, image.sequenced(), None)?;
            let projection = &mut *projected;
            let session = fixture::baseline(&source).session;
            let (session, _) = policy.session(&session, 0, &projection.dictionary).unwrap();
            let mut counts = EvalCounters::default();
            let output = Evaluator::new(
                &plan,
                &projection.world,
                &session,
                &SpaceIdentity::new(&[1; 32]),
                &Default::default(),
                &Default::default(),
            )
            .query(
                fixture::QUERY,
                &[],
                &mut projection.dictionary,
                u64::MAX,
                &mut counts,
            )
            .unwrap();
            seen.push((output.rows.len(), counts.index_rows, counts.rows_scanned));
        }
        Ok(seen)
    }

    /// A row with a text and a place in its collection.
    fn placed(n: u64, text: &str, place: u64) -> image::Row {
        let mut row = fixture::confirmed(1, 1).row;
        row.id[..8].copy_from_slice(&n.to_be_bytes());
        row.occurrence = Some(place.to_be_bytes().to_vec());
        row.fields
            .insert(fixture::KEY.0, Stored::text(&Text::from(text)));
        row
    }

    #[test]
    fn an_edit_files_only_its_own_row_again_in_the_index_of_a_filter() -> HostResult<()> {
        let first: Vec<_> = (0..100)
            .map(|n| placed(n, &format!("k{}", n % 10), n))
            .collect();
        let mut edited = first.clone();
        edited[3] = placed(3, "k7", 3);
        // A row with another place starts the index again.
        let mut moved = first.clone();
        moved[3] = placed(3, "k7", 1_000);
        let images = [
            (&first[..], None),
            (&first, None),
            (&edited, Some(3)),
            (&moved, Some(3)),
        ];
        let seen = filtered(&mut Worlds::default(), 1, &images)?;
        // The second image is that of a press that has nothing to do with the list.
        assert_eq!(
            seen,
            [(10, 100, 11), (10, 0, 11), (11, 1, 12), (11, 100, 12)]
        );
        Ok(())
    }

    #[test]
    fn an_image_in_a_slot_for_large_readers_keeps_the_index_of_a_filter() -> HostResult<()> {
        let mut rows: Vec<_> = (0..1_600)
            .map(|n| placed(n, &format!("{n}{}", "a".repeat(12 * 1024)), n))
            .collect();
        rows[0] = placed(0, "k7", 0);
        let mut cache = Worlds::default();
        let seen = filtered(&mut cache, 1, &[(&rows, None), (&rows, None)])?;
        let entry = cache.entries.values().next().unwrap();
        assert!(entry.retained_bytes > MAX_CACHED_PROJECTION_BYTES);
        assert_eq!(seen, [(1, 1_600, 2), (1, 0, 2)]);
        Ok(())
    }

    #[test]
    fn dormant_worlds_give_up_their_filter_indexes_before_one_of_them_goes() -> HostResult<()> {
        let rows: Vec<_> = (0..1_600)
            .map(|n| placed(n, &format!("{n}{}", "a".repeat(12 * 1024)), n))
            .collect();
        let mut cache = Worlds::default();
        let leave =
            |cache: &mut Worlds, n: u8| cache.set_subscription((SessionId(n.into()), 1), None);
        let sizes = |cache: &Worlds| -> Vec<_> {
            let entries = cache.entries.values();
            entries
                .map(|e| (e.dormant, e.retained_bytes, e.reserved()))
                .collect()
        };
        filtered(&mut cache, 1, &[(&rows, None)])?;
        leave(&mut cache, 1);
        let (_, indexed, _) = sizes(&cache)[0];
        assert_eq!(sizes(&cache), [(true, indexed, indexed)]);
        // The second world fits once neither has an index.
        filtered(&mut cache, 2, &[(&rows, None)])?;
        let mut bare = cache.entries.pop_last().unwrap().1;
        let index = bare.forget_filters();
        drop(bare);
        assert!(index > 0);
        filtered(&mut cache, 2, &[(&rows, None)])?;
        let free = dormant_bytes().available_permits();
        let elsewhere = free - (indexed - 2 * index);
        let _elsewhere = dormant_bytes().try_acquire_many(elsewhere as u32).unwrap();
        leave(&mut cache, 2);
        let bare = (true, indexed - index, indexed - index);
        assert_eq!(sizes(&cache), [bare, bare]);
        assert_eq!(dormant_bytes().available_permits(), 0);
        Ok(())
    }

    #[test]
    fn two_images_that_fit_without_their_filter_indexes_are_both_kept() -> HostResult<()> {
        const ROWS: u64 = 2_000;
        let rows = |text: usize| -> Vec<_> {
            (0..ROWS)
                .map(|n| placed(n, &format!("{n}{}", "a".repeat(text)), n))
                .collect()
        };
        let retained = |cache: &Worlds| -> Vec<usize> {
            cache.entries.values().map(|e| e.retained_bytes).collect()
        };
        let alone = |text: usize| -> HostResult<usize> {
            let mut cache = Worlds::default();
            filtered(&mut cache, 1, &[(&rows(text), None)])?;
            Ok(retained(&cache)[0])
        };
        // Choose texts with which the two images are too large by less than
        // their indexes.
        let first = alone(3_000)?;
        let each = (alone(3_400)? - first).div_ceil(400);
        let text = 3_000 + (MAX_CACHED_PROJECTION_BYTES + 150_000 - 2 * first) / each;
        let second = alone(text)?;
        let mut cache = Worlds::default();
        let rows = [rows(3_000), rows(text)];
        filtered(&mut cache, 1, &[(&rows[0], None)])?;
        filtered(&mut cache, 2, &[(&rows[1], None)])?;
        let kept = retained(&cache);
        assert_eq!(kept.len(), 2, "{first} + {second} bytes");
        assert!(first + second > MAX_CACHED_PROJECTION_BYTES);
        assert!(kept.iter().sum::<usize>() <= MAX_CACHED_PROJECTION_BYTES);
        Ok(())
    }

    #[test]
    fn dormant_worlds_make_room_for_later_ones_but_never_for_themselves() {
        let plan = fixture::fixture();
        let viewer = |n| (plan.header.lineage, [1; 32], [n; 32]);
        let large = |rows: usize| {
            let mut entry = Box::new(Projection::default());
            let public = entry.dictionary.public();
            let row = commonfabric_core_exec::Row {
                existence: public,
                fields: Default::default(),
            };
            for n in 0..rows as u32 {
                let mut id = [0; 32];
                id[..4].copy_from_slice(&n.to_be_bytes());
                let relation = fixture::REL;
                let id = Id::from_bytes(id);
                entry
                    .world
                    .rows
                    .insert(RowKey { relation, id }, row.clone());
            }
            entry
        };
        let readers = |cache: &Worlds| {
            let keys = cache.entries.keys();
            keys.map(|(viewer, _)| viewer.2[0]).collect::<Vec<_>>()
        };
        let mut cache = Worlds::default();
        let page = (SessionId(1), 1);
        cache.set_subscription(page, Some(viewer(0)));
        // A small world is the first to go when all slots are in use. A large
        // one that nobody reads goes before the world of an open page.
        cache.retain_projection(&plan, viewer(9), large(1));
        for n in 0..MAX_CACHED_PROJECTIONS as u8 {
            cache.retain_projection(&plan, viewer(n), large(MAX_CACHED_PROJECTION_ROWS + 1));
        }
        assert_eq!(readers(&cache), [0, 1, 2, 3, 4, 5, 6, 7]);
        cache.retain_projection(&plan, viewer(8), large(MAX_CACHED_PROJECTION_ROWS + 1));
        assert_eq!(readers(&cache), [0, 2, 3, 4, 5, 6, 7, 8]);
        // The allowance is full before the slots are.
        let mut entry = cache.entries.remove(&(viewer(8), None)).unwrap();
        let held = entry.retained_bytes;
        entry.retained_bytes = DORMANT_BUDGET - held;
        assert!(cache.reserve_dormant(&mut entry));
        assert!(readers(&cache).len() <= 2);
        assert!(readers(&cache).contains(&0));
        // None is dropped for a world that does not fit without them either.
        drop(entry);
        cache.retain_projection(&plan, viewer(2), large(MAX_CACHED_PROJECTION_ROWS + 1));
        let kept = readers(&cache);
        assert!(kept.contains(&2));
        let elsewhere = dormant_bytes().available_permits();
        let _elsewhere = dormant_bytes().try_acquire_many(elsewhere as u32).unwrap();
        let mut entry = large(1);
        entry.retained_bytes = DORMANT_BUDGET - elsewhere + 1;
        assert!(!cache.reserve_dormant(&mut entry));
        assert_eq!(readers(&cache), kept);
        entry.retained_bytes -= 1;
        assert!(cache.reserve_dormant(&mut entry));
        assert_eq!(readers(&cache), [0]);
    }

    #[test]
    fn large_session_world_needs_its_own_subscription_and_releases_its_slot() {
        let plan = fixture::seek_plan();
        let viewer = (plan.header.lineage, [1; 32], [9; 32]);
        let other = (plan.header.lineage, [2; 32], [9; 32]);
        let mut cache = Worlds::default();
        let first = (SessionId(1), 1);
        let second = (SessionId(2), 1);
        cache.set_subscription(first, Some(viewer));
        let text = Value::Text(Text::from("a".repeat(1024 * 1024).as_str()));
        let large = |session| {
            let mut entry = Box::new(Projection {
                session: Some(session),
                ..Default::default()
            });
            let public = entry.dictionary.public();
            let row = commonfabric_core_exec::Row {
                existence: public.clone(),
                fields: [(
                    fixture::KEY,
                    commonfabric_core_exec::Datum::new(text.clone(), public),
                )]
                .into(),
            };
            for n in 0..=MAX_CACHED_PROJECTION_BYTES / (1024 * 1024) {
                entry.world.rows.insert(
                    RowKey {
                        relation: fixture::REL,
                        id: Id::from_bytes([n as u8; 32]),
                    },
                    row.clone(),
                );
            }
            entry
        };
        cache.retain_projection(&plan, viewer, large(second.0));
        assert!(cache.entries.is_empty());
        cache.set_subscription(second, Some(viewer));
        cache.retain_projection(&plan, viewer, large(second.0));
        assert!(
            cache.entries[&(viewer, Some(second.0))]
                .reservation
                .is_some()
        );
        // No later connection can read a world that holds one's own values.
        cache.set_subscription(second, Some(other));
        assert!(cache.entries.is_empty());
        cache.retain_projection(&plan, other, large(second.0));
        cache.retain_projection(&plan, viewer, large(first.0));
        assert_eq!(cache.entries.len(), 2);
        cache.set_subscription(second, Some(viewer));
        cache.retain_projection(&plan, viewer, large(second.0));
        assert_eq!(cache.entries.len(), 2);
        cache.set_subscription(first, None);
        assert!(cache.entries.contains_key(&(viewer, Some(second.0))));
        assert_eq!(cache.entries.len(), 1);
        // Growth competes for the remaining bytes. Shrinking returns only
        // the surplus, leaving the original reservation intact.
        let mut entry = cache.entries.remove(&(viewer, Some(second.0))).unwrap();
        let original = entry.retained_bytes;
        for bytes in [original + 1024, original] {
            entry.retained_bytes = bytes;
            assert!(entry.reserve(false));
            assert_eq!(entry.reservation.as_ref().unwrap().num_permits(), bytes);
        }
        let mut competing = Projection {
            retained_bytes: ACTIVE_BUDGET,
            ..Default::default()
        };
        assert!(!competing.reserve(false));
        cache.retain_projection(&plan, viewer, entry);
        assert_eq!(cache.entries.len(), 1);
        cache.invalidate_bindings();
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn inactive_projection_retains_bounded_dirty_rows_during_churn() -> HostResult<()> {
        let labels = LabelStore::default();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let relation = key(&source, fixture::REL);
        let mut cache = Worlds::default();
        let reader = PrincipalId([1; 32]);
        let writer = PrincipalId([2; 32]);
        let columns = client::storage_columns(&source, fixture::REL).unwrap();
        let row = |id| Row {
            id,
            partition: 0,
            owner: writer.0,
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 1,
            occurrence: None,
            fields: [(fixture::KEY.0, Stored::Int(7))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: Default::default(),
        };
        let mut changed = row([255; 32]);
        changed.version = 2;
        changed.fields.insert(fixture::KEY.0, Stored::Int(42));
        let at = |batch| -> HostResult<_> {
            let head = image::Positions {
                batch,
                ..Default::default()
            };
            let mut image = MemoryImage::new(head.clone());
            let visible = if batch == 0 {
                row(changed.id)
            } else {
                changed.clone()
            };
            let data = image
                .accounting()
                .build_relation(relation, &columns, [visible.into()])?;
            image.install_relation(data, &head, &[])?;
            Ok(image)
        };
        let key = RowKey {
            relation: fixture::REL,
            id: Id::from_bytes(changed.id),
        };
        let initial = cache.project(&plan, reader, &policy, &labels, at(0)?.sequenced(), None)?;
        assert_eq!(
            *initial.world.rows[&key].fields[&fixture::KEY].value,
            commonfabric_core_exec::Value::Int(7)
        );
        drop(initial);
        for n in 0..2048u64 {
            cache.project(
                &plan,
                writer,
                &policy,
                &labels,
                at(2 * n)?.sequenced(),
                None,
            )?;
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_le_bytes());
            let mut create = EventOverlay::new(EventOutcome::Accepted(vec![]));
            create.upserts.push((relation, row(id)));
            if n == 0 {
                create.upserts.push((relation, changed.clone()));
            }
            cache.observe(&create);
            cache.advance(0, 2 * n + 1);
            let mut delete = EventOverlay::new(EventOutcome::Accepted(vec![]));
            delete.deletes.push((relation, id));
            cache.observe(&delete);
            cache.advance(0, 2 * n + 2);
            assert!(
                cache
                    .entries
                    .values()
                    .all(|entry| entry.dirty.len() <= MAX_DIRTY_ROWS)
            );
        }
        assert!(
            !cache
                .entries
                .contains_key(&((source.header.lineage, policy.instance, reader.0), None))
        );
        let rebuilt =
            cache.project(&plan, reader, &policy, &labels, at(4096)?.sequenced(), None)?;
        assert_eq!(rebuilt.world.rows.len(), 1);
        assert_eq!(
            *rebuilt.world.rows[&key].fields[&fixture::KEY].value,
            commonfabric_core_exec::Value::Int(42)
        );
        Ok(())
    }

    #[test]
    fn projections_survive_contiguous_turns_and_invalidate_on_position_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("db")).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let policy = BrowserPolicy {
            position: labels.position(),
            ..Default::default()
        };
        let source = fixture::fixture();
        let plan = commonfabric_core_verify::verify_plan(&source).unwrap();
        let mut cache = Worlds::default();
        let at = |batch| {
            MemoryImage::new(image::Positions {
                generation: 1,
                batch,
                ..Default::default()
            })
        };
        let p = PrincipalId([9; 32]);
        let mut first = cache
            .project(&plan, p, &policy, &labels, at(1).sequenced(), None)
            .unwrap();
        let public = first.dictionary.public();
        first.classes.insert(42, public.clone());
        drop(first);
        cache.advance(1, 2);
        let next = cache
            .project(&plan, p, &policy, &labels, at(2).sequenced(), None)
            .unwrap();
        assert!(next.classes.contains_key(&42));
        drop(next);
        let mut after_gap = cache
            .project(&plan, p, &policy, &labels, at(4).sequenced(), None)
            .unwrap();
        assert!(!after_gap.classes.contains_key(&42));
        after_gap.classes.insert(42, public);
        drop(after_gap);
        let mut replacement = source.clone();
        replacement.constants[0] = Constant::Value {
            ty: fixture::INT,
            value: Literal::Int { value: 99 },
        };
        let replacement = commonfabric_core_verify::verify_plan(&replacement).unwrap();
        let same_lineage = cache
            .project(&replacement, p, &policy, &labels, at(4).sequenced(), None)
            .unwrap();
        assert!(!same_lineage.classes.contains_key(&42));
        drop(same_lineage);
        for id in 0..20 {
            cache
                .project(
                    &plan,
                    PrincipalId([id; 32]),
                    &policy,
                    &labels,
                    at(4).sequenced(),
                    None,
                )
                .unwrap();
            assert!(cache.entries.len() <= 8);
        }
    }
}
