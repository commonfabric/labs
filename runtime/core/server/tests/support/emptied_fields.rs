//! A field whose type contains `undefined`, such as `Writable<number | undefined>`.
//! An earlier compiler kept `undefined` in the type of the stored field, and a row
//! without a value there was refused.

use super::{
    configured_references::OWN_KIND,
    instance_bindings::{accepted, instance, refusal_reason, save_with, text},
    part_lookups::{Tab, outcome, times, verb_reply},
    recompiled_plans::{ended, found, lineage, read_copy, saved},
    refused_plans::{App, Desk},
    wrapped_fields::wrap_fields,
    *,
};
use commonfabric_core_compiler::{PlanLock, VERSION, last_installed_fix};
use commonfabric_core_exec::space_instance::{Recompile, SpaceInstance};
use commonfabric_core_ir::plan::{ExecutablePlan, LineageId, PlanHash, TypeDef};
use commonfabric_core_server::source::other_compiler;
use commonfabric_core_store::history::HOST;
use commonfabric_core_verify::UNDECLARED;

const SHARED: &str = "x:Writable<number|undefined>";
/// A page that leaves its optional field alone.
const SPARE: &str = r#"import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {count:Default<number,0>;spare?:number};
const add = handler<void,State>((_,s)=>{ s.count = s.count+1; });
export const Page = pattern((s:PatternState<State>)=>({add:add(s), count:s.count, [UI]:<p>{s.count}</p>}));"#;
const PERSONAL: &str = "x:PerUser<Writable<number|undefined>>";

/// A page with `field`, which two verbs set to 5 and empty. It shows 77 for an
/// empty field. The number of presses is in the same row as a shared field.
fn page(field: &str) -> String {
    format!(
        r#"import {{handler,pattern,UI,type Default,type PatternState,type PerUser,type Writable}} from "@commonfabric/pattern-language";
type State = {{count:Default<number,0>;{field}}};
const add = handler<void,State>((_,s)=>{{ s.count = s.count+1; }});
const set = handler<void,State>((_,s)=>{{ s.x.set(5); }});
const clear = handler<void,State>((_,s)=>{{ s.x.set(undefined); }});
export const Page = pattern((s:PatternState<State>)=>({{
    add:add(s), set:set(s), clear:clear(s), count:s.count, shown:s.x.get() ?? 77,
    [UI]:<p>{{`holds ${{s.x.get() ?? 77}}`}}<button onClick={{add(s)}}>add</button>
        <button onClick={{set(s)}}>set</button><button onClick={{clear(s)}}>clear</button></p>
}}));
export default Page;"#
    )
}

fn wrap(plan: &mut ExecutablePlan) {
    assert_eq!(wrap_fields(plan, false, |_| true), 1);
}

fn number(value: u32) -> Value {
    Value::Number(f64::from(value).to_bits())
}

impl Desk {
    /// Runs `verb`. Returns whether it is committed.
    async fn runs(&mut self, app: &App, verb: &str) -> bool {
        let n = self.next();
        let reply = outcome(&mut self.owner, app.address, verb, n, vec![]).await;
        matches!(reply, Outcome::Committed { .. })
    }

    /// Checks what the page shows for the field.
    async fn shows(&mut self, app: &App, value: u32) {
        let view = app.lock.views.active["entry#Page.shown"];
        let read = rows(&mut self.owner, app.address, view, None).await;
        assert_value(&read, number(value));
    }

