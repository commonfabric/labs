//! Participant operations on verified plans. Test setup supplies only creation inputs.

use super::*;
use commonfabric_core_exec::{
    Datum, Reference, RowKey, Value,
    client::BrowserSession,
    runtime::{Change, Run},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    HostResult,
    exec_core::composition::{Declaration, Frame, State},
};
use commonfabric_core_store::instances::mint_instance;

struct Program {
    bundle: Bundle,
    plan: InstalledPlan,
}

impl Program {
    fn load(store: &mut Store, entry: &str) -> Self {
        let bundle = install(store, &format!("{entry}.tsx"));
        let plan = restore(store, &bundle);
        Self { bundle, plan }
    }
    fn decl(&self) -> Declaration<'_> {
        Declaration {
            plan: self.plan.verified(),
            name: &self.bundle.name,
            lock: &self.bundle.lock,
        }
    }
}

struct Space {
    identity: SpaceIdentity,
    labels: LabelDictionary,
    ingress: u64,
}

fn principal(s: &str) -> Value {
    Value::Principal(s.into())
}
fn text(s: &str) -> Value {
    Value::Text(s.into())
}
fn handle(id: Id) -> Value {
    Value::Reference(Reference::Handle(id))
}
fn number(n: f64) -> Value {
    Value::Number(Number::new(n))
}
fn row(key: &RowKey) -> Value {
    Value::Reference(Reference::Row(key.clone()))
}

/// The number and the name of a pattern reference that `sender` made.
fn named(
    sender: &Declaration,
    site: SubPlanUseId,
) -> Option<(SubPlanUseId, (LineageId, PlanHash))> {
    let SubPlanTarget::Plan { hash } = sender.plan.sub_plans.get(&site)?.target else {
        return None;
    };
    Some((site, (sender.plan.header.lineage, hash)))
}

fn record_instance(name: &str, id: Id) {
    println!(
        "{}",
        json!({"stage":"create","name":name,"instance":hex(id.as_bytes())})
    );
}

fn created(run: &Run) -> RowKey {
    run.changes
        .iter()
        .find_map(|s| {
            if let Change::Create(key, _) = &s.change {
                Some(key.clone())
            } else {
                None
            }
        })
        .unwrap()
}

impl Space {
    fn new(store: &Store) -> Self {
        Self {
            identity: store.space_identity().unwrap(),
            labels: LabelDictionary::new(),
            ingress: 0,
        }
    }
    fn datum(&self, v: Value) -> Datum {
        Datum::new(v, self.labels.public())
    }
    fn record(&self, values: Vec<Value>) -> Value {
        Value::Record(
            values
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i as u32, self.datum(v)))
                .collect(),
        )
    }
    fn roster(&self, names: &[&str]) -> Value {
        Value::Array(names.iter().map(|s| self.datum(principal(s))).collect())
    }
    fn create(&mut self, decl: &Declaration, inputs: Vec<(&str, Value)>) -> State {
        self.ingress += 1;
        let id = mint_instance(&self.identity, self.ingress, SiteId(decl.plan.hash().0), 0);
        record_instance(decl.name, id);
        State::new(
            decl,
            id,
            inputs
                .into_iter()
                .map(|(k, v)| (decl.input(k).unwrap(), self.datum(v)))
                .collect(),
            &self.labels,
        )
        .unwrap()
    }
    fn read(&mut self, d: &Declaration, s: &State, actor: &str) -> Frame {
        let actor = BrowserSession {
            principal: actor.split('/').next().unwrap().into(),
            id: actor.as_bytes().to_vec(),
        };
        s.snapshot(
            d,
            &actor,
            1_700_000_000 + self.ingress,
            Default::default(),
            &mut self.labels,
        )
        .unwrap()
    }
    fn send(
        &mut self,
        d: &Declaration,
        s: &mut State,
        actor: &str,
        name: &str,
        args: Vec<Value>,
    ) -> HostResult<Run> {
        let f = self.read(d, s, actor);
        let event = self.datum(self.record(args));
        self.ingress += 1;
        let run = f.run(
            d,
            &self.identity,
            &mut self.labels,
            d.handler(name)?,
            event,
            self.ingress,
        )?;
        s.commit(d, f, &run)?;
        Ok(run)
    }
    fn output(&mut self, d: &Declaration, s: &State, actor: &str, name: &str) -> HostResult<Value> {
        let frame = self.read(d, s, actor);
        let view = d.output(name)?;
        let output = frame.read_view(
            d,
            &self.identity,
            &mut self.labels,
            view,
            &mut Default::default(),
        )?;
        let [result] = output.rows.as_slice() else {
            return Err("Expected one output".into());
        };
        let Value::Record(fields) = &*result.record.value else {
            return Err("Expected output record".into());
        };
        let field = d.plan.interface.outputs[&view]
            .fields
            .values()
            .next()
            .unwrap()
            .field;
        Ok((*fields[&field.0].value).clone())
    }
}

