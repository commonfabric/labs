//! T-SEARCH-15 for the rows that a filter or a map of a stored collection
//! gives: the index and the scan agree after every change of a row.

use super::*;
use crate::exec_core::{empty, key};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::{
    Datum, Value,
    client::{self, BrowserPolicy, ConfirmedRow},
    eval::{EvalCounters, Evaluator, OutputRow, postings::Postings},
};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::decode_hashed_executable};
use commonfabric_core_kernel::{
    Atom, Clearance, Label, LabelDictionary, TimedLabel, make_principal,
};
use commonfabric_core_store::schema::Value as Stored;

const PATTERN: &str = r#"
import {pattern,searchText,type PatternState,type Default,type PerSession} from '@commonfabric/pattern-language';
type Note = {title:string; body:string; room:string; done:boolean; rank:number; topic?:string};
type State = {
    notes:Default<Note[],[]>;
    query:PerSession<Default<string,"">>;
    room:PerSession<Default<string,"">>;
    least:PerSession<Default<number,0>>;
};
const named = (title:string):string => {
    if (title==="") throw new Error("a note needs a title");
    return title;
};
export default pattern((s:PatternState<State>)=>({
    named:searchText(s.notes.filter(n=>n.room===s.room).map(n=>({text:named(n.title)})),s.query,{fields:r=>[r.text]})
        .map(h=>({score:h.score,text:h.row.text})),
    joined:searchText(s.notes.map(n=>({name:n.title,text:`${n.title} ${n.body}`})),s.query,{fields:r=>[r.text],match:"any"})
        .map(h=>({score:h.score,spans:h.spans,name:h.row.name})),
    open:searchText(s.notes.filter(n=>!n.done),s.query,{fields:n=>[n.title,n.body],weights:[2,1]})
        .map(h=>({score:h.score,spans:h.spans,title:h.row.title})),
    here:searchText(s.notes.filter(n=>n.room===s.room),s.query,{fields:n=>[n.body]})
        .map(h=>({score:h.score,title:h.row.title})),
    page:searchText(s.notes.filter(n=>!n.done&&n.room===s.room&&n.rank===s.least),s.query,{fields:n=>[n.title.toUpperCase(),n.body]})
        .slice(0,3).map(h=>({score:h.score,title:h.row.title})),
    topics:searchText(s.notes.filter(n=>n.topic===s.room).map(n=>({note:n,text:n.topic??""})),s.query,{fields:r=>[r.text,r.note.body]})
        .map(h=>({score:h.score,title:h.row.note.title}))
}));
"#;

/// The plan, the number of each field of the notes by its name, and the search
/// whose function can fail.
fn compiled() -> (ExecutablePlan, BTreeMap<String, u32>, QueryId) {
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), PATTERN.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let mut fields = lock.fields.into_values();
    let fields = fields.find(|fields| fields.active.contains_key("title"));
    let mut views = lock.views.active.iter();
    let (_, &named) = views.find(|(name, _)| name.ends_with(".named")).unwrap();
    let named = plan.views[&ViewId(named)].query;
    (plan, fields.unwrap().active, named)
}

/// A generator with a fixed sequence for each seed.
struct Draw(u64);

impl Draw {
    fn below(&mut self, n: u64) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n) as usize
    }

    fn text(&mut self, most: u64) -> String {
        let words = ["alpha", "beta", "Beta", "gamma", "é", "alphabet"];
        let count = self.below(most + 1);
        let words = (0..count).map(|_| words[self.below(words.len() as u64)]);
        words.collect::<Vec<_>>().join(" ")
    }
}

/// The graph refuses a search over more rows than an array holds.
const GRAPH_ROWS: usize = 4_096;
const ROOMS: [&str; 4] = ["alpha", "beta", "", "é"];
const RANKS: [f64; 4] = [0.0, -0.0, 1.0, f64::NAN];
/// Label classes of the stored rows: one that Ada may read, and one not.
const MINE: u32 = 1;
const OTHER: u32 = 2;

struct Fixture {
    fields: BTreeMap<String, u32>,
    named: QueryId,
    plan: Arc<InstalledPlan>,
    sites: BTreeMap<QueryId, Site>,
    relation: RelationId,
    store: Store,
    /// The highest number that a stored row had.
    rows: usize,
}

type Hits = Vec<(commonfabric_core_ir::identity::Id, Datum)>;

