//! Matched local requests. Only the physical representation and access path vary.

use commonfabric_core_exec::{
    Datum, RowKey, Value as Scalar, VerifiedPlan, World,
    cfc::Session,
    eval::{EvalCounters, Evaluator},
    instances::{Field, Shape},
    members::Projection,
    runtime::{Change, Destination, WritePolicy},
};
use commonfabric_core_ir::identity::SpaceIdentity;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, Clearance, LabelDictionary, make_principal};
use commonfabric_core_store::schema::key::Kind;
use commonfabric_core_store::{
    binding::{self, Row, Snapshot, Store, Window, Work, Writer},
    park::{ParkedSpace, SpaceLifecycle},
    schema::{Index, RelationKey, Value},
};
use commonfabric_core_workloads::document_control;
use serde_json::json;

use std::{collections::BTreeMap, fmt::Debug, path::Path, time::Instant};

mod boards;
#[path = "../mixed/collection.rs"]
mod collection;
#[path = "../home/house.rs"]
mod house;
mod many;
#[path = "../fabrichat/room.rs"]
mod room;
mod server;

pub fn run(name: &str, samples: usize) {
    match name {
        "fabrichat" => room::run(samples),
        "home" => house::run(samples),
        "mixed" => collection::run(samples),
        "many" => many::run(samples),
        "server" => server::run(samples),
        "document_control" => boards::run(samples),
        _ => panic!("Expected fabrichat, home, mixed, document_control, many or server"),
    }
}

