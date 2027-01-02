//! T-SEARCH-15 for the rows that a filter or a map of a stored collection
//! gives: the index and the scan agree after every change of a row.

use super::*;
use crate::exec_core::{empty, key};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, PlanLock, compile_in_process,
};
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
import {pattern,searchText,type PatternState,type Default,type PerSession,type Principal} from '@commonfabric/pattern-language';
type Kind = "plan"|"log";
interface Lesson {name:string}
type Note = {title:string; body:string; room:string; done:boolean; rank:number; kind:Kind; topic?:string; by:Principal; lesson?:Lesson};
type State = {
    lessons:Default<Lesson[],[]>;
    notes:Default<Note[],[]>;
    query:PerSession<Default<string,"">>;
    room:PerSession<Default<string,"">>;
    least:PerSession<Default<number,0>>;
    done:PerSession<Default<boolean,false>>;
    kind:PerSession<Default<Kind,"plan">>;
};
const named = (title:string):string => {
    if (title==="") throw new Error("a note needs a title");
    return title;
};
const graded = (body:string):string => {
    if (body==="") throw new Error("a note needs a body");
    return body;
};
const topicOf = (n:Note):string|undefined => named(n.title)==="beta"?undefined:n.topic;
export default pattern((s:PatternState<State>,{viewer})=>({
lessons:s.lessons.length,
SEARCHES
}));
"#;

/// Each search by its name: the rows, the options and what it does with the
/// hits. The compiler gives a slice of the rows no index, so the pattern has
/// each search a second time as the search that the index has to match.
const SEARCHES: [[&str; 4]; 12] = [
    [
        "named",
        "s.notes.filter(n=>n.room===s.room).map(n=>({text:named(n.title)}))",
        "{fields:r=>[r.text]}",
        ".map(h=>({score:h.score,text:h.row.text}))",
    ],
    // Neither the filter nor the search reads the body.
    [
        "graded",
        "s.notes.filter(n=>n.room===s.room).map(n=>({text:n.title,grade:graded(n.body)}))",
        "{fields:r=>[r.text]}",
        ".map(h=>({score:h.score,text:h.row.text}))",
    ],
    [
        "joined",
        "s.notes.map(n=>({name:n.title,text:`${n.title} ${n.body}`}))",
        "{fields:r=>[r.text],match:'any'}",
        ".map(h=>({score:h.score,spans:h.spans,name:h.row.name}))",
    ],
    [
        "open",
        "s.notes.filter(n=>!n.done)",
        "{fields:n=>[n.title,n.body],weights:[2,1]}",
        ".map(h=>({score:h.score,spans:h.spans,title:h.row.title}))",
    ],
    [
        "here",
        "s.notes.filter(n=>n.room===s.room)",
        "{fields:n=>[n.body]}",
        ".map(h=>({score:h.score,title:h.row.title}))",
    ],
    [
        "all",
        "s.notes.filter(n=>!n.done&&n.room===s.room&&n.rank===s.least)",
        "{fields:n=>[n.title.toUpperCase(),n.body]}",
        ".slice(0,3).map(h=>({score:h.score,title:h.row.title}))",
    ],
    [
        "labeled",
        "s.notes.filter(n=>n.topic===s.room).map(n=>({note:n,text:n.topic??''}))",
        "{fields:r=>[r.text,r.note.body]}",
        ".map(h=>({score:h.score,title:h.row.note.title}))",
    ],
    [
        "later",
        "s.notes.filter(n=>n.room===s.room&&!n.done).filter(n=>n.rank===s.least&&named(n.title)!=='')",
        "{fields:n=>[n.body]}",
        ".map(h=>({score:h.score,title:h.row.title}))",
    ],
    [
        "optional",
        "s.notes.filter(n=>n.rank===s.least&&topicOf(n)===s.room)",
        "{fields:n=>[n.body]}",
        ".map(h=>({score:h.score,title:h.row.title}))",
    ],
    [
        "own",
        "s.notes.filter(n=>n.by===viewer&&!n.done)",
        "{fields:n=>[n.title]}",
        ".map(h=>({score:h.score,title:h.row.title}))",
    ],
    [
        "taught",
        "s.notes.filter(n=>n.lesson!==undefined)",
        "{fields:n=>[n.body]}",
        ".map(h=>({score:h.score,title:h.row.title}))",
    ],
    [
        "typed",
        "s.notes.filter(n=>s.kind===n.kind&&n.done===s.done)",
        "{fields:n=>[n.body]}",
        ".map(h=>({score:h.score,title:h.row.title}))",
    ],
];