    /// Returns the bytes in the column of the field, for each of its rows.
    fn stored(&self, app: &App) -> Vec<Option<Vec<u8>>> {
        let mut places = app.lock.fields.iter();
        let (relation, names) = places
            .find(|(_, names)| names.active.contains_key("x"))
            .unwrap();
        let table = format!("r_{}_{relation:x}", app.lock.lineage);
        let query = format!("SELECT f_{} FROM {table}", names.active["x"]);
        let database = self.database();
        let mut query = database.prepare(&query).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Saves a second version of `app` with an older compiler.
    async fn save_older(&mut self, app: App, source: &str, version: &str) -> App {
        other_compiler::select(&app.lock.lineage, version, wrap);
        saved(self, app, source).await
    }

    /// Waits until the server has replaced the plan of `app`.
    async fn replaced(&self, app: &App) -> PlanHash {
        let lineage = lineage(app);
        let running = found(self, |space| {
            space
                .running(lineage)
                .filter(|running| running.actor == HOST)
        });
        running.await.plan_hash
    }
}

/// The field is empty at first. A press can set and empty it, and one that leaves
/// it alone runs in between.
#[tokio::test]
async fn a_field_that_can_hold_undefined_starts_empty_and_can_be_emptied() {
    for (name, field) in [("shared", SHARED), ("personal", PERSONAL)] {
        let (mut desk, root) = Desk::rooted(&page(field)).await;
        let app = desk.install(&page(field)).await;
        for app in [&root, &app] {
            desk.shows(app, 77).await;
            for (verb, shown) in [
                ("add", 77),
                ("set", 5),
                ("add", 5),
                ("clear", 77),
                ("add", 77),
                ("set", 5),
            ] {
                assert!(desk.runs(app, verb).await, "{name}: {verb}");
                desk.shows(app, shown).await;
            }
        }
        desk.server.stop().await;
    }
}

/// Both forms of the plan store a value as the same bytes and read what the other
/// one stored.
#[tokio::test]
async fn both_forms_of_a_field_store_the_same_values() {
    for (name, field) in [("shared", SHARED), ("personal", PERSONAL)] {
        let source = page(field);
        let (mut desk, root) = Desk::rooted(&source).await;
        for (then, value) in [("set", Some(5)), ("clear", None), ("add", None)] {
            let app = desk.install(&source).await;
            if then != "add" {
                assert!(desk.runs(&app, "set").await);
            }
            assert!(desk.runs(&app, then).await);
            let current = desk.stored(&app);

            // No compiler replaces a plan of the newest version.
            let second = source.replace("<p>", "<p>second");
            let app = desk.save_older(app, &second, &VERSION.to_string()).await;
            desk.shows(&app, value.unwrap_or(77)).await;
            assert!(desk.runs(&app, "add").await);
            assert_eq!(desk.stored(&app), current, "{name}, {then}");
            assert!(desk.runs(&app, "set").await);
            desk.shows(&app, 5).await;
            let set = desk.stored(&app);
            assert!(matches!(&set[..], [Some(_)]), "{set:?}");
            if value.is_some() {
                assert_eq!(set, current, "{name}");
            }
        }
        desk.works(&root, 0).await;
        desk.server.stop().await;
    }
}

/// The server replaces a plan of the older form once, and the value stays.
#[tokio::test]
async fn an_installed_page_gets_a_field_that_can_be_emptied() {
    for (name, field) in [("shared", SHARED), ("personal", PERSONAL)] {
        let source = page(field);
        let (mut desk, root) = Desk::rooted(&source).await;
        let app = desk.install(&source).await;
        assert!(desk.runs(&app, "set").await);
        let set = desk.stored(&app);
        let second = source.replace("<p>", "<p>second");
        let older = last_installed_fix().to_string();
        let app = desk.save_older(app, &second, &older).await;
        desk.shows(&app, 5).await;
        let plan = desk.replaced(&app).await;
        assert_ne!(plan, app.plan);
        assert_eq!(desk.stored(&app), set, "{name}");
        desk.shows(&app, 5).await;
        assert!(desk.runs(&app, "clear").await);
        desk.shows(&app, 77).await;
        desk = desk.restart().await;
        for (verb, shown) in [("add", 77), ("set", 5), ("clear", 77)] {
            assert!(desk.runs(&app, verb).await, "{name}: {verb}");
            desk.shows(&app, shown).await;
        }
        let lineage = lineage(&app);
        let (running, last) = read_copy(&desk, |space| tries(space, lineage));
        // The next server has not started another try.
        assert_eq!((running, last), (plan, None));
        desk.works(&root, 0).await;
        desk.server.stop().await;
    }
}

/// A page whose plan the space cannot replace works as before, and the server tries
/// once.
#[tokio::test]
async fn a_page_that_keeps_the_older_form_works_as_before() {
    let source = page(SHARED);
    let (mut desk, root) = Desk::rooted(&source).await;
    let app = desk.install(&source).await;
    assert!(desk.runs(&app, "set").await);
    let second = source.replace("<p>", "<p>second");
    // The plan comes from a compiler of this version until the next server.
    let app = desk.save_older(app, &second, &VERSION.to_string()).await;
    let plan = app.plan;
    UNDECLARED.lock().unwrap().insert(plan);
    let older = last_installed_fix().to_string();
    desk = desk
        .restart_after(|dir| {
            let path = sharded_path(&dir.join("directory/data"), root.address.0);
            let database = rusqlite::Connection::open(path.join("space.sqlite")).unwrap();
            let change = "UPDATE plans SET compiler_version = ?2 WHERE hash = ?1";
            let changed = database.execute(change, rusqlite::params![plan.0, older]);
            assert_eq!(changed.unwrap(), 1);
        })
        .await;
    for _ in 0..3 {
        for (button, runs, shown) in [("add", true, 5), ("clear", false, 5), ("set", true, 5)] {
            let (mut tab, page) = Tab::open(&desk.server, "the page", app.address, &app.lock).await;
            assert_eq!(times(&page, &format!("holds {shown}")), 1);
            let n = desk.next();
            let reply = tab
                .press(&mut desk.owner, app.address, &app.lock, button, n)
                .await;
            let committed = matches!(reply, Outcome::Committed { .. });
            assert_eq!(committed, runs, "{button}: {reply:?}");
        }
        let last = ended(&desk, &app).await;
        let reason = last.refused.as_ref().unwrap();
        assert!(reason.contains("cannot be compared"), "{last:?}");
        assert_eq!((last.plan, last.starts), (plan, 1));
        desk = desk.restart().await;
    }
    UNDECLARED.lock().unwrap().remove(&plan);
    desk.works(&root, 0).await;
    desk.server.stop().await;
}

/// The same for a field that holds a pattern which the page cannot resolve.
#[tokio::test]
async fn a_page_of_the_older_form_keeps_a_pattern_that_it_cannot_show() {
    let (mut desk, _) = Desk::rooted(&page(SHARED)).await;
    let source = OWN_KIND.replace("keep:keep(s),", "keep:keep(s), add:add(s), count:s.mine,");
    let app = desk.install(&source).await;
    for verb in ["fill", "keep"] {
        assert!(desk.runs(&app, verb).await, "{verb}");
    }
    let second = source.replace("added", "more");
    let app = desk.save_older(app, &second, &VERSION.to_string()).await;
    let (mut tab, page) = Tab::open(&desk.server, "the page", app.address, &app.lock).await;
    assert_eq!((times(&page, "0 more"), times(&page, "withheld")), (1, 1));
    for (button, runs) in [
        ("add", true),
        ("read", false),
        ("copy", false),
        ("maybe", true),
    ] {
        let n = desk.next();
        let reply = tab
            .press(&mut desk.owner, app.address, &app.lock, button, n)
            .await;
        let committed = matches!(reply, Outcome::Committed { .. });
        assert_eq!(committed, runs, "{button}: {reply:?}");
    }
    let (_, page) = Tab::open(&desk.server, "the page", app.address, &app.lock).await;
    assert_eq!((times(&page, "2 more"), times(&page, "withheld")), (1, 1));
    desk.server.stop().await;
}

/// Makes the one optional field required, which no compiler does. The
/// input keeps a type that needs no value, so nothing else refuses the plan.
fn require_field(plan: &mut ExecutablePlan) {
    let mut changed = vec![];
    for relation in plan.relations.values_mut() {
        for (&id, field) in relation.fields.iter_mut() {
            if field.ty.optional {
                field.ty.optional = false;
                changed.push((relation.row_type, id));
            }
        }
    }
    let [(row, id)] = changed[..] else {
        panic!("{changed:?}")
    };
    let TypeDef::Row { fields } = &mut plan.types[row.0 as usize] else {
        panic!("{row:?}")
    };
    fields.get_mut(&id).unwrap().optional = false;
}

/// A space without a page. Its root will have the lineage of `root`, which no other
/// test may use, because an edit of the compiler applies to a lineage.
async fn desk_for(root: u8) -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut space = genesis(1, 1, 7);
    space.genesis.root = Some(LineageId([root; 32]));
    space.genesis.sign(&key(1)).unwrap();
    let space = (id(1), create(&mut owner, &space).await);
    let events = 20;
    Desk {
        dir,
        server,
        owner,
        space,
        events,
    }
}