fn participant_events() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let participants = space.roster(&["Ada", "Bea", "Cy"]);
    let mut lunch = space.create(
        &d,
        vec![
            ("participants", participants.clone()),
            ("installers", space.roster(&["Ada"])),
        ],
    );
    let garden = space.create(
        &d,
        vec![
            ("participants", space.roster(&["Ada", "Bea", "Cy", "Dan"])),
            ("installers", space.roster(&["Bea"])),
        ],
    );
    assert_ne!(garden.id, lunch.id);
    let t = Program::load(&mut store, "text");
    let body = space.create(
        &t.decl(),
        vec![
            ("summary", text("Lunch on Friday")),
            ("activity", number(42.)),
            ("participants", participants.clone()),
        ],
    );
    let first = created(
        &space
            .send(&d, &mut lunch, "Bea", "post", vec![handle(body.id)])
            .unwrap(),
    );
    assert_eq!(
        space.output(&t.decl(), &body, "Cy", "summary").unwrap(),
        text("Lunch on Friday")
    );
    let withheld = Value::Reason(UnavailableReason::Refused);
    let shown = space.output(&t.decl(), &body, "Dan", "summary");
    assert_eq!(shown.unwrap(), withheld);
    let task = Program::load(&mut store, "task");
    let make = |s: &mut Space, title: &str| {
        s.create(
            &task.decl(),
            vec![
                ("participants", participants.clone()),
                ("assignee", principal("Ada")),
                ("title", text(title)),
                ("note", text("private")),
                ("activity", number(42.)),
            ],
        )
    };
    let mut book = make(&mut space, "Book a table");
    let second = created(
        &space
            .send(&d, &mut lunch, "Ada", "post", vec![handle(book.id)])
            .unwrap(),
    );
    space
        .send(&task.decl(), &mut book, "Cy", "finish", vec![])
        .unwrap();
    let napkins = make(&mut space, "Bring napkins");
    space
        .send(&d, &mut lunch, "Ada", "post", vec![handle(napkins.id)])
        .unwrap();
    assert_eq!(
        space.output(&task.decl(), &book, "Bea", "done").unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        space.output(&task.decl(), &napkins, "Bea", "done").unwrap(),
        Value::Bool(false)
    );
    space
        .send(&d, &mut lunch, "Bea", "expand", vec![row(&first)])
        .unwrap();
    space
        .send(&d, &mut lunch, "Bea/2", "expand", vec![row(&second)])
        .unwrap();
    space
        .send(&d, &mut lunch, "Bea", "hide", vec![row(&first)])
        .unwrap();
    let field = d.field(first.relation, "expanded").unwrap();
    let hidden = d.field(first.relation, "hidden").unwrap();
    for (actor, a, b, h) in [
        ("Bea", true, false, true),
        ("Bea/2", false, true, true),
        ("Cy", false, false, false),
    ] {
        let f = space.read(&d, &lunch, actor);
        for (key, column, expected) in
            [(&first, field, a), (&second, field, b), (&first, hidden, h)]
        {
            assert_eq!(
                *f.world.rows[key].fields[&column].value,
                Value::Bool(expected)
            );
        }
    }
    lunch.disconnect(&BrowserSession {
        id: b"Bea".to_vec(),
        principal: "Bea".into(),
    });
    let reconnected = space.read(&d, &lunch, "Bea");
    assert_eq!(
        *reconnected.world.rows[&first].fields[&field].value,
        Value::Bool(false)
    );
    assert_eq!(
        *reconnected.world.rows[&first].fields[&hidden].value,
        Value::Bool(true)
    );
    let second_session = space.read(&d, &lunch, "Bea/2");
    assert_eq!(
        *second_session.world.rows[&second].fields[&field].value,
        Value::Bool(true)
    );
}

fn linked(store: &Store, p: &Program) -> InstalledPlan {
    let [hash] = p.bundle.imports.as_slice() else {
        panic!("Expected one import")
    };
    InstalledPlan::install(&release_bytes(store, *hash).unwrap().unwrap(), *hash).unwrap()
}

#[test]
fn one_choice_without_ballots_has_no_runner_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    for name in ["poll", "restricted-poll"] {
        let program = Program::load(&mut store, name);
        let poll = program.decl();
        let choices = poll.relation("choices").unwrap();
        let label = poll.field(choices, "name").unwrap();
        let state = space
            .create(
                &poll,
                vec![
                    ("readers", space.roster(&["Ada"])),
                    ("voters", space.roster(&["Ada"])),
                    ("activity", number(42.)),
                ],
            )
            .with_collection(
                &poll,
                choices,
                vec![[(label, space.datum(text("Soup")))].into()],
                &space.identity,
                &space.labels,
            )
            .unwrap();
        assert_eq!(
            space.output(&poll, &state, "Ada", "summary").unwrap(),
            text("Soup: 0")
        );
    }
}