/// The searches of which a function can fail.
const FAILING: [&str; 4] = ["named", "graded", "later", "optional"];

/// Compiles `source`, as the next version of the pattern with this lock if there is one.
fn compile(source: String, lock: Option<PlanLock>) -> CompiledPlan {
    let lock_mode = match lock {
        Some(_) => LockMode::Update,
        None => LockMode::Init,
    };
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source)].into(),
        lock,
        edits: Default::default(),
        lock_mode,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    *compiled
}

/// The plan, the number of each field of the notes by its name, and the two
/// queries of each search.
fn compiled() -> (ExecutablePlan, BTreeMap<String, u32>, Vec<[QueryId; 2]>) {
    let searches = SEARCHES.map(|[name, rows, options, then]| {
        format!(
            "{name}:searchText({rows},s.query,{options}){then},
            {name}Again:searchText({rows}.slice(0),s.query,{options}){then}"
        )
    });
    let compiled = compile(PATTERN.replace("SEARCHES", &searches.join(",")), None);
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let mut fields = lock.fields.into_values();
    let fields = fields.find(|fields| fields.active.contains_key("title"));
    let query = |name: String| {
        let mut views = lock.views.active.iter();
        let (_, &view) = views.find(|(path, _)| path.ends_with(&name)).unwrap();
        plan.views[&ViewId(view)].query
    };
    let queries = SEARCHES.map(|[name, ..]| [format!(".{name}"), format!(".{name}Again")]);
    let queries = queries.map(|names| names.map(query)).to_vec();
    (plan, fields.unwrap().active, queries)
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

/// The two lessons that notes refer to.
const LESSON: u32 = 1_000_000;
const REMOVED: u32 = LESSON + 1;

/// The values that a search is given.
struct Asked<'a> {
    text: &'a str,
    room: &'a str,
    least: f64,
    done: bool,
    kind: u32,
    /// Whether the room is confidential to Ada.
    private: bool,
}

struct Fixture {
    fields: BTreeMap<String, u32>,
    queries: Vec<[QueryId; 2]>,
    plan: Arc<InstalledPlan>,
    sites: BTreeMap<QueryId, Site>,
    relation: RelationId,
    lessons: RelationId,
    /// Whether one of the two lessons is removed.
    removed: bool,
    store: Store,
    /// The highest number that a stored row had.
    rows: usize,
}

/// What the searches of one comparison did.
#[derive(Default)]
struct Compared {
    refused: usize,
    /// The searches that gave a hit.
    found: BTreeSet<&'static str>,
    /// The searches that read the rows because the function of a row failed.
    scanned: usize,
}

/// Each hit with the label of its record and the record's values.
type Hits = Vec<(commonfabric_core_ir::identity::Id, TimedLabel, Vec<Datum>)>;

