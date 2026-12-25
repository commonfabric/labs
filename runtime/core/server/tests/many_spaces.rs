//! Exercises the shared scheduler with file-backed spaces. Release runs
//! alternate arms after warm-up and use 300 samples for each p95.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/compiler.rs"]
mod compiler;

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    num::NonZeroU64,
    path::Path,
    sync::{Mutex, mpsc},
    thread::{self, ThreadId},
    time::{Duration, Instant, SystemTime},
};

use commonfabric_core_exec::scalar::{self, RunFault};
use commonfabric_core_ir::{
    function::{
        Block, Exit, Function, FunctionId, Instruction, Operation, Program, Type, ValueId, codec,
    },
    plan::{
        ExecutablePlan, FieldDef, FieldId, FieldType, Header, LineageId, RelationDef, RelationId,
        RelationSource, RowKind, Scope, StorageClass, TypeDef, TypeId,
    },
};
use commonfabric_core_server::{
    HostResult,
    compile::{CompileConfig, CompileError, CompilePool},
    directory::{SpaceDirectory, SpaceId},
    queue::{EventInput, Limits},
    runtime::{Core, Event, Receipt, Reply, SpaceRuntime},
};
use commonfabric_core_store::schema::outcome::ReasonClass;
use commonfabric_core_store::{
    binding::{self, Row, RowLabels, Store},
    events::{EventTarget, PrincipalId},
    image::MemoryAccounting,
    log::{EventOutcome, RefusalReason, read_batch},
    park::{OpenSpace, ParkSchedule},
    schema::{Index, RelationKey, Value},
    sequencer::{EventOverlay, OverlayView, QueuedEvent},
};
use commonfabric_core_verify::{BOOTSTRAP_EXECUTION_PROFILE, InstalledProgram};
use tempfile::TempDir;

const SUMMARY: RelationKey = RelationKey {
    lineage: LineageId([1; 32]),
    relation: RelationId(1),
};
const WORKERS: usize = 8;
const WAKE_WORKERS: usize = 16;
const FUEL: u64 = 100_000;
const NORMAL: u8 = 1;
const HEAVY: u8 = 2;
const PANIC: u8 = 3;
const RULE: u8 = 4;
const SEED: u8 = 5;
const BLOCK: u8 = 6;

fn id(n: usize) -> SpaceId {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&(n as u64).to_be_bytes());
    bytes
}

fn plan() -> ExecutablePlan {
    let field = FieldType {
        ty: TypeId(0),
        optional: false,
        requires_integrity: None,
    };
    let relation = RelationDef {
        row_type: TypeId(1),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: BTreeMap::from([(
            FieldId(1),
            FieldDef {
                ty: field.clone(),
                nested_path: None,
                storage: StorageClass::Column,
                default: None,
                floor: None,
                write_ceiling: None,
            },
        )]),
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: BTreeMap::new(),
        source: RelationSource::Stored,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: SUMMARY.lineage,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Row {
                fields: BTreeMap::from([(FieldId(1), field)]),
            },
        ],
        relations: BTreeMap::from([(SUMMARY.relation, relation)]),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

fn summary(space: SpaceId) -> Row {
    Row {
        id: space,
        partition: 0,
        owner: id(1),
        issuer: None,
        labels: RowLabels {
            declared: 9,
            derived: 5,
            integrity: 1,
            existence: 2,
            link: 3,
        },
        expiry: None,
        version: -1,
        occurrence: None,
        fields: BTreeMap::from([(1, Value::Int(i64::from(space[7])))]),
        field_labels: BTreeMap::from([(1, 8)]),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(Index::Owner, 2)]),
    }
}

fn event(kind: u8, fuel: u64) -> Event {
    Event::new(
        PrincipalId(id(1)),
        EventTarget {
            instance: id(1),
            handler: kind.into(),
            owning_row: None,
        },
        EventInput {
            plan_hash: [kind; 32],
            arguments: vec![],
            fuel: NonZeroU64::new(fuel).unwrap(),
            ends_batch: false,
        },
        None,
    )
    .unwrap()
}

/// A closed loop whose only exit is the executor's fuel check.
fn burner() -> InstalledProgram {
    let program = Program {
        functions: vec![Function {
            parameters: vec![],
            result: Type::Int,
            body: Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    result: Type::Int,
                    operation: Operation::Loop {
                        initial: vec![],
                        body: Box::new(Block {
                            parameters: vec![],
                            instructions: vec![],
                            exit: Exit::Continue(vec![]),
                        }),
                    },
                }],
                exit: Exit::Return(ValueId(0)),
            },
        }],
    };
    InstalledProgram::install(&codec::encode(&program).unwrap()).unwrap()
}