fn planner_posts_one_poll_twice() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let participants = space.roster(&["Ada", "Bea", "Cy"]);
    let mut lunch = space.create(
        &d,
        vec![
            ("participants", participants.clone()),
            ("installers", space.roster(&["Ada"])),
        ],
    );
    let planner = Program::load(&mut store, "planner");
    let p = planner.decl();
    let linked = linked(&store, &planner);
    let poll = Declaration {
        plan: linked.verified(),
        name: &planner.bundle.linked_names[0],
        lock: p.lock,
    };
    let choices = p.relation("choices").unwrap();
    let name = p.field(choices, "name").unwrap();
    let mut parent = space
        .create(
            &p,
            vec![
                ("chat", handle(lunch.id)),
                ("readers", participants),
                ("voters", space.roster(&["Ada", "Bea"])),
            ],
        )
        .with_collection(
            &p,
            choices,
            ["Soup", "Salad"]
                .map(|v| [(name, space.datum(text(v)))].into())
                .into(),
            &space.identity,
            &space.labels,
        )
        .unwrap();
    let mut ids = BTreeSet::new();
    for personal in [false, true] {
        let run = space
            .send(
                &p,
                &mut parent,
                "Ada",
                "create",
                vec![Value::Bool(personal)],
            )
            .unwrap();
        let key = created(&run);
        let creation = run
            .changes
            .iter()
            .find(|s| matches!(s.change, Change::CreateInstance { .. }))
            .unwrap();
        let mut body = parent
            .instantiate(&p, &poll, creation, &space.identity, &space.labels)
            .unwrap();
        record_instance(poll.name, body.id);
        assert!(ids.insert(body.id));
        let f = space.read(&poll, &body, "Ada");
        let mut keys = f
            .world
            .row_order
            .keys()
            .filter(|k| k.relation == choices)
            .cloned()
            .collect::<Vec<_>>();
        keys.sort_by_key(|k| f.world.row_order[k].0);
        space
            .send(&poll, &mut body, "Ada", "vote", vec![row(&keys[0])])
            .unwrap();
        let mut occurrences = BTreeSet::new();
        for _ in 0..if personal { 1 } else { 2 } {
            let posted = space
                .send(&p, &mut parent, "Ada", "post", vec![row(&key)])
                .unwrap();
            let mut f = space.read(&d, &lunch, "Ada");
            let (handler, event) = f
                .receive(
                    &p,
                    &d,
                    &posted.changes[0],
                    &mut space.labels,
                    |site, _, _| named(&p, site),
                )
                .unwrap();
            let append = f
                .run(
                    &d,
                    &space.identity,
                    &mut space.labels,
                    handler,
                    event,
                    space.ingress,
                )
                .unwrap();
            let occurrence = created(&append);
            println!(
                "{}",
                json!({"stage":"planner_post","occurrence":hex(occurrence.id.as_bytes()),"body":hex(body.id.as_bytes()),"personal":personal})
            );
            assert!(occurrences.insert(occurrence));
            lunch.commit(&d, f, &append).unwrap();
        }
        let f = space.read(&d, &lunch, "Cy");
        for key in &occurrences {
            let fields = &f.world.rows[key].fields;
            assert_eq!(
                *fields[&d.field(key.relation, "body").unwrap()].value,
                handle(body.id)
            );
            assert_eq!(
                *fields[&d.field(key.relation, "poster").unwrap()].value,
                principal("Ada")
            );
        }
        assert!(
            space
                .send(&poll, &mut body, "Cy", "vote", vec![row(&keys[1])])
                .is_err()
        );
        if personal {
            assert!(space.output(&poll, &body, "Cy", "summary").is_err());
        } else {
            let plain = Program::load(&mut store, "text");
            let friday = space.create(
                &plain.decl(),
                vec![
                    ("summary", text("Lunch on Friday")),
                    ("activity", number(42.)),
                    ("participants", space.roster(&["Ada", "Bea", "Cy"])),
                ],
            );
            let message = created(
                &space
                    .send(&d, &mut lunch, "Bea", "post", vec![handle(friday.id)])
                    .unwrap(),
            );
            assert!(!occurrences.contains(&message));
            let visible = space.read(&d, &lunch, "Bea");
            assert_eq!(
                visible
                    .world
                    .rows
                    .keys()
                    .filter(|k| k.relation == message.relation)
                    .count(),
                3
            );
            let summary = |space: &mut Space, poll_state: &State, key: &RowKey| {
                let id =
                    &visible.world.rows[key].fields[&d.field(key.relation, "body").unwrap()].value;
                if **id == handle(friday.id) {
                    space
                        .output(&plain.decl(), &friday, "Bea", "summary")
                        .unwrap()
                } else {
                    assert_eq!(**id, handle(poll_state.id));
                    space.output(&poll, poll_state, "Bea", "summary").unwrap()
                }
            };
            assert_eq!(
                summary(&mut space, &body, &message),
                text("Lunch on Friday")
            );
            for posted in &occurrences {
                assert_eq!(
                    summary(&mut space, &body, posted),
                    text("Soup leads, 1 to 0")
                );
            }
            assert_eq!(
                space.output(&poll, &body, "Cy", "summary").unwrap(),
                text("Soup leads, 1 to 0")
            );
            space
                .send(&poll, &mut body, "Bea", "vote", vec![row(&keys[1])])
                .unwrap();
            assert_eq!(
                space.output(&poll, &body, "Ada", "summary").unwrap(),
                text("Tied at 1")
            );
            for posted in &occurrences {
                assert_eq!(summary(&mut space, &body, posted), text("Tied at 1"));
            }
        }
    }
}