impl Fixture {
    fn new() -> Self {
        let (plan, fields, queries) = compiled();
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
        let indexed: BTreeSet<_> = queries.iter().map(|[id, _]| *id).collect();
        assert!(sites.keys().eq(&indexed));
        let relation = sites.values().next().unwrap().relation;
        let lessons = client::optional_targets(&plan.verified(), relation);
        assert_eq!(lessons.len(), 1, "the lists that a note refers to");
        let lessons = lessons.into_iter().next().unwrap();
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
            queries,
            plan,
            sites,
            relation,
            lessons,
            removed: false,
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
        set("kind", Stored::Enum(draw.below(2) as u32));
        let by = Text::from(["Ada", "Bo"][id as usize % 2]);
        set("by", Stored::Opaque(by.index_key().to_vec()));
        if draw.below(2) == 0 {
            set("topic", Stored::text(&ROOMS[draw.below(4)].into()));
        }
        if let lesson @ (LESSON | REMOVED) = LESSON + id % 3 {
            set("lesson", Stored::Ref(row_id(lesson)));
        }
        row.occurrence = Some(u64::from(id).to_be_bytes().to_vec());
        if draw.below(4) == 0 {
            row.labels.existence = MINE;
        }
        if draw.below(4) == 0 {
            row.labels.derived = MINE;
        }
        let names = [
            "title", "body", "room", "done", "rank", "kind", "topic", "by",
        ];
        if draw.below(3) == 0 {
            row.field_labels
                .insert(self.fields[names[draw.below(8)]], MINE);
        }
        if hidden {
            row.field_labels
                .insert(self.fields[names[draw.below(8)]], OTHER);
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

    /// Compares each search's hits and their labels from the index with those
    /// from the scan of a retired index and from the search that has no index.
    fn compare(&self, asked: Asked) -> Compared {
        let verified = self.plan.verified();
        let plan = verified.executable();
        let stored = key(plan, self.relation);
        let mut compared = Compared::default();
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
                let lesson = self.fields["lesson"];
                let mut lessons = rows.iter().filter_map(|row| row.fields.get(&lesson));
                let removed =
                    self.removed && lessons.any(|lesson| *lesson == Stored::Ref(row_id(REMOVED)));
                let rows = rows.into_iter().map(|row| ConfirmedRow {
                    relation: self.relation,
                    row: row.into(),
                });
                let definition = &plan.relations[&self.lessons];
                let name = definition.fields.keys().next().unwrap().0;
                let lessons = [LESSON, REMOVED].into_iter();
                let lessons = lessons.filter(|&id| !(self.removed && id == REMOVED));
                let lessons = lessons.map(|id| {
                    let mut row = empty(row_id(id), [0; 32], 0, &[]);
                    row.fields.insert(name, Stored::text(&"lesson".into()));
                    ConfirmedRow {
                        relation: self.lessons,
                        row: row.into(),
                    }
                });
                let rows = lessons.chain(rows);
                let policy = BrowserPolicy::default();
                let user = [Atom::User("Ada".into())];
                let ada = make_principal(0, &user);
                let missing = client::MissingTarget::Gone {
                    loaded: &|_| true,
                    reader: &Clearance::new(&ada, &[], Default::default(), None),
                };
                let labeled = &mut labels;
                let world =
                    client::materialize_with(&policy, plan, rows, labeled, &classes, missing);
                let mut world = world.unwrap();
                let session = commonfabric_core_exec::cfc::Session::authenticated(
                    "Ada".into(),
                    public.clone(),
                    Clearance::new(&ada, &[], Default::default(), None),
                    vec![],
                    vec![],
                    0,
                );
                for id in self.queries.as_flattened() {
                    let query = &plan.queries[id];
                    let targets = query.nodes.iter().filter_map(|node| match &node.operator {
                        Operator::IndexedSearch { target, .. }
                        | Operator::RecomputedSearch { target, .. } => Some(target),
                        _ => None,
                    });
                    let targets: Vec<_> = targets.collect();
                    let room = if asked.private {
                        &classes[&MINE]
                    } else {
                        &public
                    };
                    for parameter in &query.parameters {
                        let searched = [&QueryArgument::Parameter { id: parameter.id }];
                        let (value, label) = match &plan.types[parameter.ty.0 as usize] {
                            TypeDef::Number => (Value::Number(Number::new(asked.least)), &public),
                            TypeDef::Bool => (Value::Bool(asked.done), &public),
                            TypeDef::Enum { .. } => (Value::Enum(asked.kind), &public),
                            _ if targets == searched => (Value::Text(asked.text.into()), &public),
                            _ => (Value::Text(asked.room.into()), room),
                        };
                        world
                            .query_parameters
                            .insert((*id, parameter.id), Datum::new(value, label.clone()));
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
                for (&[id, again], [name, ..]) in self.queries.iter().zip(SEARCHES) {
                    let mut read = |id, source: Option<&Postings>| -> Option<(Hits, TimedLabel)> {
                        let mut evaluator = Evaluator::new(
                            &verified, &world, &session, &identity, &bindings, &authority,
                        );
                        evaluator.postings = source;
                        let mut counters = EvalCounters::default();
                        let output = evaluator.query(id, &[], &mut labels, 1 << 40, &mut counters);
                        let indexed = source.is_some_and(|source| !source.sites[&id].scan_only);
                        if indexed && name == "taught" {
                            // The index still has the notes of the removed lesson.
                            assert_eq!(counters.rows_scanned > 0, removed);
                        } else if indexed && counters.rows_scanned > 0 {
                            assert!(output.is_err() && FAILING.contains(&name), "{name}");
                            compared.scanned += 1;
                        }
                        let output = output.ok()?;
                        // The two exports of a search number their fields
                        // differently, in the same order.
                        let hit = |row: OutputRow| match &*row.record.value {
                            Value::Record(fields) => {
                                let fields = fields.values().cloned().collect();
                                (row.id, row.record.label.clone(), fields)
                            }
                            value => panic!("{value:?}"),
                        };
                        Some((output.rows.into_iter().map(hit).collect(), output.existence))
                    };
                    let expected = read(id, Some(&scanned));
                    if self.rows <= GRAPH_ROWS {
                        assert_eq!(read(again, None), expected, "scan of {name}");
                    }
                    assert_eq!(read(id, Some(&indexed)), expected, "index of {name}");
                    match expected {
                        Some((hits, _)) if hits.is_empty() => {}
                        Some(_) => assert!(compared.found.insert(name)),
                        None => compared.refused += 1,
                    }
                }
                Ok(())
            })
            .unwrap();
        compared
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
            for name in ["title", "body"] {
                let text = row.fields.get_mut(&fixture.fields[name]).unwrap();
                if *text == Stored::text(&"".into()) {
                    *text = Stored::text(&"gamma".into());
                }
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
        let found = fixture.compare(Asked {
            text,
            room,
            least,
            done: false,
            kind: 0,
            private: false,
        });
        assert_eq!(found.found.len(), SEARCHES.len(), "{text}");
        assert_eq!([found.refused, found.scanned], [0, 0], "{text}");
    }
}

/// A build over stored rows runs the functions of a plan that no one gave it.
#[test]
fn t_search_15_a_filtered_search_is_indexed_when_its_rows_exist_already() {
    let mut fixture = Fixture::new();
    let mut draw = Draw(11);
    for id in 1..=40 {
        let row = fixture.note(&mut draw, id, false);
        fixture.put(&[(id, Some(row))]);
    }
    let plan = fixture.plan.verified().executable().clone();
    let hash = fixture.plan.verified().hash();
    let built = ExecSpaceCore::ensure_directory_text(
        &mut fixture.store,
        &plan,
        hash,
        &mut Checked::default(),
    )
    .unwrap();
    let built = &built.sites[&plan.header.lineage];
    assert!(built.keys().eq(fixture.sites.keys()));
    assert!(built.values().all(|site| !site.scan_only));
    let owners: BTreeSet<_> = [[0; 32]].into();
    fixture.sites = built
        .iter()
        .map(|(&id, site)| (id, site.clone().for_owners(owners.clone())))
        .collect();
    let found = fixture.compare(Asked {
        text: "alpha",
        room: "alpha",
        least: 0.0,
        done: false,
        kind: 0,
        private: false,
    });
    assert!(found.found.len() > 4, "{:?} found", found.found);
}

#[test]
fn t_search_15_a_filtered_search_matches_the_scan_after_every_change() {
    let mut fixture = Fixture::new();
    let mut draw = Draw(0x5ea2_c400_0000_0015);
    let [mut refused, mut scanned] = [0; 2];
    let mut found = BTreeMap::new();
    for step in 0..240 {
        let id = draw.below(20) as u32 + 1;
        // One row in some steps holds a value that Ada may not read. The
        // next step replaces it, so that later searches can answer again.
        let hidden = step % 4 == 0;
        let row = (draw.below(5) != 0).then(|| fixture.note(&mut draw, id, hidden));
        fixture.put(&[(id, row)]);
        fixture.removed = step % 6 > 3;
        let compared = fixture.compare(Asked {
            text: &draw.text(2),
            room: ROOMS[draw.below(4)],
            least: RANKS[draw.below(4)],
            done: draw.below(2) == 0,
            kind: draw.below(2) as u32,
            private: draw.below(4) == 0,
        });
        refused += compared.refused;
        scanned += compared.scanned;
        for name in compared.found {
            *found.entry(name).or_insert(0) += 1;
        }
        if hidden {
            fixture.put(&[(id, None)]);
        }
    }
    // The sequence reaches each outcome often enough to compare them.
    assert!(
        refused > 40 && scanned > 20,
        "{refused} refused, {scanned} scanned"
    );
    assert!(
        SEARCHES
            .iter()
            .all(|[name, ..]| found.get(name).is_some_and(|&n: &i32| n > 3)),
        "{found:?}"
    );
}

/// Both parts of a level mount both parts of the level below it, so each level doubles the
/// ways that lead to a part.
#[test]
fn a_plan_is_checked_once_for_all_places_that_mount_it() {
    const LEVELS: usize = 6;
    let part = |level: usize, name: &str| {
        let below = match level.checked_sub(1) {
            Some(n) => format!("<A{n} text={{s.text}}/><B{n} text={{s.text}}/>"),
            None => "<p>{s.text}</p>".into(),
        };
        format!(
            r#"const {name}{level} = pattern((s:PatternState<{{text:string}}>)=>({{
    [UI]:<div title="{name}">{below}</div>
}}));
"#
        )
    };
    let source = format!(
        r#"import {{pattern,UI,type PatternState}} from '@commonfabric/pattern-language';
{}
export default pattern((_s:PatternState<{{}}>)=>({{[UI]:<div><A{} text="a"/></div>}}));"#,
        (0..LEVELS)
            .flat_map(|level| ["A", "B"].map(|name| part(level, name)))
            .collect::<String>(),
        LEVELS - 1,
    );
    let compiled = compile(source, None);
    let root = PlanHash(compiled.plan_hash);
    let links = compiled.links.iter();
    let links = links.map(|link| (PlanHash(link.plan_hash), &link.plan_bytes));
    let stored: BTreeMap<_, _> = links.chain([(root, &compiled.plan_bytes)]).collect();

    let mut loaded = Vec::new();
    let checked = check_with_parts(root, |hash| {
        loaded.push(hash);
        let bytes = stored[&hash].clone();
        let plan = decode_executable(&bytes).unwrap();
        Ok((bytes, plan))
    });
    assert_eq!(checked.unwrap().verified().hash(), root);
    // The entry, one part of the first level, and two of each other level.
    assert_eq!(loaded.len(), 2 * LEVELS);
    assert_eq!(BTreeSet::from_iter(loaded).len(), 2 * LEVELS);
}

