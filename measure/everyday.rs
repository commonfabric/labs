//! Everyday reads and writes of one relation, by the order of its identifiers.
//! usage: everyday DIR ROWS random|timed|mixed
use std::{collections::BTreeMap, fs::File, os::fd::AsRawFd, path::Path, time::Instant};
use commonfabric_core_ir::{identity::*, plan::*};
use commonfabric_core_store::{binding::{Row, RowLabels, Store, Window}, image::Cursor, schema::{Index, RelationKey, Value}};

const RELATION: RelationKey = RelationKey { lineage: LineageId([7; 32]), relation: RelationId(1) };
struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
  fn below(&mut self, n: u64) -> u64 { self.next() % n } }
fn plan() -> ExecutablePlan {
    let ft = |ty, optional| FieldType { ty: TypeId(ty), optional, requires_integrity: None };
    let fields = [(1, ft(0, true)), (2, ft(1, true)), (3, ft(0, true)), (4, ft(0, true))];
    let order = |f, direction| IndexDef::Ordered { keys: vec![OrderKey { column: OrderColumn::Field { field: FieldId(f) }, direction }] };
    ExecutablePlan {
        header: Header { format_version: 1, language_version: 1, execution_profile: ProfileHash([0; 32]), lineage: RELATION.lineage },
        types: vec![TypeDef::Int, TypeDef::String, TypeDef::Row { fields: fields.iter().map(|(f, t)| (FieldId(*f), t.clone())).collect() }],
        relations: BTreeMap::from([(RELATION.relation, RelationDef {
            row_type: TypeId(2), kind: RowKind::Record, scope: Scope::PerSpace,
            fields: fields.iter().map(|(f, t)| (FieldId(*f), FieldDef { ty: t.clone(), nested_path: None, storage: StorageClass::Column, default: None, floor: None, write_ceiling: None })).collect(),
            owner_column: None, policies: Default::default(), allow_skip: false,
            indexes: BTreeMap::from([(SearchIndexId(1), order(1, Direction::Descending)), (SearchIndexId(3), order(3, Direction::Ascending))]),
            source: RelationSource::Stored })]),
        inputs: BTreeMap::new(), queries: BTreeMap::new(), views: BTreeMap::new(), constants: vec![], functions: vec![], handlers: BTreeMap::new(),
        rules: BTreeMap::new(), effects: BTreeMap::new(), templates: BTreeMap::new(), sub_plans: BTreeMap::new(), policies: BTreeMap::new(), labels: BTreeMap::new(), interface: Default::default(),
    }
}
fn cpu() -> f64 { let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 }; unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) }; t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6 }
/// Takes the pages of the file out of the system's cache.
fn drop_cache(path: &Path) { for s in ["", "-wal"] { let p = format!("{}{s}", path.display()); if let Ok(f) = File::open(p) { f.sync_all().unwrap(); let len = f.metadata().unwrap().len() as usize; if len > 0 { unsafe { let at = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0); assert!(at != libc::MAP_FAILED); assert_eq!(libc::msync(at, len, libc::MS_INVALIDATE), 0); libc::munmap(at, len); } } } } }
/// The bytes that this process wrote to files (ri_logical_writes), and read from the disk.
fn usage() -> [u64; 40] { unsafe extern "C" { fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut [u64; 40]) -> i32; } let mut u = [0; 40]; assert_eq!(0, unsafe { proc_pid_rusage(std::process::id() as i32, 4, &mut u) }); u }
fn written() -> u64 { usage()[WRITES] }
const WRITES: usize = 29;