struct Root {
    wake: (u64, u64, u64),
    worker: ThreadId,
    batch: u64,
    row: Option<Row>,
    arena: MemoryAccounting,
}

struct Fixture {
    now: Box<dyn Fn() -> SystemTime + Send + Sync>,
    successor: Option<SystemTime>,
    program: InstalledProgram,
    rows: bool,
    on_run: Box<dyn Fn(SpaceId, u8) + Send + Sync>,
    on_root: Box<dyn Fn(u64) + Send + Sync>,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            now: Box::new(SystemTime::now),
            successor: None,
            program: burner(),
            rows: false,
            on_run: Box::new(|_, _| {}),
            on_root: Box::new(|_| {}),
        }
    }
}

impl Core for Fixture {
    type Root = Root;
    fn now(&self) -> SystemTime {
        (self.now)()
    }

    fn root(&self, id: SpaceId, space: &OpenSpace<'_>) -> HostResult<Root> {
        (self.on_root)(space.durable().batch);
        let row = if self.rows {
            space.read(|db| db.get(SUMMARY, &id))?.0
        } else {
            None
        };
        let work = space.take_work();
        Ok(Root {
            wake: (work.transactions, work.bytes_written, work.syncs),
            worker: thread::current().id(),
            batch: space.durable().batch,
            row,
            arena: space.image_accounting(),
        })
    }

    fn scheduled(
        &self,
        _: SpaceId,
        at: SystemTime,
        _: &Root,
    ) -> HostResult<(Event, Option<SystemTime>)> {
        assert!(SystemTime::now() >= at);
        Ok((event(RULE, 1), self.successor))
    }

    fn run(
        &self,
        space: SpaceId,
        input: &QueuedEvent,
        _: &mut OverlayView<'_>,
        fuel: u64,
    ) -> binding::Result<EventOverlay> {
        let kind = input.plan_hash[0];
        (self.on_run)(space, kind);
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![kind]));
        match kind {
            HEAVY => {
                let function = self.program.entry(FunctionId(0)).unwrap();
                let observation = scalar::evaluate(&function, &[], fuel).ok().unwrap();
                assert_eq!(observation.fuel.value, FUEL);
                assert!(
                    matches!(observation.result,Err(f) if matches!(f.value,RunFault::FuelExhausted))
                );
                overlay.commit_decision =
                    EventOutcome::Refused(RefusalReason::class(ReasonClass::Budget));
            }
            SEED => overlay.upserts.push((SUMMARY, summary(space))),
            PANIC => panic!("injected handler failure"),
            _ => {}
        }
        Ok(overlay)
    }
}

fn directory(path: &Path, count: usize) -> SpaceDirectory {
    let mut directory = SpaceDirectory::default();
    for n in 0..count {
        directory
            .register(
                id(n),
                path.join(format!("{n}.sqlite")),
                ParkSchedule::default(),
            )
            .unwrap();
    }
    directory
}

fn start(dir: SpaceDirectory, core: Fixture, workers: usize) -> SpaceRuntime<Fixture> {
    SpaceRuntime::start(
        dir,
        core,
        Limits {
            max_batch_fuel: FUEL,
            ..Default::default()
        },
        workers,
        2,
    )
    .unwrap()
}

fn receive<T>(reply: Reply<T>) -> T {
    reply
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap()
}

fn accepted(receipt: Receipt, kind: u8) -> u64 {
    assert_eq!(receipt.outcome, EventOutcome::Accepted(vec![kind]));
    receipt.batch
}

fn batch(runtime: &SpaceRuntime<Fixture>, n: usize) -> u64 {
    receive(runtime.read(id(n), |r| r.batch).unwrap())
}