impl Desk {
    /// Saves the first version of a pattern, compiled with [`require_field`].
    async fn strict(&mut self, lineage: u8, source: &str) -> PlanLock {
        let lineage = hex::encode([lineage; 32]);
        other_compiler::select(&lineage, &VERSION.to_string(), require_field);
        let lock = PlanLock::new(lineage.clone()).unwrap();
        let n = self.next();
        let lock = save_with(&mut self.owner, self.space, source, n, lock).await;
        other_compiler::clear(&lineage);
        lock
    }

    /// Asks for the root with values for some of its inputs.
    async fn make_root(&mut self, lock: &PlanLock, inputs: &[(&str, Value)]) -> FrameMessage {
        let input = |name| lock.exports.active[&format!("input:entry#Page.{name}")];
        let given = inputs.iter().map(|(name, v)| (input(name), v.clone()));
        let mut args = std::collections::BTreeMap::from([
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(given.collect())),
            (3, Value::Bool(true)),
        ]);
        if !inputs.is_empty() {
            // `cf home setup` sends this with the inputs of the root.
            args.insert(4, Value::Bytes(b"[]".to_vec()));
        }
        let args = arguments(&args).unwrap();
        let make = event(
            self.space,
            self.next(),
            SpaceVerbId::Instantiate,
            args,
            None,
        );
        invoke(&mut self.owner, make).await
    }

    async fn made(&mut self, reply: FrameMessage, lock: PlanLock) -> App {
        let Value::Bytes(made) = result(&reply) else {
            panic!("{reply:?}")
        };
        let address = (self.space.0, made.as_slice().try_into().unwrap());
        App::new(&mut self.owner, address, lock).await
    }

    /// Saves the next version of the pattern that `lock` belongs to.
    async fn save_next(&mut self, lock: &PlanLock, source: &str) -> PlanLock {
        let save = SourceMessage::SavePattern {
            request_id: 4,
            space: self.space.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.into())].into(),
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
        };
        let condition = options(self.next(), Condition::ExpectedRevision(1));
        accepted(save_message(&mut self.owner, save, condition).await.0)
    }
}