fn shared_and_private_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    let note = Program::load(&mut store, "note");
    let d = note.decl();
    let quote = Program::load(&mut store, "quote");
    let q = quote.decl();
    let (&template, holes) = d.plan.interface.region_editors.first_key_value().unwrap();
    let (&hole, &input) = holes.first_key_value().unwrap();
    for (private, personal) in [(false, false), (true, false), (true, true)] {
        let readers = if personal {
            space.roster(&["Bea"])
        } else if private {
            space.roster(&["Ada", "Bea"])
        } else {
            space.roster(&["Ada", "Bea", "Cy"])
        };
        let head = if private {
            "Gift for Cy"
        } else {
            "Picnic on Sunday"
        };
        let initial = format!("{head}\nbring a blanket\nbring plates");
        let mut state = space.create(&d, vec![("readers", readers), ("text", text(&initial))]);
        let publish = mint_instance(&space.identity, space.ingress, SiteId(q.plan.hash().0), 23);
        let quotation = space.create(
            &q,
            vec![("message", handle(state.id)), ("publish", handle(publish))],
        );
        let author = if personal { "Bea" } else { "Ada" };
        let edit = |space: &mut Space,
                    state: &mut State,
                    actor: &str,
                    base: u64,
                    from: usize,
                    to: usize,
                    insert: &str| {
            let frame = space.read(&d, state, actor);
            let version = state
                .edit(
                    &d,
                    frame,
                    &space.identity,
                    &mut space.labels,
                    (template, hole),
                    (
                        base,
                        vec![commonfabric_core_ir::collaborative::Change {
                            from: from as u32,
                            to: to as u32,
                            insert: insert.encode_utf16().collect(),
                        }],
                    ),
                )
                .unwrap();
            println!(
                "{}",
                json!({"stage":"edit","instance":hex(state.id.as_bytes()),"actor":actor,"base":base,"version":version,"insert_utf16_bytes":insert.encode_utf16().count()*2,"store_rows":null,"store_bytes":null})
            );
            version
        };
        let end = head.len();
        assert_eq!(
            edit(&mut space, &mut state, author, 0, end, end, " noon"),
            1
        );
        assert_eq!(
            edit(&mut space, &mut state, "Bea", 0, end, end, " sharp"),
            2
        );
        assert_eq!(
            space.output(&d, &state, "Bea", "summary").unwrap(),
            text(&format!("{head} noon sharp"))
        );
        assert_eq!(
            space.output(&d, &state, author, "activity").unwrap(),
            number(2.)
        );
        for viewer in ["Bea", "Cy"] {
            let source = space.read(&d, &state, viewer);
            let mut consumer = space.read(&q, &quotation, viewer);
            let version = consumer.borrow_text(&q, "message", &d, &source, &mut space.labels);
            if private && viewer == "Cy" {
                assert!(version.is_err());
                assert!(consumer.world.member_text.is_empty());
                assert!(consumer.world.borrowed_text.is_empty());
            } else {
                assert_eq!(version.unwrap(), 2);
                let link = consumer.world.member_text.values().next().unwrap();
                assert!(matches!(
                    *link.value,
                    Value::Reference(Reference::Field {
                        writable: false,
                        ..
                    })
                ));
            }
        }
        let start = end + 12;
        let select = |space: &mut Space, state: &mut State, pending| {
            let detail = space.record(vec![
                number(start as f64),
                Value::Bool(pending),
                number((start + 15) as f64),
                number(2.),
            ]);
            space
                .send(&d, state, "Bea", "select", vec![detail])
                .unwrap();
        };
        select(&mut space, &mut state, true);
        let draft = space.record(vec![text("I have two")]);
        space
            .send(&d, &mut state, "Bea", "edit", vec![draft])
            .unwrap();
        assert!(
            space
                .send(&d, &mut state, "Bea", "comment", vec![])
                .is_err()
        );
        edit(&mut space, &mut state, author, 2, 0, 0, "!");
        select(&mut space, &mut state, false);
        let check_draft = |space: &mut Space, state: &State, actor: &str, expected: &str| {
            let frame = space.read(&d, state, actor);
            let field = |name| {
                let (key, column) = &frame.world.inputs[&d.input(name).unwrap()];
                &*frame.world.rows[key].fields[column].value
            };
            assert_eq!(*field("draft"), text(expected));
            assert_eq!(*field("selection") == Value::Undefined, expected.is_empty());
        };
        check_draft(&mut space, &state, "Bea", "I have two");
        for actor in ["Bea/2", "Ada"] {
            check_draft(&mut space, &state, actor, "");
            assert!(
                space
                    .send(&d, &mut state, actor, "comment", vec![])
                    .is_err()
            );
        }
        let submitted = space.send(&d, &mut state, "Bea", "comment", vec![]);
        let f = space.read(&d, &state, "Cy");
        assert_eq!(
            f.world
                .may_receive_presence(&mut space.labels, f.session.clearance(), input),
            !private
        );
        let activity = space.output(&d, &state, "Cy", "activity").unwrap();
        let withheld = Value::Reason(UnavailableReason::Refused);
        assert_eq!(activity == withheld, private);
        let comment = created(&submitted.unwrap());
        check_draft(&mut space, &state, "Bea", "");
        let range = d.field(comment.relation, "range").unwrap();
        let highlight = |space: &mut Space, state: &State, actor: &str| {
            let f = space.read(&d, state, actor);
            let Value::Record(offsets) = &*f.world.rows[&comment].fields[&range].value else {
                panic!()
            };
            let offset = |i| {
                let Value::Number(n) = *offsets[&i].value else {
                    panic!()
                };
                f64::from_bits(n.bits()) as usize
            };
            let (key, col) = &f.world.inputs[&input];
            let Value::Text(v) = &*f.world.rows[key].fields[col].value else {
                panic!()
            };
            (
                offset(0),
                String::from_utf16(&v.to_utf16()[offset(0)..offset(1)]).unwrap(),
            )
        };
        assert_eq!(
            highlight(&mut space, &state, author),
            (start + 1, "bring a blanket".into())
        );
        let at = start + 2;
        for (base, from, to, insert, expected) in [
            (3, start, start, "!", "bring a blanket"),
            (4, at, at, "please ", "please bring a blanket"),
            (
                5,
                at + 13,
                at + 13,
                "along ",
                "please bring along a blanket",
            ),
            (6, at + 28, at + 28, "!", "please bring along a blanket"),
            (7, at + 19, at + 28, "", "please bring along "),
            (8, at, at + 19, "", ""),
        ] {
            assert_eq!(
                edit(&mut space, &mut state, author, base, from, to, insert),
                base + 1
            );
            for viewer in [author, "Bea"] {
                assert_eq!(highlight(&mut space, &state, viewer), (at, expected.into()));
            }
        }
        space
            .send(
                &d,
                &mut state,
                if private { author } else { "Cy" },
                "stamp",
                vec![],
            )
            .unwrap();
        assert_eq!(
            space.output(&d, &state, author, "summary").unwrap(),
            text("2023-11-14")
        );
        assert_eq!(
            highlight(&mut space, &state, "Bea"),
            (at + 11, String::new())
        );
    }
}