struct Bench { store: Option<Store>, path: std::path::PathBuf, ids: Vec<[u8; 32]>, rng: Rng, seq: u64, mode: String, secret: SpaceIdentity, n: u64, body: String }
impl Bench {
    fn id(&mut self) -> [u8; 32] {
        let k = self.seq; self.seq += 1;
        let cause = Cause::Created { ingress: k, site: SiteId([3; 32]), ordinal: 0 };
        let timed = match self.mode.as_str() { "random" => false, "timed" => true, _ => k >= self.n / 2 };
        // 400 rows arrive in each second.
        *if timed { mint_in_event(&self.secret, 1_790_000_000 + (k / 400) as i64, &cause) } else { mint(&self.secret, &cause) }.as_bytes()
    }
    fn row(&mut self) -> Row {
        let id = self.id(); let k = self.seq as i64; let len = 1000 + self.rng.below(2000) as usize; let at = self.rng.below(4000) as usize;
        let received = 1_600_000_000 + k * 60 + self.rng.below(600) as i64;
        self.ids.push(id);
        Row { id, partition: 0, owner: [1; 32], issuer: None, labels: RowLabels::default(), expiry: None, version: 1,
            occurrence: Some((k as u64 * 1024).to_be_bytes().to_vec()),
            fields: BTreeMap::from([(1, Value::Int(received)), (2, Value::Text(self.body[at..at + len].into())), (3, Value::Int(self.rng.below((self.n / 200).max(1)) as i64)), (4, Value::Int(0))]),
            field_labels: BTreeMap::new(), reference_labels: BTreeMap::new(),
            visibility: BTreeMap::from([(Index::Owner, 0), (Index::Declared(1), 0), (Index::Declared(3), 0)]) }
    }
    fn s(&mut self) -> &mut Store { self.store.as_mut().unwrap() }
    fn time(&mut self, name: &str, samples: usize, cold: bool, mut op: impl FnMut(&mut Bench) -> usize) {
        let (mut wall, mut proc, mut bytes, mut got) = (vec![], vec![], vec![], 0);
        for i in 0..samples + if cold { 0 } else { samples / 5 } {
            if cold { self.store.take().unwrap().park().unwrap(); drop_cache(&self.path); self.store = Some(Store::open(&self.path).unwrap()); self.s().read(|s| s.log_head()).unwrap(); }
            let (b, c, t) = (written(), cpu(), Instant::now());
            got = op(self);
            let w = t.elapsed().as_secs_f64() * 1e3; let c = cpu() - c;
            if cold || i >= samples / 5 { wall.push(w); proc.push(c); bytes.push((written() - b) as f64) }
        }
        let q = |v: &mut Vec<f64>, p: f64| { v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * p) as usize] };
        println!("{}\t{}\t{name}{}\t{:.4}\t{:.4}\t{:.4}\t{:.0}\t{got}", self.mode, self.n, if cold { " cold" } else { "" }, q(&mut wall, 0.5), q(&mut wall, 0.95), proc.iter().sum::<f64>() / proc.len() as f64, q(&mut bytes, 0.5));
    }
    fn empty_log(&mut self) { self.store.take().unwrap().park().unwrap(); self.store = Some(Store::open(&self.path).unwrap()); }
    fn get(&mut self, ids: &[[u8; 32]]) -> usize { self.s().read(|s| { let mut n = 0; for id in ids { n += s.get(RELATION, id)?.is_some() as usize } Ok(n) }).unwrap() }
    fn window(&mut self, index: Index, prefix: &[Option<Value>], reverse: bool, limit: u32, after: Option<Cursor>) -> usize {
        self.s().read(|s| Ok(s.ordered_page(RELATION, Window { index, class: 0, prefix, reverse, limit }, after.as_ref())?.len())).unwrap() }
    fn reads(&mut self, when: &str) {
        for cold in [false, true] {
            let k = if cold { 60 } else { 1000 };
            self.time(&format!("{when}row by id"), k, cold, |b| { let i = b.rng.below(b.ids.len() as u64) as usize; let id = b.ids[i]; b.get(&[id]) });
            self.time(&format!("{when}50 rows by id, spread"), k, cold, |b| { let ids: Vec<_> = (0..50).map(|_| { let i = b.rng.below(b.ids.len() as u64) as usize; b.ids[i] }).collect(); b.get(&ids) });
            self.time(&format!("{when}50 rows by id, neighbors"), k, cold, |b| { let i = b.rng.below(b.ids.len() as u64 - 50) as usize; let ids = b.ids[i..i + 50].to_vec(); b.get(&ids) });
            self.time(&format!("{when}window of 50, first page"), k, cold, |b| b.window(Index::Declared(1), &[], false, 50, None));
            self.time(&format!("{when}window of 50, middle"), k, cold, |b| { let at = 1_600_000_000 + b.rng.below(b.n) as i64 * 60; b.window(Index::Declared(1), &[], false, 50, Some(Cursor { values: vec![Some(Value::Int(at))], id: [0; 32] })) });
            self.time(&format!("{when}filter with 200 hits"), k, cold, |b| { let g = b.rng.below((b.n / 200).max(1)) as i64; b.window(Index::Declared(3), &[Some(Value::Int(g))], false, 200, None) });
        }
        let k = if self.n > 10_000 { 5 } else { 60 };
        for cold in [false, true] { self.time(&format!("{when}scan of all rows"), k, cold, |b| b.s().read(|s| s.scan_relation(RELATION)).unwrap().len()); }
    }
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let n: u64 = a[2].parse().unwrap(); let path = Path::new(&a[1]).join("space.sqlite"); std::fs::create_dir_all(&a[1]).unwrap();
    let mut rng = Rng(0x9e3779b97f4a7c15); let mut body = String::new(); while body.len() < 8000 { body.push_str(&format!("{:x} ", rng.next())); }
    let mut store = Store::open(&path).unwrap(); store.install_plan(&plan()).unwrap();
    let mut b = Bench { store: Some(store), path: path.clone(), ids: vec![], rng, seq: 0, mode: a[3].clone(), secret: SpaceIdentity::new(&[5; 32]), n, body };
    let t = Instant::now();
    while b.seq < n { if b.seq % 1000 == 0 { b.empty_log() } let rows: Vec<Row> = (0..100.min(n - b.seq)).map(|_| b.row()).collect(); b.s().write(|w| { for r in &rows { w.upsert(RELATION, r)? } Ok(()) }).unwrap(); }
    println!("{}\t{n}\tfill rows/s\t{:.0}\t0\t0\t0\t0", a[3], n as f64 / t.elapsed().as_secs_f64());
    b.store.take().unwrap().park().unwrap(); let size = std::fs::metadata(&path).unwrap().len(); b.store = Some(Store::open(&path).unwrap());
    println!("{}\t{n}\tfile bytes per row\t{}\t0\t0\t0\t0", a[3], size / n);
    b.reads("");
    let writes = |b: &mut Bench| {
        b.empty_log(); b.get(&b.ids[..50.min(b.ids.len())].to_vec());
        b.time("insert a row", 600, false, |b| { let r = b.row(); b.s().write(|w| w.upsert(RELATION, &r)).unwrap(); 1 });
        b.empty_log(); b.get(&b.ids[..50.min(b.ids.len())].to_vec());
        b.time("change a field", 600, false, |b| { let i = b.rng.below(b.ids.len() as u64) as usize; let id = b.ids[i]; b.s().write(|w| { let mut r = w.get(RELATION, &id)?.unwrap(); r.fields.insert(4, Value::Int(r.version)); r.version += 1; w.upsert(RELATION, &r) }).unwrap(); 1 });
        b.empty_log(); b.get(&b.ids[..50.min(b.ids.len())].to_vec());
        b.time("move a row", 600, false, |b| { let i = b.rng.below(b.ids.len() as u64) as usize; let id = b.ids[i]; let to = b.rng.below(b.n * 1024); b.s().write(|w| { let mut r = w.get(RELATION, &id)?.unwrap(); r.occurrence = Some(to.to_be_bytes().to_vec()); r.version += 1; w.upsert(RELATION, &r) }).unwrap(); 1 });
        b.empty_log(); b.get(&b.ids[..50.min(b.ids.len())].to_vec());
        b.time("delete a row", (b.n as usize / 5).min(600), false, |b| { let i = b.rng.below(b.ids.len() as u64) as usize; let id = b.ids.swap_remove(i); b.s().write(|w| w.delete(RELATION, &id)).unwrap() as usize });
    };
    writes(&mut b);
    // A tenth of the rows goes, and another tenth gets a body of another length.
    for k in 0..n / 10 { if k % 200 == 0 { b.empty_log() } let i = b.rng.below(b.ids.len() as u64) as usize; let id = b.ids.swap_remove(i); let j = b.rng.below(b.ids.len() as u64) as usize; let other = b.ids[j]; let len = 500 + (k * 37 % 3500) as usize; let text = b.body[..len].to_string();
        b.s().write(|w| { w.delete(RELATION, &id)?; let mut r = w.get(RELATION, &other)?.unwrap(); r.fields.insert(2, Value::Text(text.into())); r.version += 1; w.upsert(RELATION, &r) }).unwrap(); }
    b.reads("after edits: ");
    b.store.take().unwrap().park().unwrap(); println!("{}\t{n}\tafter edits: file bytes per row\t{}\t0\t0\t0\t0", a[3], std::fs::metadata(&path).unwrap().len() / b.ids.len() as u64);
}