fn percentile(samples: &[Duration], percent: usize) -> Duration {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    sorted[(percent * sorted.len()).div_ceil(100) - 1]
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn seeded(dir: &TempDir, count: usize) -> SpaceRuntime<Fixture> {
    let spaces = directory(dir.path(), count);
    let plan = plan();
    for n in 0..count {
        let mut store = Store::open(spaces.path(id(n)).unwrap()).unwrap();
        store.install_plan(&plan).unwrap();
        store.park().unwrap();
    }
    let runtime = start(
        spaces,
        Fixture {
            rows: true,
            ..Default::default()
        },
        WAKE_WORKERS,
    );
    let seeds: Vec<_> = (0..count)
        .map(|n| runtime.submit(id(n), event(SEED, 1)).unwrap())
        .collect();
    for seed in seeds {
        assert_eq!(accepted(receive(seed), SEED), 1);
    }
    runtime
}

#[test]
fn one_hundred_parked_sqlite_summaries() {
    let dir = TempDir::new().unwrap();
    let runtime = seeded(&dir, 100);
    let workers: HashSet<_> = runtime.workers().collect();
    assert_eq!(workers.len(), WAKE_WORKERS);
    let park = || {
        // The setup checkpoints all stores outside the measured interval.
        thread::scope(|scope| {
            let runtime = &runtime;
            for offset in 0..WAKE_WORKERS {
                scope.spawn(move || {
                    for n in (offset..100).step_by(WAKE_WORKERS) {
                        runtime.park(id(n)).unwrap();
                        assert!(!runtime.is_open(id(n)));
                    }
                });
            }
        });
    };
    let burst = |parallel: bool| {
        park();
        let before = Instant::now();
        let read = |n| {
            runtime
                .read(id(n), |root| (root.worker, root.row.clone().unwrap()))
                .unwrap()
        };
        let results: Vec<_> = if parallel {
            (0..100)
                .map(read)
                .collect::<Vec<_>>()
                .into_iter()
                .map(receive)
                .collect()
        } else {
            (0..100).map(|n| receive(read(n))).collect()
        };
        let elapsed = before.elapsed();
        let mut used = HashSet::new();
        for (n, (worker, row)) in results.into_iter().enumerate() {
            assert!(workers.contains(&worker));
            used.insert(worker);
            let expected = summary(id(n));
            assert_eq!(row.id, expected.id);
            assert_eq!(row.fields, expected.fields);
            assert_eq!(row.labels, expected.labels);
            assert_eq!(row.field_labels, expected.field_labels);
        }
        if parallel {
            assert!(used.len() > 1);
        }
        elapsed
    };
    burst(false);
    burst(true);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let open = descriptors(dir.path());
        park();
        let parked = descriptors(dir.path());
        println!("100 spaces, data descriptors {open} -> {parked}");
        assert!(open >= 100);
        assert_eq!(parked, 0);
    }
    if cfg!(debug_assertions) {
        return;
    }
    let mut sequential = vec![];
    let mut parallel = vec![];
    for _ in 0..30 {
        sequential.push(burst(false));
        parallel.extend((0..10).map(|_| burst(true)));
    }
    println!("100 parked summaries, {WAKE_WORKERS} workers, one warm-up per arm");
    println!(
        "Sequential, 30 bursts, median {:.3} ms",
        ms(percentile(&sequential, 50))
    );
    println!(
        "Concurrent, 300 bursts, median {:.3} ms, p95 {:.3} ms",
        ms(percentile(&parallel, 50)),
        ms(percentile(&parallel, 95))
    );
}

#[test]
fn directory_accounts_for_capacity_and_orders_only_due_spaces() {
    let now = SystemTime::now();
    let later = now + Duration::from_secs(3600);
    let mut spaces = SpaceDirectory::default();
    for n in 0..1000 {
        spaces
            .register(
                id(n),
                format!("data/{n:04}.sqlite").into(),
                ParkSchedule {
                    next_due: Some(later),
                    watched_spaces: vec![id(10), id(2), id(10)],
                },
            )
            .unwrap();
    }
    let bytes = spaces.allocated_bytes();
    println!(
        "1000 parked spaces with two watches and one deadline each, {bytes} bytes, {:.3} bytes/space",
        bytes as f64 / 1000.0
    );
    assert!(bytes < 1_024_000);
    assert_eq!(
        spaces.schedule(id(1)).unwrap().watched_spaces,
        [id(2), id(10)]
    );
    assert_eq!(spaces.due(now).count(), 0);
    for n in [500, 4, 8] {
        spaces.reschedule(id(n), Some(now)).unwrap();
    }
    spaces.reschedule(id(8), None).unwrap();
    spaces
        .reschedule(id(20), Some(now - Duration::from_secs(1)))
        .unwrap();
    assert_eq!(
        spaces.due(now).collect::<Vec<_>>(),
        [id(20), id(4), id(500)]
    );
    assert_eq!(spaces.due(later).count(), 999);
    assert!(
        spaces
            .register(id(500), "other".into(), Default::default())
            .is_err()
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn descriptors(dir: &Path) -> usize {
    let dir = dir.canonicalize().unwrap();
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", "-Ffn", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        assert!(output.status.success());
        let mut numeric = false;
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                if let Some(fd) = line.strip_prefix('f') {
                    numeric = fd.parse::<u32>().is_ok();
                }
                line.strip_prefix('n').filter(|_| numeric)
            })
            .filter(|path| Path::new(path).starts_with(&dir))
            .count()
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|e| e.ok()?.path().read_link().ok())
            .filter(|p| p.starts_with(&dir))
            .count()
    }
}