fn installer_binds_before_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let participants = space.roster(&["Ada", "Bea", "Cy"]);
    let mut lunch = space.create(
        &d,
        vec![
            ("participants", participants.clone()),
            ("installers", space.roster(&["Ada"])),
        ],
    );
    let installer = Program::load(&mut store, "installer");
    let p = installer.decl();
    let team = mint_instance(&space.identity, 0, SiteId(p.plan.hash().0), 0);
    let mut bindings = vec![
        (p.input("team").unwrap(), space.datum(handle(team))),
        (p.input("chat").unwrap(), space.datum(handle(lunch.id))),
    ];
    for (field, v) in [
        ("members", space.roster(&["Bea", "Cy"])),
        ("name", text("Helpers")),
    ] {
        bindings.push((
            InputId(p.lock.exports.active[&format!("member:{}.team.{field}", p.name)]),
            space.datum(v),
        ));
    }
    let id = mint_instance(&space.identity, 1, SiteId(p.plan.hash().0), 0);
    record_instance("Team fixture", team);
    record_instance(p.name, id);
    let mut source = State::new(&p, id, bindings.into_iter().collect(), &space.labels).unwrap();
    let mut entry = None;
    for actor in ["Cy", "Ada", "Ada"] {
        let sent = space
            .send(&p, &mut source, actor, "install", vec![])
            .unwrap();
        let mut f = space.read(&d, &lunch, actor);
        let (handler, event) = f
            .receive(&p, &d, &sent.changes[0], &mut space.labels, |site, _, _| {
                named(&p, site)
            })
            .unwrap();
        let result = f.run(
            &d,
            &space.identity,
            &mut space.labels,
            handler,
            event,
            space.ingress,
        );
        if actor == "Cy" {
            assert!(result.is_err());
            continue;
        }
        let run = result.unwrap();
        if entry.is_some() {
            assert!(run.changes.is_empty());
        } else {
            entry = Some(created(&run));
        }
        lunch.commit(&d, f, &run).unwrap();
    }
    let entry = entry.unwrap();
    let t = Program::load(&mut store, "text");
    let body = space.create(
        &t.decl(),
        vec![
            ("summary", text("Lunch on Friday")),
            ("activity", number(42.)),
            ("participants", participants),
        ],
    );
    let message = created(
        &space
            .send(&d, &mut lunch, "Bea", "post", vec![handle(body.id)])
            .unwrap(),
    );
    let run = space
        .send(
            &d,
            &mut lunch,
            "Ada",
            "open",
            vec![row(&entry), row(&message)],
        )
        .unwrap();
    let creation = run
        .changes
        .iter()
        .find(|s| matches!(s.change, Change::CreateInstance { .. }))
        .unwrap();
    assert_eq!(creation.bound_verbs.len(), 1);
    let provider = linked(&store, &installer);
    let offer = Declaration {
        plan: provider.verified(),
        name: &installer.bundle.linked_names[0],
        lock: p.lock,
    };
    use commonfabric_core_store::{
        instances::{Instance, Source},
        labels::LabelStore,
    };
    store.prepare_instances().unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut children = vec![];
    let registrations = [
        Instance {
            id: lunch.id,
            plan: d.plan.hash(),
            lineage: d.plan.header.lineage,
            owner: None,
        },
        Instance {
            id: body.id,
            plan: t.plan.verified().hash(),
            lineage: t.plan.verified().header.lineage,
            owner: None,
        },
        // The survey supplies a roster interface but no Team plan. This fixture
        // hosts that external roster at the installer's endpoint.
        Instance {
            id: team,
            plan: p.plan.hash(),
            lineage: p.plan.header.lineage,
            owner: None,
        },
    ];
    let registry = registrations.map(|i| (i.id, i.plan)).into();
    let again = space
        .send(
            &d,
            &mut lunch,
            "Ada",
            "open",
            vec![row(&entry), row(&message)],
        )
        .unwrap();
    for invocation in [&run, &again] {
        let op = invocation
            .changes
            .iter()
            .find(|s| matches!(s.change, Change::CreateInstance { .. }))
            .unwrap();
        let f = space.read(&d, &lunch, "Ada");
        let capture = f
            .capture(&d, &offer, op, &registry, &mut space.labels, |shape| {
                Ok(labels.write(&mut store, |tx| tx.intern_class_shape(shape))?)
            })
            .unwrap();
        record_instance(offer.name, capture.instance.id);
        children.push(capture);
    }
    let reaction = RowKey {
        relation: d.relation("reactions").unwrap(),
        id: children[0].instance.owner.unwrap(),
    };
    let garden = space.create(
        &d,
        vec![
            ("participants", space.roster(&["Ada", "Bea", "Cy", "Dan"])),
            ("installers", space.roster(&["Bea"])),
        ],
    );
    review_draft(&mut space, &d, &lunch, &reaction, garden.id);
    let open = d.field(reaction.relation, "openHere").unwrap();
    for viewer in ["Ada", "Ada/2", "Bea"] {
        let f = space.read(&d, &lunch, viewer);
        assert_eq!(
            *f.world.rows[&reaction].fields[&open].value,
            Value::Bool(viewer == "Ada")
        );
    }
    assert_ne!(children[0].instance.id, children[1].instance.id);
    assert_ne!(children[0].instance.owner, children[1].instance.owner);
    store
        .write(|writer| {
            for registration in registrations {
                writer.create_instance(registration, &Default::default())?;
            }
            for child in &children {
                child.install(writer)?;
            }
            Ok(())
        })
        .unwrap();
    drop(store);
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    for (i, child) in children.iter().enumerate() {
        let instance = child.instance;
        let inputs = store
            .reader()
            .unwrap()
            .read(|snap| {
                commonfabric_core_exec::pattern_refs::restore_handles(
                    snap,
                    instance,
                    &offer.plan,
                    |class| {
                        Ok(space
                            .labels
                            .intern(labels.class_shape(class).unwrap().clone())
                            .unwrap())
                    },
                )
            })
            .unwrap();
        assert_eq!(
            *inputs[&offer.input("message").unwrap()].value,
            handle(body.id)
        );
        assert_eq!(*inputs[&offer.input("team").unwrap()].value, handle(team));
        let publish = offer.input("publish").unwrap();
        let Source::Verb(verb) = &child.inputs[&publish].source else {
            panic!()
        };
        assert_eq!(*inputs[&publish].value, handle(Id::from_bytes(verb.handle)));
        let restored = State::new(&offer, instance.id, inputs, &space.labels).unwrap();
        assert_eq!(restored.id, instance.id);
        let claim = |store: &mut Store, principal: &str, session: &[u8]| {
            store.write(|writer| writer.claim_verb(instance.id, verb, principal, session))
        };
        assert!(claim(&mut store, "Bea", b"Ada").is_err());
        assert!(claim(&mut store, "Ada", b"Ada/2").is_err());
        if i == 0 {
            claim(&mut store, "Ada", b"Ada").unwrap();
        } else {
            store
                .write(|writer| writer.remove_owned(instance.owner.unwrap()))
                .unwrap();
            store
                .reader()
                .unwrap()
                .read(|snap| {
                    assert_eq!(snap.instance(instance.id)?, None);
                    assert!(snap.bindings(instance.id)?.is_empty());
                    assert!(snap.instance(children[0].instance.id)?.is_some());
                    Ok(())
                })
                .unwrap();
        }
        assert!(claim(&mut store, "Ada", b"Ada").is_err());
    }
}
mod windows;