impl Fixture {
    fn new() -> Self {
        let (plan, fields, named) = compiled();
        let hash = executable_hash(&plan).unwrap();
        let mut store = Store::open_in_memory().unwrap();
        store.install_plan(&plan).unwrap();
        let plan = Arc::new(InstalledPlan::from_executable(plan, hash).unwrap());
        let mut sites = BTreeMap::new();
        for (&id, query) in &plan.verified().queries {
            if let Some(site) = Site::new(&plan.verified(), query, sites.len() as u32) {
                assert!(site.runs_functions());
                sites.insert(id, site.with_plan(Some(&plan)));
            }
        }
        assert_eq!(sites.len(), 6);
        let relation = sites.values().next().unwrap().relation;
        for site in sites.values() {
            assert_eq!(site.relation, relation);
            store
                .write(|w| {
                    w.prepare_text_site(site.index, b"test")?;
                    w.publish_text_site(site.index, b"test")
                })
                .unwrap();
        }
        Self {
            fields,
            named,
            plan,
            sites,
            relation,
            store,
            rows: 0,
        }
    }

    fn note(&self, draw: &mut Draw, id: u32, hidden: bool) -> Row {
        let relation = key(self.plan.verified().executable(), self.relation);
        let indexes = self.store.indexes(relation).unwrap();
        let mut row = empty(row_id(id), [0; 32], 0, &indexes);
        let mut set = |name: &str, value| row.fields.insert(self.fields[name], value);
        set("title", Stored::text(&draw.text(3).as_str().into()));
        set("body", Stored::text(&draw.text(8).as_str().into()));
        set("room", Stored::text(&ROOMS[draw.below(4)].into()));
        set("done", Stored::Bool(draw.below(3) == 0));
        set("rank", Stored::Number(RANKS[draw.below(4)].to_bits()));
        if draw.below(2) == 0 {
            set("topic", Stored::text(&ROOMS[draw.below(4)].into()));
        }
        row.occurrence = Some(u64::from(id).to_be_bytes().to_vec());
        if draw.below(4) == 0 {
            row.labels.existence = MINE;
        }
        let names = ["title", "body", "room", "done", "rank", "topic"];
        if draw.below(3) == 0 {
            row.field_labels
                .insert(self.fields[names[draw.below(6)]], MINE);
        }
        if hidden {
            row.field_labels
                .insert(self.fields[names[draw.below(6)]], OTHER);
        }
        row
    }

    /// Writes or removes each row and its index entries in one transaction.
    fn put(&mut self, rows: &[(u32, Option<Row>)]) {
        let last = rows.iter().map(|(id, _)| *id as usize).max();
        self.rows = self.rows.max(last.unwrap_or_default());
        let relation = key(&self.plan.verified(), self.relation);
        let sites = &self.sites;
        self.store
            .write(|w| {
                for (id, row) in rows {
                    let id = row_id(*id);
                    let old = w.get(relation, &id)?;
                    match row {
                        Some(row) => w.upsert(relation, row)?,
                        None if old.is_some() => assert!(w.delete(relation, &id)?),
                        None => continue,
                    }
                    for site in sites.values() {
                        change(w, site, old.as_ref(), row.as_ref())?;
                    }
                }
                Ok(())
            })
            .unwrap();
    }