#[test]
fn park_releases_the_arena_and_all_database_descriptors() {
    let dir = TempDir::new().unwrap();
    let runtime = seeded(&dir, 1);
    let accounting = receive(runtime.read(id(0), |r| r.arena.clone()).unwrap());
    let before = accounting.total_bytes();
    assert!(before > 0);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let open = descriptors(dir.path());
    runtime.park(id(0)).unwrap();
    assert_eq!(accounting.total_bytes(), 0);
    assert!(!runtime.is_open(id(0)));
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let parked = descriptors(dir.path());
        println!(
            "Image bytes {before} -> {}, file descriptors {open} -> {parked}",
            accounting.total_bytes()
        );
        assert!(open > 0);
        assert_eq!(parked, 0);
    }
}

#[test]
fn timer_wakes_only_the_due_space_and_commits_its_rule() {
    let dir = TempDir::new().unwrap();
    let mut spaces = directory(dir.path(), 100);
    let later = SystemTime::now() + Duration::from_secs(3600);
    spaces.reschedule(id(30), Some(later)).unwrap();
    let (send, recv) = mpsc::channel();
    let runtime = start(
        spaces,
        Fixture {
            on_run: Box::new(move |space, kind| {
                send.send((space, kind, SystemTime::now())).unwrap()
            }),
            ..Default::default()
        },
        2,
    );
    assert_eq!(batch(&runtime, 29), 0);
    runtime.park(id(29)).unwrap();
    let due = SystemTime::now() + Duration::from_millis(30);
    runtime
        .set_schedule(
            id(29),
            ParkSchedule {
                next_due: Some(due),
                watched_spaces: vec![id(30)],
            },
        )
        .unwrap();
    let (space, kind, time) = recv.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!((space, kind), (id(29), RULE));
    assert!(time >= due);
    runtime.park(space).unwrap();
    for n in 0..100 {
        assert!(!runtime.is_open(id(n)));
        assert_eq!(dir.path().join(format!("{n}.sqlite")).exists(), n == 29);
    }
    assert_eq!(batch(&runtime, 29), 1);
    assert!(recv.try_recv().is_err());
}

#[test]
fn failed_wake_leaves_no_writer_or_partial_root() {
    let dir = TempDir::new().unwrap();
    let spaces = directory(dir.path(), 1);
    let other = Store::open(spaces.path(id(0)).unwrap()).unwrap();
    let runtime = start(spaces, Fixture::default(), 1);
    assert!(
        runtime
            .read(id(0), |r| r.batch)
            .unwrap()
            .recv()
            .unwrap()
            .is_err()
    );
    assert!(!runtime.is_open(id(0)));
    other.park().unwrap();
    assert_eq!(batch(&runtime, 0), 0);
}

/// Holds a writer inside a real handler, leaving a deterministic interval
/// in which to enqueue competing work and inspect durable roots.
fn blocked(
    workers: usize,
    dir: &TempDir,
) -> (
    SpaceRuntime<Fixture>,
    mpsc::Receiver<SpaceId>,
    mpsc::Sender<()>,
) {
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let core = Fixture {
        on_run: Box::new(move |space, kind| {
            entered.send(space).unwrap();
            if kind == BLOCK {
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
            }
        }),
        ..Fixture::default()
    };
    // The FIFO ordering case needs a single executor of durable jobs.
    let runtime = SpaceRuntime::start_with_sync_workers(
        directory(dir.path(), 2),
        core,
        Limits {
            max_queued_requests: 3,
            max_batch_fuel: FUEL,
            ..Default::default()
        },
        workers,
        2,
        workers,
    )
    .unwrap();
    for n in 0..2 {
        assert_eq!(batch(&runtime, n), 0);
    }
    (runtime, started, release)
}