fn review_draft(space: &mut Space, d: &Declaration, lunch: &State, reaction: &RowKey, garden: Id) {
    use commonfabric_core_kernel::trusted::{SessionCrypto, SignedGesture};
    use commonfabric_core_server::{exec_core::composition::Challenge, plans::ReviewCrypto};
    let key = commonfabric_core_identity::SigningKey::from_seed(&[91; 32]);
    let mut f = space.read(d, lunch, "Ada");
    let handler = d.handler("adopt").unwrap();
    let event = space.datum(space.record(vec![handle(garden), row(reaction)]));
    space.ingress += 1;
    let ingress = space.ingress;
    let now = 42;
    let mut review = f
        .disclose(
            d,
            handler,
            event.clone(),
            Challenge {
                ingress,
                key: key.did().digest(),
                now,
                nonce: [12; 32],
            },
        )
        .unwrap();
    let r = review.record();
    let payload = json!({
        "plan_hash":r.plan_hash,"template_hash":r.template_hash,"action_node":r.action_node,
        "instance":r.instance,"owning_row":r.owning_row,"positions":r.positions,
        "disclosed_digest":ReviewCrypto.disclosure_digest(&r.disclosed_bindings),
        "user_inputs":{},"nonce":r.nonce,"gesture_time":now,
    })
    .to_string();
    let bytes = SignedGesture::to_be_signed(&payload);
    let signed = SignedGesture {
        signature: key.try_sign_deterministic(&bytes).unwrap().to_vec(),
        key: key.public_key().to_vec(),
        payload,
    };
    let signed = SignedGesture::decode_evidence(&signed.encode_evidence()).unwrap();
    let wrong = space.datum(space.record(vec![handle(lunch.id), row(reaction)]));
    assert!(
        review
            .verify(&mut f, d, &wrong, ingress, &signed, now)
            .is_err()
    );
    assert!(
        review
            .verify(&mut f, d, &event, ingress + 1, &signed, now)
            .is_err()
    );
    let mut other = space.read(d, lunch, "Ada/2");
    assert!(
        review
            .verify(&mut other, d, &event, ingress, &signed, now)
            .is_err()
    );
    review
        .verify(&mut f, d, &event, ingress, &signed, now)
        .unwrap();
    assert!(
        review
            .verify(&mut other, d, &event, ingress, &signed, now)
            .is_err()
    );
    // The reviewed action still cannot adopt an unpublished reaction.
    assert!(
        f.run(
            d,
            &space.identity,
            &mut space.labels,
            handler,
            event,
            ingress
        )
        .is_err()
    );
}