/// A plan can need a value that its first row does not have. That refuses the
/// creation of the root, which can then be made from the next version.
#[tokio::test]
async fn a_root_whose_first_row_does_not_fit_is_refused() {
    first_row_does_not_fit(0x5e, SPARE, &[]).await;
}

/// The same where the person who makes the root gives another field its value.
#[tokio::test]
async fn a_root_with_an_input_whose_first_row_does_not_fit_is_refused() {
    let titled = SPARE.replace("{count:", "{title:string;count:");
    first_row_does_not_fit(0x5d, &titled, &[("title", text("first"))]).await;
}

async fn first_row_does_not_fit(root: u8, source: &str, inputs: &[(&str, Value)]) {
    let mut desk = desk_for(root).await;
    let works = desk.install(SPARE).await;
    let strict = desk.strict(root, source).await;
    for n in 0..2 {
        let reply = desk.make_root(&strict, inputs).await;
        let reason = refusal_reason(&reply).class();
        assert_eq!(reason, ReasonClass::Unsupported(Unsupported::Tables));
        desk.works(&works, n).await;
    }
    let next = desk
        .save_next(&strict, &source.replace("<p>", "<p>next"))
        .await;
    let reply = desk.make_root(&next, inputs).await;
    let root = desk.made(reply, next).await;
    desk.works(&root, 0).await;
    desk.server.stop().await;
}

/// A page that opens makes a person's own row in memory. The first press stores it,
/// so that press is refused.
#[tokio::test]
async fn a_press_is_refused_if_the_persons_own_row_does_not_fit() {
    let own = SPARE
        .replace("type Default,", "type Default,type PerUser,")
        .replace(
            "count:Default<number,0>",
            "count:PerUser<Default<number,0>>",
        )
        .replace("spare?:number", "spare?:PerUser<number>");
    let mut desk = desk_for(0x5c).await;
    let works = desk.install(SPARE).await;
    let lock = desk.strict(0x5c, &own).await;
    let reply = desk.make_root(&lock, &[]).await;
    let root = desk.made(reply, lock).await;
    let lock = desk.strict(0x5b, &own).await;
    let n = desk.next();
    let address = instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
    let other = App::new(&mut desk.owner, address, lock).await;

    for count in 0..2 {
        for app in [&root, &other] {
            let (_, page) = desk.page(app).await;
            assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
            let n = desk.next();
            let reply = verb_reply(&mut desk.owner, app.address, "add", n, vec![]).await;
            let reason = refusal_reason(&reply).class();
            assert_eq!(reason, ReasonClass::Unsupported(Unsupported::Tables));
        }
        desk.works(&works, count).await;
        desk = desk.restart().await;
    }
    desk.server.stop().await;
}

/// A later version of a root can be the first one that stores an unfit row. The
/// page of that root is refused when it opens.
#[tokio::test]
async fn a_later_version_whose_first_row_does_not_fit_is_refused() {
    let plain = r#"import {handler,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
const add = handler<void,{}>((_,s)=>{});
export const Page = pattern((s:PatternState<{}>)=>({add:add(s), count:0, [UI]:<p>plain</p>}));"#;
    let mut desk = desk_for(0x5a).await;
    let works = desk.install(SPARE).await;
    let lock = PlanLock::new(hex::encode([0x5a; 32])).unwrap();
    let n = desk.next();
    let lock = save_with(&mut desk.owner, desk.space, plain, n, lock).await;
    let reply = desk.make_root(&lock, &[]).await;
    let root = desk.made(reply, lock).await;
    other_compiler::select(&root.lock.lineage, &VERSION.to_string(), require_field);
    let lock = desk.save_next(&root.lock, SPARE).await;
    other_compiler::clear(&lock.lineage);
    let root = App { lock, ..root };
    desk = desk.restart().await;
    for n in 0..2 {
        let (_, page) = desk.page(&root).await;
        assert!(matches!(page, ServerMessage::Refusal(_)), "{page:?}");
        assert!(!desk.runs(&root, "add").await);
        desk.works(&works, n).await;
        desk = desk.restart().await;
    }
    desk.server.stop().await;
}

/// Returns the running plan and the last try to compile it again.
fn tries(space: &SpaceInstance, lineage: LineageId) -> (PlanHash, Option<Recompile>) {
    let running = space.running(lineage).unwrap();
    (running.plan_hash, space.recompile(lineage).unwrap())
}