#[test]
fn one_batch_per_turn_requeues_at_the_tail_and_reads_bypass_the_writer() {
    let dir = TempDir::new().unwrap();
    let (runtime, started, release) = blocked(1, &dir);
    let first = runtime.submit(id(0), event(BLOCK, 1)).unwrap();
    assert_eq!(started.recv().unwrap(), id(0));
    let second = runtime.submit(id(0), event(NORMAL, FUEL / 2)).unwrap();
    let third = runtime.submit(id(0), event(NORMAL, FUEL / 2)).unwrap();
    assert!(runtime.submit(id(0), event(NORMAL, FUEL + 1)).is_err());
    let fourth = runtime.submit(id(0), event(NORMAL, 1)).unwrap();
    assert!(runtime.submit(id(0), event(NORMAL, 1)).is_err());
    let other = runtime.submit(id(1), event(NORMAL, 1)).unwrap();
    for n in 0..2 {
        let (writer, reader, position) = receive(
            runtime
                .read(id(n), |r| (r.worker, thread::current().id(), r.batch))
                .unwrap(),
        );
        assert_ne!(writer, reader);
        assert_eq!(position, 0);
    }
    release.send(()).unwrap();
    assert_eq!(accepted(receive(first), BLOCK), 1);
    assert_eq!(accepted(receive(other), NORMAL), 1);
    assert_eq!(accepted(receive(second), NORMAL), 2);
    assert_eq!(accepted(receive(third), NORMAL), 2);
    assert_eq!(accepted(receive(fourth), NORMAL), 3);
    assert_eq!(
        started.try_iter().collect::<Vec<_>>(),
        [id(1), id(0), id(0), id(0)]
    );
    assert_eq!(batch(&runtime, 0), 3);
}

#[test]
fn a_second_worker_cannot_enter_an_active_space() {
    let dir = TempDir::new().unwrap();
    let (runtime, started, release) = blocked(2, &dir);
    let first = runtime.submit(id(0), event(BLOCK, 1)).unwrap();
    assert_eq!(started.recv().unwrap(), id(0));
    let second = runtime.submit(id(0), event(NORMAL, 1)).unwrap();
    let other = runtime.submit(id(1), event(NORMAL, 1)).unwrap();
    assert_eq!(accepted(receive(other), NORMAL), 1);
    assert_eq!(started.recv().unwrap(), id(1));
    assert!(second.try_recv().is_err());
    release.send(()).unwrap();
    assert_eq!(accepted(receive(first), BLOCK), 1);
    assert_eq!(accepted(receive(second), NORMAL), 2);
}

#[test]
fn bounded_workers_and_faults_leave_all_neighbors_serving() {
    let dir = TempDir::new().unwrap();
    let runtime = start(directory(dir.path(), 100), Fixture::default(), 4);
    let workers: HashSet<_> = runtime.workers().collect();
    assert_eq!(workers.len(), 4);
    for n in 0..100 {
        assert_eq!(batch(&runtime, n), 0);
        if n == 9 || n == 99 {
            assert_eq!(runtime.workers().collect::<HashSet<_>>(), workers);
            assert!((0..=n).all(|i| runtime.is_open(id(i))));
        }
    }
    let panic = runtime.submit(id(0), event(PANIC, 1)).unwrap();
    let others: Vec<_> = (1..100)
        .map(|n| runtime.submit(id(n), event(NORMAL, 1)).unwrap())
        .collect();
    let fault = receive(panic);
    assert!(matches!(
        fault.outcome,
        EventOutcome::Refused(RefusalReason::Fault)
    ));
    for (n, reply) in others.into_iter().enumerate() {
        assert_eq!(accepted(receive(reply), NORMAL), 1);
        assert_eq!(batch(&runtime, n + 1), 1);
    }
    assert!(
        runtime
            .read(id(0), |_| panic!("injected read fault"))
            .unwrap()
            .recv()
            .unwrap()
            .is_err()
    );
    assert_eq!(
        accepted(
            receive(runtime.submit(id(0), event(NORMAL, 1)).unwrap()),
            NORMAL
        ),
        2
    );
    assert_eq!(batch(&runtime, 0), 2);
    assert_eq!(runtime.workers().collect::<HashSet<_>>(), workers);
    runtime.park(id(0)).unwrap();
    let store = Store::open(dir.path().join("0.sqlite")).unwrap();
    let record = store
        .reader()
        .unwrap()
        .read(|db| read_batch(db, db.image_positions()?.generation, 1))
        .unwrap()
        .unwrap();
    assert_eq!(record.events[0].outcome, fault.outcome);
    store.park().unwrap();
}

/// Rotates submission order so each space sees all positions in the burst.
/// Completion is timestamped at durable submission, before replies are collected.
fn rounds(runtime: &SpaceRuntime<Fixture>, samples: &mut [Vec<Duration>], count: usize) {
    measure(runtime, samples, count, 1);
}