/// Like the signer test, isolate handler execution from Chat's admission of the send.
fn session_offer() {
    use commonfabric_core_exec::runtime::{Destination, WritePolicy};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    let offer = Program::load(&mut store, "offer-help");
    let d = offer.decl();
    let id = |n| mint_instance(&space.identity, 1, SiteId(d.plan.hash().0), n);
    let publish = id(81);
    let mut inputs = [
        ("team", handle(id(82))),
        ("message", handle(id(83))),
        ("publish", handle(publish)),
    ]
    .into_iter()
    .map(|(k, v)| (d.input(k).unwrap(), space.datum(v)))
    .collect::<std::collections::BTreeMap<_, _>>();
    for (field, value) in [
        ("team.members", space.roster(&["Ada", "Bea"])),
        ("team.name", text("Helpers")),
        ("message.summary", text("Lunch")),
        ("message.activity", number(42.)),
        ("message.text", Value::Undefined),
        ("message.pinned", Value::Undefined),
    ] {
        let key = format!("member:{}.{}", d.name, field);
        inputs.insert(InputId(d.lock.exports.active[&key]), space.datum(value));
    }
    let mut state = State::new(&d, id(84), inputs, &space.labels).unwrap();
    let draft = space.record(vec![text("bring plates")]);
    space
        .send(&d, &mut state, "Ada", "edit", vec![draft])
        .unwrap();
    for actor in ["Ada/2", "Bea", "Ada"] {
        let mut frame = space.read(&d, &state, actor);
        frame.world.destinations.insert(
            Destination::Verb(publish),
            WritePolicy {
                ceiling: space.labels.public(),
                integrity: None,
            },
        );
        let event = space.datum(space.record(vec![]));
        space.ingress += 1;
        let result = frame.run(
            &d,
            &space.identity,
            &mut space.labels,
            d.handler("offer").unwrap(),
            event,
            space.ingress,
        );
        if actor != "Ada" {
            assert!(result.is_err());
            continue;
        }
        let run = result.unwrap();
        assert_eq!(
            run.changes
                .iter()
                .filter(|change| change.destination == Destination::Verb(publish))
                .count(),
            1
        );
        state.commit(&d, frame, &run).unwrap();
    }
}