/// The next version of a pattern mounts another plan for its part.
#[test]
fn a_new_version_of_a_plan_has_its_new_part_checked() {
    let version = |text: &str, lock: Option<PlanLock>| {
        let source = r#"import {pattern,UI,type PatternState} from '@commonfabric/pattern-language';
const Part = pattern((s:PatternState<{text:string}>)=>({[UI]:<p>TEXT {s.text}</p>}));
export default pattern((_s:PatternState<{}>)=>({[UI]:<div><Part text="a"/></div>}));"#;
        compile(source.replace("TEXT", text), lock)
    };
    let first = version("First", None);
    let second = version("Second", Some(first.updated_lock.clone()));
    let [old, new] = [&first, &second].map(|version| PlanHash(version.plan_hash));
    assert_ne!(old, new);
    let mut store = Store::open_in_memory().unwrap();
    let install = |store: &mut Store, bytes: &[u8]| {
        store
            .install_plan(&decode_executable(bytes).unwrap())
            .unwrap();
    };
    let mut held = Checked::default();
    install(&mut store, &first.links[0].plan_bytes);
    install(&mut store, &first.plan_bytes);
    let checked = held.plan(&mut store, old).unwrap();
    assert_eq!(checked.verified().hash(), old);

    // The part of the first version does not stand in for the missing one.
    install(&mut store, &second.plan_bytes);
    assert!(held.plan(&mut store, new).is_err());
    install(&mut store, &second.links[0].plan_bytes);
    let checked = held.plan(&mut store, new).unwrap();
    assert_eq!(checked.verified().hash(), new);
}