fn measure(
    runtime: &SpaceRuntime<Fixture>,
    samples: &mut [Vec<Duration>],
    count: usize,
    first: usize,
) {
    for _ in 0..count {
        let offset = samples[0].len();
        let requests: Vec<_> = (0..samples.len())
            .map(|i| {
                let n = (i + offset) % samples.len();
                let input = event(NORMAL, 1);
                let start = Instant::now();
                (n, start, runtime.submit(id(n + first), input).unwrap())
            })
            .collect();
        for (n, start, reply) in requests {
            let receipt = receive(reply);
            samples[n].push(receipt.completed.duration_since(start));
            accepted(receipt, NORMAL);
        }
    }
}

fn noisy_rounds(runtime: &SpaceRuntime<Fixture>, samples: &mut [Vec<Duration>], count: usize) {
    let (send, started) = mpsc::channel();
    thread::scope(|scope| {
        let (running, stop) = mpsc::channel::<()>();
        scope.spawn(move || {
            let submit = || runtime.submit(id(0), event(HEAVY, FUEL)).unwrap();
            let mut flood: VecDeque<_> = (0..8).map(|_| submit()).collect();
            let mut first = true;
            while let Some(reply) = flood.pop_front() {
                let receipt = receive(reply);
                assert_eq!(
                    receipt.outcome,
                    EventOutcome::Refused(RefusalReason::class(ReasonClass::Budget))
                );
                if matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    flood.push_back(submit());
                }
                if first {
                    send.send(()).unwrap();
                    first = false;
                }
            }
        });
        started.recv_timeout(Duration::from_secs(30)).unwrap();
        rounds(runtime, samples, count);
        drop(running);
    });
}

#[test]
fn t_server_2_full_fuel_neighbor() {
    let dir = TempDir::new().unwrap();
    let runtime = start(directory(dir.path(), 93), Fixture::default(), WORKERS);
    let opens: Vec<_> = (0..93)
        .map(|n| runtime.read(id(n), |r| r.batch).unwrap())
        .collect();
    for reply in opens {
        assert_eq!(receive(reply), 0);
    }
    assert!((0..93).all(|n| runtime.is_open(id(n))));
    assert_eq!(runtime.workers().count(), WORKERS);
    let mut idle = vec![vec![]; 92];
    let mut noisy = idle.clone();
    rounds(&runtime, &mut idle, 1);
    noisy_rounds(&runtime, &mut noisy, 1);
    idle.iter_mut().for_each(Vec::clear);
    noisy.iter_mut().for_each(Vec::clear);
    let (blocks, size) = if cfg!(debug_assertions) {
        (2, 10)
    } else {
        (10, 30)
    };
    for _ in 0..blocks {
        rounds(&runtime, &mut idle, size);
        noisy_rounds(&runtime, &mut noisy, size);
    }
    let mut worst = 0.0_f64;
    let mut pair = (0, 0.0, 0.0);
    for n in 0..92 {
        assert_eq!(batch(&runtime, n + 1), (2 + 2 * blocks * size) as u64);
        let baseline = percentile(&idle[n], 95);
        let loaded = percentile(&noisy[n], 95);
        if ms(loaded) / ms(baseline) > worst {
            worst = ms(loaded) / ms(baseline);
            pair = (n + 1, ms(baseline), ms(loaded));
        }
    }
    assert_eq!(runtime.workers().count(), WORKERS);
    if !cfg!(debug_assertions) {
        for (arm, samples) in [("idle", idle), ("noisy", noisy)] {
            let pooled: Vec<_> = samples.into_iter().flatten().collect();
            println!(
                "T-SERVER-2 {arm}, {WORKERS} workers, 300 events per neighbor after 1 warm-up, pooled p95 {:.3} ms",
                ms(percentile(&pooled, 95))
            );
        }
        println!(
            "Worst per-space p95 ratio {worst:.3}x, space {}, {:.3} -> {:.3} ms, {} max-fuel events",
            pair.0,
            pair.1,
            pair.2,
            batch(&runtime, 0)
        );
        assert!(worst <= 2.0, "per-space p95 ratio {worst}");
    }
}

#[test]
fn a_root_refresh_panic_after_sync_preserves_the_receipt_and_reopens() {
    let dir = TempDir::new().unwrap();
    let inject = std::sync::atomic::AtomicBool::new(true);
    let fixture = Fixture {
        on_root: Box::new(move |batch| {
            if batch == 1 && inject.swap(false, std::sync::atomic::Ordering::SeqCst) {
                panic!("injected root refresh failure");
            }
        }),
        ..Fixture::default()
    };
    let runtime = start(directory(dir.path(), 1), fixture, 1);
    assert_eq!(
        accepted(
            receive(runtime.submit(id(0), event(NORMAL, 1)).unwrap()),
            NORMAL
        ),
        1
    );
    assert!(!runtime.is_open(id(0)));
    assert_eq!(batch(&runtime, 0), 1);
    assert_eq!(
        accepted(
            receive(runtime.submit(id(0), event(NORMAL, 1)).unwrap()),
            NORMAL
        ),
        2
    );
}