    /// Gives each search's hits with their labels, from the index, from the
    /// scan of a retired index and from the graph. Returns how many of the
    /// searches were refused, how many gave a hit, and how many scanned the
    /// rows because the function of a row failed.
    fn compare(&self, room: &str, least: f64, text: &str) -> [usize; 3] {
        let verified = self.plan.verified();
        let plan = verified.executable();
        let stored = key(plan, self.relation);
        let mut totals = [0; 3];
        self.store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let mut labels = LabelDictionary::new();
                let public = labels.public();
                let mut private = |user: &str| {
                    labels
                        .intern(Label {
                            confidentiality: vec![vec![Atom::User(user.into())]],
                            ..Default::default()
                        })
                        .unwrap()
                };
                let classes = BTreeMap::from([(MINE, private("Ada")), (OTHER, private("Bo"))]);
                let rows = snapshot.scan_relation(stored)?;
                let rows = rows.into_iter().map(|row| ConfirmedRow {
                    relation: self.relation,
                    row: row.into(),
                });
                let policy = BrowserPolicy::default();
                let mut world =
                    client::materialize(&policy, plan, rows, &mut labels, &classes).unwrap();
                let user = [Atom::User("Ada".into())];
                let ada = make_principal(0, &user);
                let session = commonfabric_core_exec::cfc::Session::authenticated(
                    "Ada".into(),
                    public.clone(),
                    Clearance::new(&ada, &[], Default::default()),
                    vec![],
                    vec![],
                    0,
                );
                for id in self.sites.keys() {
                    let query = &plan.queries[id];
                    let Operator::IndexedSearch { target, .. } = &query.nodes[1].operator else {
                        panic!("{query:?}")
                    };
                    for parameter in &query.parameters {
                        let searched = *target == QueryArgument::Parameter { id: parameter.id };
                        let value = match plan.types[parameter.ty.0 as usize] {
                            TypeDef::Number => Value::Number(Number::new(least)),
                            _ if searched => Value::Text(text.into()),
                            _ => Value::Text(room.into()),
                        };
                        world
                            .query_parameters
                            .insert((*id, parameter.id), Datum::new(value, public.clone()));
                    }
                }
                let retired = self.sites.iter().map(|(&id, site)| {
                    let mut site = site.clone();
                    site.scan_only = true;
                    (id, site)
                });
                let retired = retired.collect();
                let identity = SpaceIdentity::new(&[9; 32]);
                let (bindings, authority) = Default::default();
                let expired = BTreeSet::new();
                let indexed = Postings {
                    snapshot,
                    sites: &self.sites,
                    classes: &classes,
                    expired: &expired,
                };
                let scanned = Postings {
                    sites: &retired,
                    ..indexed
                };
                for &id in self.sites.keys() {
                    let mut read = |source: Option<&Postings>| -> Option<(Hits, TimedLabel)> {
                        let mut evaluator = Evaluator::new(
                            &verified, &world, &session, &identity, &bindings, &authority,
                        );
                        evaluator.postings = source;
                        let mut counters = EvalCounters::default();
                        let output = evaluator.query(id, &[], &mut labels, 1 << 40, &mut counters);
                        if source.is_some_and(|source| !source.sites[&id].scan_only)
                            && counters.rows_scanned > 0
                        {
                            assert_eq!((id, output.is_err()), (self.named, true));
                            totals[2] += 1;
                        }
                        let output = output.ok()?;
                        let hit = |row: OutputRow| (row.id, row.record);
                        Some((output.rows.into_iter().map(hit).collect(), output.existence))
                    };
                    let expected = read(Some(&scanned));
                    let graph = read(None);
                    if graph.is_some() || self.rows <= GRAPH_ROWS {
                        assert_eq!(graph, expected, "scan of {id:?}");
                    }
                    assert_eq!(read(Some(&indexed)), expected, "index of {id:?}");
                    totals[0] += usize::from(expected.is_none());
                    totals[1] += usize::from(expected.is_some_and(|(hits, _)| !hits.is_empty()));
                }
                Ok(())
            })
            .unwrap();
        totals
    }
}

fn row_id(id: u32) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&id.to_be_bytes());
    bytes
}

/// 100,000 notes, of which none fails or is withheld. Takes minutes without
/// optimization.
#[test]
#[ignore = "indexes 100,000 rows"]
fn t_search_15_a_filtered_search_of_100_000_rows_matches_the_scan() {
    let mut fixture = Fixture::new();
    let mut draw = Draw(0x5ea2_c400_0010_0000);
    let ids: Vec<u32> = (1..=100_000).collect();
    for ids in ids.chunks(200) {
        let rows = ids.iter().map(|&id| {
            let mut row = fixture.note(&mut draw, id, false);
            let title = row.fields.get_mut(&fixture.fields["title"]).unwrap();
            if *title == Stored::text(&"".into()) {
                *title = Stored::text(&"gamma".into());
            }
            (id, Some(row))
        });
        let rows: Vec<_> = rows.collect();
        fixture.put(&rows);
    }
    for (room, least, text) in [
        ("alpha", 0.0, "alpha"),
        ("", 1.0, "beta gamma"),
        ("é", -0.0, "alphabet é"),
    ] {
        let found = fixture.compare(room, least, text);
        assert_eq!(found, [0, 6, 0], "{text}");
    }
}

#[test]
fn t_search_15_a_filtered_search_matches_the_scan_after_every_change() {
    let mut fixture = Fixture::new();
    let mut draw = Draw(0x5ea2_c400_0000_0015);
    let [mut refused, mut found, mut scanned] = [0; 3];
    for step in 0..240 {
        let id = draw.below(20) as u32 + 1;
        // One row in some steps holds a value that Ada may not read. The
        // next step replaces it, so that later searches can answer again.
        let hidden = step % 4 == 0;
        let row = (draw.below(5) != 0).then(|| fixture.note(&mut draw, id, hidden));
        fixture.put(&[(id, row)]);
        let room = ROOMS[draw.below(4)];
        let least = RANKS[draw.below(4)];
        let text = draw.text(2);
        let totals = fixture.compare(room, least, &text);
        refused += totals[0];
        found += totals[1];
        scanned += totals[2];
        if hidden {
            fixture.put(&[(id, None)]);
        }
    }
    // The sequence reaches each outcome often enough to compare them.
    assert!(
        refused > 40 && found > 200 && scanned > 20,
        "{refused} refused, {found} found, {scanned} scanned"
    );
}