type Fields = Vec<Value>;
fn text(s: impl AsRef<str>) -> Value {
    Value::text(&Text::from(s.as_ref()))
}
fn int(v: &Value) -> i64 {
    let Value::Int(n) = v else {
        panic!("Expected an integer")
    };
    *n
}
fn id(n: i64) -> Id {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&n.to_be_bytes());
    Id::from_bytes(bytes)
}
fn n_of(bytes: &[u8; 32]) -> i64 {
    i64::from_be_bytes(bytes[..8].try_into().unwrap())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrangement {
    Rows,
    Documents,
}
use self::Arrangement::*;

struct Layout {
    arm: Arrangement,
    plan: ExecutablePlan,
}

impl Layout {
    fn key(&self, table: u32) -> RelationKey {
        RelationKey {
            lineage: self.plan.header.lineage,
            relation: RelationId(table),
        }
    }
    fn setup(&self, path: &Path) -> Store {
        let mut store = Store::open(path).unwrap();
        store.prepare_instances().unwrap();
        commonfabric_core_verify::verify_plan(&self.plan).unwrap();
        if self.arm == Rows {
            store.install_plan(&self.plan).unwrap();
            return store;
        }
        let docs = document_control::layout(&self.plan);
        commonfabric_core_verify::verify_plan(&docs).unwrap();
        store.install_plan(&docs).unwrap();
        store.park().unwrap();
        // The binding always installs owner and expiry indexes. Remove those
        // on the fresh, closed scratch file before inserting any documents.
        {
            let db = rusqlite::Connection::open(path).unwrap();
            let indexes = || {
                db.prepare("SELECT name FROM sqlite_schema WHERE type='index' AND tbl_name GLOB 'r_*' AND sql IS NOT NULL").unwrap().query_map([],|r|r.get::<_,String>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap()
            };
            for name in indexes() {
                assert!(name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'));
                db.execute_batch(&format!("DROP INDEX \"{name}\"")).unwrap();
            }
            assert!(indexes().is_empty());
        }
        Store::open(path).unwrap()
    }
    fn put(&self, w: &Writer<'_>, table: u32, n: i64, fields: Fields) -> binding::Result<()> {
        w.upsert(self.key(table), &self.row(table, n, fields))
    }
    fn row(&self, table: u32, n: i64, fields: Fields) -> Row {
        let key = self.key(table);
        let mut visibility = BTreeMap::from([(Index::Owner, 0)]);
        let fields = if self.arm == Documents {
            vec![Value::Bytes(serde_json::to_vec(&fields).unwrap())]
        } else {
            for (k, def) in &self.plan.relations[&key.relation].indexes {
                if !matches!(def, IndexDef::Ordered { .. }) {
                    continue;
                }
                visibility.insert(Index::Declared(k.0), 0);
            }
            fields
        };
        Row {
            id: *id(n).as_bytes(),
            partition: 0,
            owner: [0; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: (0..).zip(fields).collect(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility,
        }
    }
    fn unpack(&self, row: Row) -> Fields {
        if self.arm == Documents {
            let Value::Bytes(bytes) = &row.fields[&0] else {
                panic!("Expected a document")
            };
            serde_json::from_slice(bytes).unwrap()
        } else {
            row.fields.into_values().collect()
        }
    }
    fn get(&self, s: &Snapshot<'_>, table: u32, n: i64) -> Option<Fields> {
        s.get(self.key(table), id(n).as_bytes())
            .unwrap()
            .map(|r| self.unpack(r))
    }
    fn scan(&self, s: &Snapshot<'_>, table: u32) -> Vec<(i64, Fields)> {
        s.scan_relation(self.key(table))
            .unwrap()
            .into_iter()
            .map(|r| (n_of(&r.id), self.unpack(r)))
            .collect()
    }
    fn window(
        &self,
        s: &Snapshot<'_>,
        table: u32,
        index: u32,
        prefix: &[Value],
        reverse: bool,
        limit: usize,
    ) -> Vec<Fields> {
        let key = self.key(table);
        if self.arm == Rows {
            let prefix = prefix.iter().cloned().map(Some).collect::<Vec<_>>();
            return s
                .window(
                    key,
                    Window {
                        index: Index::Declared(index),
                        class: 0,
                        prefix: &prefix,
                        reverse,
                        limit: limit as u32,
                    },
                )
                .unwrap()
                .into_iter()
                .map(|r| self.unpack(r))
                .collect();
        }
        let IndexDef::Ordered { keys } =
            &self.plan.relations[&key.relation].indexes[&SearchIndexId(index)]
        else {
            panic!()
        };
        let columns = keys
            .iter()
            .filter_map(|k| match k.column {
                OrderColumn::Field { field } => Some(field.0 as usize),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut rows = self.scan(s, table);
        rows.retain(|(_, f)| prefix.iter().zip(&columns).all(|(v, &i)| v == &f[i]));
        rows.sort_unstable_by_key(|(n, f)| (columns.get(prefix.len()).map(|&i| int(&f[i])), *n));
        if reverse {
            rows.reverse();
        }
        rows.into_iter().take(limit).map(|(_, f)| f).collect()
    }
}

struct Db {
    layout: Layout,
    store: Option<Store>,
    dir: tempfile::TempDir,
}
impl Db {
    fn new(arm: Arrangement, plan: ExecutablePlan) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout { arm, plan };
        let store = Some(layout.setup(&dir.path().join("space")));
        Self { layout, store, dir }
    }
    fn store(&self) -> &Store {
        self.store.as_ref().unwrap()
    }
    fn writer(&mut self) -> &mut Store {
        self.store.as_mut().unwrap()
    }
    fn write<T>(&mut self, f: impl FnOnce(&Layout, &Writer<'_>) -> binding::Result<T>) -> T {
        self.store
            .as_mut()
            .unwrap()
            .write(|w| f(&self.layout, w))
            .unwrap()
    }
    fn read<T>(
        &self,
        m: &mut Sample,
        f: impl FnOnce(&Layout, &Snapshot<'_>, &mut Sample) -> T,
    ) -> T {
        let mut r = self.store().reader().unwrap();
        let result = r.read(|s| Ok(f(&self.layout, s, m))).unwrap();
        m.add(r.take_work());
        result
    }
    fn park(&mut self) {
        self.store.take().unwrap().park().unwrap();
    }
    fn reopen(&mut self) {
        self.store = Some(Store::open(self.dir.path().join("space")).unwrap());
    }
    fn cold<T>(
        &self,
        m: &mut Sample,
        f: impl FnOnce(&Layout, &Snapshot<'_>, &mut Sample) -> T,
    ) -> T {
        assert!(self.store.is_none());
        let mut lifecycle = SpaceLifecycle::new(ParkedSpace::new(self.dir.path().join("space")));
        let space = lifecycle.open_for_read(0, |_| Ok(())).unwrap();
        m.add(space.take_work());
        let (result, work) = space.read(|s| Ok(f(&self.layout, s, m))).unwrap();
        m.add(work);
        m.finish();
        lifecycle.park(&Default::default(), |_| Ok(())).unwrap();
        result
    }
}

#[derive(Default, Debug)]
struct Sample {
    start: Option<Instant>,
    ms: f64,
    w: Work,
    loads: usize,
    evals: usize,
    events: Vec<(&'static str, i64)>,
    checks: Vec<(String, i64, bool)>,
}
impl Sample {
    fn event(&mut self, action: &'static str, id: i64) {
        self.events.push((action, id));
    }
    fn authorize(&mut self, user: &str, resource: i64, allowed: bool) -> bool {
        self.checks.push((user.to_owned(), resource, allowed));
        allowed
    }
    fn begin(&mut self) {
        self.start = Some(Instant::now());
    }
    fn finish(&mut self) {
        self.ms = self.start.take().unwrap().elapsed().as_secs_f64() * 1000.;
    }
    fn add(&mut self, w: Work) {
        self.w.rows_read += w.rows_read;
        self.w.rows_decoded += w.rows_decoded;
        self.w.pages_read += w.pages_read;
        self.w.bytes_read += w.bytes_read;
        self.w.syncs += w.syncs;
        self.w.full_syncs += w.full_syncs;
        self.w.transactions += w.transactions;
    }
}

struct Series {
    workload: &'static str,
    size: usize,
    plans: usize,
    figures: BTreeMap<&'static str, [Vec<Sample>; 2]>,
}

impl Series {
    fn new(workload: &'static str, size: usize, plans: usize) -> Self {
        Self {
            workload,
            size,
            plans,
            figures: Default::default(),
        }
    }
    fn pair<T: Debug + Eq, D>(
        &mut self,
        arms: &mut [D; 2],
        operation: &'static str,
        mut request: impl FnMut(&mut D, &mut Sample) -> T,
    ) -> [T; 2] {
        let samples = self.figures.entry(operation).or_default();
        let first = samples[0].len() % 2;
        let mut replies = [None, None];
        for i in [first, 1 - first] {
            let mut m = Sample::default();
            m.begin();
            replies[i] = Some(request(&mut arms[i], &mut m));
            if m.start.is_some() {
                m.finish();
            }
            samples[i].push(m);
        }
        assert_eq!(replies[0], replies[1], "{operation}");
        let a = samples[0].last().unwrap();
        let b = samples[1].last().unwrap();
        assert_eq!(a.events, b.events, "{operation} events");
        assert_eq!(a.checks, b.checks, "{operation} authorization");
        let syncs = |i: usize| {
            let w = samples[i].last().unwrap().w;
            (w.syncs, w.full_syncs)
        };
        assert_eq!(syncs(0), syncs(1), "{operation}");
        replies.map(Option::unwrap)
    }
    fn print(self) {
        for (operation, series) in self.figures {
            for (arm, values) in ["rows", "documents"].into_iter().zip(series) {
                let mut times = values.iter().map(|v| v.ms).collect::<Vec<_>>();
                times.sort_by(f64::total_cmp);
                let n = times.len();
                let median = |f: fn(&Sample) -> u64| {
                    let mut counts = values.iter().map(f).collect::<Vec<_>>();
                    counts.sort_unstable();
                    counts[n / 2]
                };
                println!(
                    "{}",
                    json!({
                        "kind":"figure",
                        "workload": self.workload,
                        "operation": operation,
                        "arm": arm,
                        "size": self.size,
                        "plans": self.plans,
                        "samples": n,
                        "median_ms": (times[n/2]+times[(n-1)/2])/2.0,
                        "p95_ms": (n>=300).then(||times[(95*n).div_ceil(100)-1]),
                        "rows_read": median(|m|m.w.rows_read),
                        "rows_decoded": median(|m|m.w.rows_decoded),
                        "pages_read": median(|m|m.w.pages_read),
                        "syncs": median(|m|m.w.syncs),
                        "full_syncs": median(|m|m.w.full_syncs),
                        "bytes_read": median(|m|m.w.bytes_read),
                        "plans_loaded": median(|m|m.loads as u64),
                        "plan_evaluations": median(|m|m.evals as u64),
                        "events_checked": median(|m|m.events.len() as u64),
                        "authorization_decisions": median(|m|m.checks.len() as u64),
                        "plans_sent": 0
                    })
                );
            }
        }
    }
}

fn shape(plan: &ExecutablePlan) -> Shape {
    Shape {
        fields: plan.interface.outputs[&ViewId(0)]
            .fields
            .values()
            .map(|f| {
                let kind = match plan.types[f.ty.ty.0 as usize] {
                    TypeDef::Int => Kind::Int,
                    TypeDef::Bool => Kind::Bool,
                    TypeDef::String => Kind::Text,
                    _ => panic!(),
                };
                (
                    f.field,
                    Field {
                        name: Some(f.name.clone()),
                        ..Field::required(kind)
                    },
                )
            })
            .collect(),
        ..Default::default()
    }
}
fn clearance(user: &str) -> Clearance {
    Clearance::new(
        &make_principal(0, &[Atom::User(user.into())]),
        &[],
        Default::default(),
    )
}
fn scalar(value: &Value) -> Scalar {
    match value {
        Value::Text(bytes) => Scalar::Text(Text::from_index_key(bytes).unwrap()),
        Value::Int(n) => Scalar::Int(*n),
        Value::Bool(v) => Scalar::Bool(*v),
        _ => panic!("Unexpected field type"),
    }
}
fn evaluate(
    p: &VerifiedPlan<'_>,
    instance: Id,
    fields: &Fields,
    handler: Option<HandlerId>,
) -> Projection {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = Session::authenticated(
        "ada".into(),
        public.clone(),
        clearance("ada"),
        vec![],
        vec![],
        0,
    );
    let mut world = World::default();
    let rel = RelationId(0);
    let policy = || WritePolicy {
        ceiling: public.clone(),
        integrity: None,
    };
    world.existence.insert(rel, public.clone());
    world
        .destinations
        .insert(Destination::Membership(rel), policy());
    let row: BTreeMap<_, _> = fields
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let field = FieldId(i as u32);
            world.field_labels.insert((rel, field), public.clone());
            world
                .destinations
                .insert(Destination::Field(rel, field), policy());
            (field, Datum::new(scalar(v), public.clone()))
        })
        .collect();
    let space = SpaceIdentity::new(&[1; 32]);
    let inputs = Default::default();
    let authority = Default::default();
    let record = if let Some(h) = handler {
        let arg = Datum::new(
            Scalar::Record(row.into_iter().map(|(k, v)| (k.0, v)).collect()),
            public.clone(),
        );
        let evaluator = Evaluator::new(p, &world, &session, &space, &inputs, &authority);
        let mut steps = evaluator
            .handler(
                h,
                vec![arg],
                n_of(instance.as_bytes()) as u64,
                &mut labels,
                100000,
            )
            .unwrap();
        let Change::Create(key, row) = steps.remove(0).change else {
            panic!()
        };
        assert_eq!(key.relation, rel);
        row
    } else {
        commonfabric_core_exec::Row {
            existence: public.clone(),
            fields: row,
        }
    };
    world.rows.insert(
        RowKey {
            relation: rel,
            id: instance,
        },
        record,
    );
    Projection::evaluate(
        &Evaluator::new(p, &world, &session, &space, &inputs, &authority),
        ViewId(0),
        &mut labels,
        100000,
        &mut EvalCounters::default(),
        |label| {
            assert_eq!(label, &public);
            Ok(0)
        },
    )
    .unwrap()
}

fn values(output: Projection) -> Fields {
    output
        .fields
        .into_values()
        .map(|v| v.unwrap().value)
        .collect()
}

// Restart both WALs together before either can trigger the binding's
// 128-page passive checkpoint. Reserve the first frame outside the sample.
fn align_wals(mut pair: [&mut Db; 2]) {
    if pair
        .iter()
        .any(|db| db.store().wal_bytes().unwrap() > 64 * 4096)
    {
        for db in &mut pair {
            db.park();
            db.reopen();
        }
    }
    for db in pair {
        if db.store().wal_bytes().unwrap() < 4096 {
            use commonfabric_core_store::instances::{Labeled, StateKey};
            db.write(|l, w| {
                w.handle_state(
                    StateKey {
                        site: SiteId([99; 32]),
                        lineage: l.plan.header.lineage,
                        partition: &[0],
                    },
                    id(-1),
                    &Labeled {
                        value: Value::Int(0),
                        label: 0,
                    },
                    |_, v| {
                        Ok(Labeled {
                            value: Value::Int(int(&v.value) + 1),
                            label: 0,
                        })
                    },
                )
            });
        }
        db.store().take_work();
    }
}

#[cfg(test)]
fn recompute(
    plan: &ExecutablePlan,
    query: u32,
    rows: &[(i64, Fields)],
    args: Fields,
) -> Vec<Fields> {
    let verified = commonfabric_core_verify::verify_plan(plan).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = Session::authenticated(
        "ada".into(),
        public.clone(),
        clearance("ada"),
        vec![],
        vec![],
        0,
    );
    let mut world = World::default();
    let rel = RelationId(0);
    world.existence.insert(rel, public.clone());
    world.existence_ceilings.insert(rel, public.clone());
    for &f in plan.relations[&rel].fields.keys() {
        world.field_labels.insert((rel, f), public.clone());
    }
    let datum = |v: &Value| Datum::new(scalar(v), public.clone());
    for (n, values) in rows {
        world.rows.insert(
            RowKey {
                relation: rel,
                id: id(*n),
            },
            commonfabric_core_exec::Row {
                existence: public.clone(),
                fields: values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (FieldId(i as u32), datum(v)))
                    .collect(),
            },
        );
    }
    let output = Evaluator::new(
        &verified,
        &world,
        &session,
        &SpaceIdentity::new(&[1; 32]),
        &Default::default(),
        &Default::default(),
    )
    .query(
        QueryId(query),
        &args.iter().map(datum).collect::<Vec<_>>(),
        &mut labels,
        100_000_000,
        &mut EvalCounters::default(),
    )
    .unwrap();
    output
        .rows
        .into_iter()
        .map(|row| {
            plan.relations[&rel]
                .fields
                .iter()
                .map(|(field, def)| {
                    commonfabric_core_exec::client::encode_field(
                        plan,
                        def.ty.ty,
                        row.field(*field).unwrap(),
                    )
                    .unwrap()
                })
                .collect()
        })
        .collect()
}

#[test]
fn t_tgt_13_control_rejects_unmatched_endpoints_and_syncs() {
    for mismatch in 0..4 {
        let failure = std::panic::catch_unwind(|| {
            let mut series = Series::new("control", 1, 1);
            series.pair(&mut [Rows, Documents], "probe", |arm, m| {
                if *arm == Documents {
                    match mismatch {
                        0 => m.w.syncs += 1,
                        1 => return false,
                        2 => m.event("unexpected", 1),
                        _ => {
                            m.authorize("bea", 1, true);
                        }
                    }
                }
                true
            });
        });
        assert!(failure.is_err());
    }
}

#[cfg(test)]
fn io_probe_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
#[allow(dead_code)]
pub mod parked;