fn distinct_signers() {
    use commonfabric_core_exec::runtime::{Destination, WritePolicy};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut s = Space::new(&store);
    let co = Program::load(&mut store, "co-sign");
    let d = co.decl();
    let t = Program::load(&mut store, "text");
    let body = s.create(
        &t.decl(),
        vec![
            ("participants", s.roster(&["Ada", "Bea", "Cy"])),
            ("summary", text("Picnic")),
            ("activity", number(42.)),
        ],
    );
    // A test sink counts publish sends independently of statement admission.
    let publish = mint_instance(&s.identity, 1, SiteId(d.plan.hash().0), 47);
    let mut petition = s.create(
        &d,
        vec![("message", handle(body.id)), ("publish", handle(publish))],
    );
    for (i, actor) in ["Ada", "Bea", "Ada", "Cy", "Bea"].into_iter().enumerate() {
        let mut f = s.read(&d, &petition, actor);
        let provider = t.decl();
        let source = s.read(&provider, &body, actor);
        f.absent_exports(&d, "message", &provider, &source).unwrap();
        for name in ["summary", "activity"] {
            let value = source
                .export(
                    &provider,
                    &s.identity,
                    &mut s.labels,
                    name,
                    &mut Default::default(),
                )
                .unwrap();
            f.bind_export(&d, "message", &provider, &value).unwrap();
        }
        f.world.destinations.insert(
            Destination::Verb(publish),
            WritePolicy {
                ceiling: s.labels.public(),
                integrity: None,
            },
        );
        let event = s.datum(s.record(vec![]));
        s.ingress += 1;
        let run = f
            .run(
                &d,
                &s.identity,
                &mut s.labels,
                d.handler("sign").unwrap(),
                event,
                s.ingress,
            )
            .unwrap();
        assert_eq!(
            run.changes
                .iter()
                .filter(|v| v.destination == Destination::Verb(publish))
                .count(),
            usize::from(i == 0)
        );
        if i == 2 || i == 4 {
            assert!(run.changes.is_empty());
        }
        petition.commit(&d, f, &run).unwrap();
    }
    let f = s.read(&d, &petition, "Ada");
    let (row, column) = &f.world.inputs[&d.input("signers").unwrap()];
    assert_eq!(
        *f.world.rows[row].fields[column].value,
        s.roster(&["Ada", "Bea", "Cy"])
    );
}

pub(super) fn run() {
    participant_events();
    planner_posts_one_poll_twice();
    installer_binds_before_open();
    distinct_signers();
    session_offer();
    shared_and_private_note();
    windows::protected_post();
    windows::bound_and_redirected_summaries();
    windows::writable_providers();
    windows::task_orders();
    windows::mixed_labels();
    windows::ordered_windows();
}