#[test]
fn a_clean_pooled_read_does_no_store_writes_and_upgrades_on_demand() {
    let dir = TempDir::new().unwrap();
    let runtime = start(directory(dir.path(), 1), Fixture::default(), 1);
    receive(runtime.submit(id(0), event(NORMAL, 1)).unwrap());
    runtime.park(id(0)).unwrap();
    assert_eq!(
        receive(runtime.read(id(0), |root| root.wake).unwrap()),
        (0, 0, 0)
    );
    assert_eq!(
        receive(runtime.submit(id(0), event(NORMAL, 1)).unwrap()).batch,
        2
    );
}

#[test]
fn admission_and_batch_times_survive_clock_rollback_and_park() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let dir = TempDir::new().unwrap();
    let time = AtomicU64::new(300);
    let runtime = start(
        directory(dir.path(), 1),
        Fixture {
            now: Box::new(move || {
                SystemTime::UNIX_EPOCH + Duration::from_secs(time.fetch_sub(100, Ordering::SeqCst))
            }),
            ..Fixture::default()
        },
        1,
    );
    for batch in 1..=3 {
        assert_eq!(
            receive(runtime.submit(id(0), event(NORMAL, 1)).unwrap()).batch,
            batch
        );
        if batch >= 2 {
            runtime.park(id(0)).unwrap();
        }
    }
    let store = Store::open(dir.path().join("0.sqlite")).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            for batch in 1..=3 {
                let log =
                    read_batch(snapshot, snapshot.image_positions()?.generation, batch)?.unwrap();
                assert_eq!(log.header.coarse_time_ms, 300_000);
                assert_eq!(log.events[0].admitted_at_ms, 300_000);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn restart_recovers_an_interrupted_park_and_the_committed_successor() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("0.sqlite.directory");
    let mut spaces = directory(dir.path(), 1);
    let deadline = SystemTime::now();
    let successor = deadline + Duration::from_secs(3600);
    spaces.reschedule(id(0), Some(deadline)).unwrap();
    let (sent, ran) = mpsc::channel();
    let runtime = start(
        spaces,
        Fixture {
            successor: Some(successor),
            on_run: Box::new(move |_, kind| sent.send(kind).unwrap()),
            ..Fixture::default()
        },
        1,
    );
    assert_eq!(ran.recv_timeout(Duration::from_secs(30)).unwrap(), RULE);
    let before_publication = std::fs::read(&path).unwrap();
    runtime.park(id(0)).unwrap();
    drop(runtime);
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(read()["next_due"], serde_json::json!(successor));
    for interrupted in [false, true] {
        if interrupted {
            std::fs::write(&path, &before_publication).unwrap();
        }
        let (send, recv) = mpsc::channel();
        let runtime = start(
            directory(dir.path(), 1),
            Fixture {
                on_root: Box::new(move |head| send.send(head).unwrap()),
                ..Fixture::default()
            },
            1,
        );
        assert_eq!(recv.try_recv().ok(), interrupted.then_some(1));
        assert!(!runtime.is_open(id(0)));
        assert_eq!(read()["open_mark"], false);
        assert_eq!(read()["next_due"], serde_json::json!(successor));
        drop(runtime);
    }
}

#[test]
fn restart_recovers_a_read_wake_after_failed_park_and_keeps_a_changed_schedule() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("0.sqlite.directory");
    let saved = dir.path().join("saved");
    let next = SystemTime::now() + Duration::from_secs(3600);
    for change in [false, true] {
        let runtime = start(directory(dir.path(), 1), Fixture::default(), 1);
        assert_eq!(batch(&runtime, 0), 0);
        runtime.park(id(0)).unwrap();
        assert_eq!(batch(&runtime, 0), 0);
        if change {
            runtime
                .set_schedule(
                    id(0),
                    ParkSchedule {
                        next_due: Some(next),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        std::fs::rename(&path, &saved).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(runtime.park(id(0)).is_err());
        drop(runtime);
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&saved, &path).unwrap();

        let (send, recv) = mpsc::channel();
        let runtime = start(
            directory(dir.path(), 1),
            Fixture {
                on_root: Box::new(move |head| send.send(head).unwrap()),
                ..Fixture::default()
            },
            1,
        );
        assert_eq!(recv.try_recv().unwrap(), 0);
        assert!(!runtime.is_open(id(0)));
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            record["next_due"],
            serde_json::json!(change.then_some(next))
        );
        assert!(!dir.path().join("0.sqlite.directory.open").exists());
    }
}

#[test]
fn failed_directory_writes_cannot_publish_a_wake_or_lose_the_open_mark() {
    let dir = TempDir::new().unwrap();
    let runtime = start(directory(dir.path(), 1), Fixture::default(), 1);
    let path = dir.path().join("0.sqlite.directory");
    let saved = dir.path().join("saved");
    let block = || {
        std::fs::rename(&path, &saved).unwrap();
        std::fs::create_dir(&path).unwrap();
    };
    let restore = || {
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&saved, &path).unwrap();
    };
    block();
    assert!(
        runtime
            .read(id(0), |_| ())
            .unwrap()
            .recv()
            .unwrap()
            .is_err()
    );
    assert!(!dir.path().join("0.sqlite").exists());
    restore();
    assert_eq!(batch(&runtime, 0), 0);
    block();
    assert!(runtime.park(id(0)).is_err());
    restore();
    drop(runtime);
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(read()["open_mark"], true);
    let runtime = start(directory(dir.path(), 1), Fixture::default(), 1);
    assert_eq!(read()["open_mark"], false);
    assert_eq!(batch(&runtime, 0), 0);
}

/// Replenishes the queue after every completion. Each source fills the
/// configured module and bundle ceilings and exercises the real child.
fn compile_load(input: &[u8], measure: impl FnOnce()) {
    let principal = PrincipalId(id(1));
    let config = CompileConfig {
        executable: Some(compiler::binary()),
        per_minute: 100_000,
        queue_capacity: 4,
        queued_per_principal: 4,
        ..Default::default()
    };
    let pool = CompilePool::new(config).unwrap();
    let (ready, started) = mpsc::channel();
    let (running, stop) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let producer = scope.spawn(move || {
            let mut pending = VecDeque::new();
            let mut completed = 0;
            while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                match pool.submit(principal, input) {
                    Ok(rx) => pending.push_back(rx),
                    Err(CompileError::Busy { .. }) => {
                        if completed == 1 {
                            ready.send(()).unwrap();
                        }
                        let output = pending
                            .pop_front()
                            .unwrap()
                            .blocking_recv()
                            .unwrap()
                            .unwrap();
                        assert!(matches!(
                            commonfabric_core_compiler::CompileResponse::decode(&output).unwrap(),
                            commonfabric_core_compiler::CompileResponse::Analyzed { .. }
                        ));
                        completed += 1;
                    }
                    Err(error) => panic!("{error:?}"),
                }
            }
            completed
        });
        started.recv_timeout(Duration::from_secs(30)).unwrap();
        measure();
        drop(running);
        assert!(producer.join().unwrap() >= 2);
    });
}

#[test]
fn t_server_16_full_compile_queue_keeps_93_spaces_readable_and_committing() {
    let dir = TempDir::new().unwrap();
    let runtime = start(directory(dir.path(), 93), Fixture::default(), WORKERS);
    let imports: String = (1..16)
        .map(|n| format!("import \"./m{n}.ts\";\n"))
        .collect();
    let pad = (64 << 10) - imports.len();
    let mut request = compiler::request(&format!("{imports}{}", " ".repeat(pad)));
    for n in 1..16 {
        request
            .modules
            .insert(format!("m{n}.ts"), " ".repeat(64 << 10));
    }
    let input = request.encode().unwrap();
    let mut idle = vec![vec![]; 93];
    let mut loaded = idle.clone();
    let (blocks, size) = if cfg!(debug_assertions) {
        (2, 10)
    } else {
        (10, 30)
    };
    measure(&runtime, &mut idle, 1, 0);
    idle.iter_mut().for_each(Vec::clear);
    for block in 0..blocks {
        measure(&runtime, &mut idle, size, 0);
        compile_load(&input, || {
            measure(&runtime, &mut loaded, size, 0);
            for n in 0..93 {
                assert_eq!(batch(&runtime, n), (1 + (block + 1) * size * 2) as u64);
            }
        });
    }
    let worst = idle
        .iter()
        .zip(&loaded)
        .map(|(before, after)| ms(percentile(after, 95)) / ms(percentile(before, 95)))
        .fold(0.0, f64::max);
    println!(
        "T-SERVER-16 worst per-space p95 ratio {worst:.3}x over {} events per arm per space",
        blocks * size
    );
    if !cfg!(debug_assertions) {
        assert!(worst <= 2.0, "per-space p95 ratio {worst}");
    }
}
