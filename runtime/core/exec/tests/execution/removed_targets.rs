//! What a stored reference tells about a row that is missing (DATA-15).
use super::*;
use commonfabric_core_exec::{availability, eval::QueryOutput};
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_store::{image, schema};

const ALICE: &str =
    r#"readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }]"#;
const OWN: &str =
    r#"readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]"#;

/// One link, whose references name a task.
struct Links {
    plan: ExecutablePlan,
    lock: commonfabric_core_compiler::PlanLock,
    labels: LabelDictionary,
    /// What only Alice may read, what only Bob may, and what a team may.
    private: [TimedLabel; 3],
    /// Who may know of the task.
    task: u32,
    /// An additional restriction from the version that owns the tasks.
    owner: Option<TimedLabel>,
}

/// The class of what only Alice may read, and of what Bob may read because he
/// is in the team.
const ALICES: u32 = 1;
const TEAMS: u32 = 3;

/// Who may read the reference.
#[derive(Clone, Copy, PartialEq)]
enum Reference {
    Public,
    Private,
    Bobs,
}

/// How a host reads the image.
#[derive(Clone, Copy)]
enum Loaded {
    /// It loaded every list.
    All,
    /// It knows that it did not load every list.
    Some,
    /// It cannot tell.
    Unknown,
    /// It has to have every row.
    Exact,
}

impl Links {
    /// Compiles the pattern for tasks that `readers` may read.
    fn new(readers: &str) -> Self {
        // A search of a list that only Alice may read is no output for everybody.
        let found = match readers {
            ALICE => "",
            _ => {
                r#"found: s.links.map((l) => ({ text: l.note, title: s.tasks.find((t) => t === l.task)?.title ?? "none" })),"#
            }
        };
        let compiled = compile_pattern(&format!(
            r#"import {{type Confidential, type CurrentPrincipal, type Default, isUnavailable, pattern, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ title: string }}
interface Link {{ note: string; task: Task; also?: Task }}
interface State {{
  tasks: Confidential<Default<Task[], []>, {readers}>;
  links: Link[];
}}
export const Links = pattern((s: PatternState<State>) => ({{
  notes: s.links.map((l) => ({{ text: l.note }})),
  also: s.links.map((l) => ({{ text: l.note, title: l.also?.title ?? "none" }})),
  titles: s.links.map((l) => ({{ text: l.note, title: l.task.title }})),
  tested: s.links.map((l) => ({{ text: l.note, unread: isUnavailable(l.task.title) }})),
  {found}
}}));"#
        ));
        let mut labels = LabelDictionary::new();
        let private = ["alice", "bob", "team"].map(|name| {
            labels
                .intern(Label {
                    confidentiality: vec![vec![Atom::User(name.into())]],
                    ..Default::default()
                })
                .unwrap()
        });
        Self {
            plan: decode_executable(&compiled.plan_bytes).unwrap(),
            lock: compiled.updated_lock,
            labels,
            private,
            task: ALICES,
            owner: None,
        }
    }

    fn reader(&self, name: &str) -> Session {
        let mut facts = vec![Atom::User(name.into())];
        if name == "bob" {
            facts.push(Atom::User("team".into()));
        }
        Session::authenticated(
            name.into(),
            self.labels.public(),
            Clearance::new(
                &make_principal(0, &facts),
                &[],
                MemoPosition::default(),
                None,
            ),
            vec![1],
            Vec::new(),
            0,
        )
    }

    fn relation(&self, name: &str) -> RelationId {
        RelationId(self.lock.relations.active[&format!("entry#Links.{name}")])
    }

    fn field(&self, relation: RelationId, name: &str) -> u32 {
        self.lock.fields[&relation.0].active[name]
    }

    /// The world that a host makes for this reader. Without `present` the task
    /// is not in the store.
    fn world(
        &mut self,
        reader: &str,
        present: bool,
        reference: Reference,
        loaded: Loaded,
    ) -> Result<World, Refusal> {
        let readers = self.task;
        let (tasks, links) = (self.relation("tasks"), self.relation("links"));
        let class = match reference {
            Reference::Public => 0,
            Reference::Private => 1,
            Reference::Bobs => 2,
        };
        let row = |id: u8, fields: Vec<(u32, schema::Value)>| image::Row {
            id: [id; 32],
            version: 1,
            fields: fields.into_iter().collect(),
            ..Default::default()
        };
        let target = || schema::Value::Ref([1; 32]);
        let (task, also) = (self.field(links, "task"), self.field(links, "also"));
        let mut link = row(
            2,
            vec![
                (
                    self.field(links, "note"),
                    schema::Value::Text(b"note".to_vec()),
                ),
                (task, target()),
                (also, target()),
            ],
        );
        link.field_labels = [(task, class), (also, class)].into();
        let mut rows = vec![ConfirmedRow {
            relation: links,
            row: link,
        }];
        if present {
            let title = self.field(tasks, "title");
            let mut task = row(1, vec![(title, schema::Value::Text(b"Alice's".to_vec()))]);
            task.labels.existence = readers;
            task.field_labels = [(title, readers)].into();
            rows.push(ConfirmedRow {
                relation: tasks,
                row: task,
            });
        }
        let bound = if reader == "alice" { 1 } else { 2 };
        let dynamic = self.plan.policies.iter().filter(|(_, policy)| {
            let clauses = policy.confidentiality.clauses.iter();
            clauses.flat_map(|c| &c.alternatives).any(|atom| {
                atom.parameters
                    .iter()
                    .any(|p| matches!(p, AtomParameter::Context { .. }))
            })
        });
        let policy = BrowserPolicy {
            bindings: dynamic.map(|(&id, _)| (id, bound)).collect(),
            ..Default::default()
        };
        let classes = (1..).zip(self.private.clone()).collect();
        let reader = self.reader(reader);
        let whole = matches!(loaded, Loaded::All);
        let missing = match loaded {
            Loaded::All | Loaded::Some => MissingTarget::Gone {
                loaded: &|_| whole,
                reader: reader.clearance(),
            },
            Loaded::Unknown => MissingTarget::Unknown,
            Loaded::Exact => MissingTarget::Refused,
        };
        materialize_restricted(
            &policy,
            &self.plan,
            rows,
            &mut self.labels,
            &classes,
            missing,
            |world, labels| {
                if let Some(owner) = &self.owner {
                    let bound = labels.join_ids(world.existence.get(&tasks)?, owner).ok()?;
                    world.existence.insert(tasks, bound);
                }
                Some(())
            },
        )
    }

    /// Evaluates one of the lists for a reader.
    fn list(
        &mut self,
        name: &str,
        reader: &str,
        world: &World,
    ) -> availability::Outcome<QueryOutput> {
        let verified = verify_plan(&self.plan).unwrap();
        let view = ViewId(self.lock.views.active[&format!("entry#Links.{name}")]);
        let query = self.plan.views[&view].query;
        let session = self.reader(reader);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let evaluator =
            Evaluator::new(&verified, world, &session, &identity, &bindings, &authority);
        let mut counts = EvalCounters::default();
        let labels = &mut self.labels;
        evaluator.available_query(query, &[], labels, 65536, &mut counts)
    }

    /// The fields of the only row of a list.
    fn row(
        &mut self,
        name: &str,
        reader: &str,
        world: &World,
    ) -> availability::Outcome<Vec<Value>> {
        let output = self.list(name, reader, world)?;
        let [row] = output.rows.as_slice() else {
            panic!("{name}: {} rows", output.rows.len());
        };
        let Value::Record(fields) = &*row.record.value else {
            panic!("{name}: {:?}", row.record);
        };
        // A record of one field is itself the value of its row.
        let values = fields.values().flat_map(|field| match &*field.value {
            Value::Record(fields) => fields.values().map(|f| (*f.value).clone()).collect(),
            value => vec![value.clone()],
        });
        Ok(values.collect())
    }
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn failed() -> Value {
    Value::Reason(UnavailableReason::Error)
}

#[test]
fn whoever_may_read_a_reference_learns_that_its_row_is_gone() {
    for readers in [ALICE, OWN] {
        let mut links = Links::new(readers);
        let world = links.world("alice", false, Reference::Private, Loaded::All);
        let world = world.unwrap();
        let mut row = |name| links.row(name, "alice", &world).unwrap();
        assert_eq!(row("notes"), [text("note")]);
        assert_eq!(row("also"), [text("note"), text("none")]);
        assert_eq!(row("titles"), [text("note"), failed()]);
        assert_eq!(row("tested"), [text("note"), Value::Bool(true)]);
    }
}

/// A host or a policy change can leave a reference that says less about its
/// readers than the row does. Bob gets the same with and without the row.
#[test]
fn a_reader_who_may_not_see_the_row_does_not_learn_that_it_is_gone() {
    for readers in [ALICE, OWN] {
        let mut links = Links::new(readers);
        for name in ["notes", "also", "titles", "tested"] {
            let [before, after] = [true, false].map(|present| {
                let world = links.world("bob", present, Reference::Public, Loaded::All);
                links.row(name, "bob", &world.unwrap())
            });
            assert_eq!(before, after, "{name}");
            let expected = match name {
                "notes" => vec![text("note")],
                "tested" => vec![text("note"), Value::Bool(true)],
                _ => vec![text("note"), failed()],
            };
            // Bob may not know what is in a list that is only for Alice. That
            // ends the whole row of the list, with and without the task.
            let expected = (readers == OWN || name == "notes").then_some(expected);
            assert_eq!(after.ok(), expected, "{name}");
        }
    }
}

/// Each person has other rows in this list. Bob has a reference that only Bob
/// may read, to a row of Alice's.
#[test]
fn a_reference_to_another_persons_row_reads_as_absent_before_and_after() {
    let mut links = Links::new(OWN);
    let [before, after] = [true, false].map(|present| {
        ["notes", "also", "titles", "tested"].map(|name| {
            let world = links.world("bob", present, Reference::Bobs, Loaded::All);
            (name, links.row(name, "bob", &world.unwrap()))
        })
    });
    assert_eq!(before, after);
    let expected: [(_, availability::Outcome<_>); 4] = [
        ("notes", Ok(vec![text("note")])),
        ("also", Ok(vec![text("note"), text("none")])),
        ("titles", Ok(vec![text("note"), failed()])),
        ("tested", Ok(vec![text("note"), Value::Bool(true)])),
    ];
    assert_eq!(after, expected);
    // The same for a reference that Alice may read, which names Alice's row.
    let world = links
        .world("alice", true, Reference::Private, Loaded::All)
        .unwrap();
    let also = links.row("also", "alice", &world).unwrap();
    assert_eq!(also, [text("note"), text("Alice's")]);
}

/// The reading plan lets Bob see his own tasks. The owner now reserves
/// the list for Alice, so Bob's reference cannot reveal a removal.
#[test]
fn a_restriction_from_the_owner_applies_before_references_settle() {
    let mut links = Links::new(OWN);
    links.task = 0;
    links.owner = Some(links.private[0].clone());
    let relation = links.relation("links");
    let also = FieldId(links.field(relation, "also"));
    for present in [true, false] {
        let world = links
            .world("bob", present, Reference::Bobs, Loaded::All)
            .unwrap();
        let mut rows = world.rows.iter();
        let (_, row) = rows.find(|(key, _)| key.relation == relation).unwrap();
        assert_ne!(*row.fields[&also].value, Value::Undefined);
        assert_eq!(links.row("notes", "bob", &world).unwrap(), [text("note")]);
    }
}

/// A search reads the whole list, and the rule for that is another one: the
/// read fails as long as the list has a row that Bob may not know of (LABEL-39).
#[test]
fn a_search_reads_the_list_and_not_the_reference() {
    let mut links = Links::new(OWN);
    let [before, after] = [true, false].map(|present| {
        let world = links.world("bob", present, Reference::Bobs, Loaded::All);
        links.row("found", "bob", &world.unwrap())
    });
    assert!(matches!(
        before,
        Err(availability::Unavailable {
            reason: availability::Reason::Refused,
            ..
        })
    ));
    assert_eq!(after, Ok(vec![text("note"), text("none")]));
}

/// The task is not one of Bob's, but Bob may read it because of evidence. The
/// reference carries no such evidence.
#[test]
fn a_reader_finds_a_row_that_evidence_releases() {
    let mut links = Links::new(OWN);
    links.task = TEAMS;
    for reference in [Reference::Public, Reference::Bobs] {
        let world = links.world("bob", true, reference, Loaded::All).unwrap();
        for name in ["also", "titles", "found"] {
            let row = links.row(name, "bob", &world).unwrap();
            assert_eq!(row, [text("note"), text("Alice's")], "{name}");
        }
        let tested = links.row("tested", "bob", &world).unwrap();
        assert_eq!(tested, [text("note"), Value::Bool(false)]);
    }
    let world = links.world("bob", false, Reference::Bobs, Loaded::All);
    let also = links.row("also", "bob", &world.unwrap()).unwrap();
    assert_eq!(also, [text("note"), text("none")]);
}

/// A reader gets the same, under the same label, before and after a row is gone
/// that the reader may not know of.
#[test]
fn the_list_of_a_row_that_a_reader_may_not_know_of_stays_unknown() {
    for readers in [ALICE, OWN] {
        let mut links = Links::new(readers);
        for reference in [Reference::Public, Reference::Bobs] {
            for name in ["notes", "also", "titles"] {
                let [before, after] = [true, false].map(|present| {
                    let world = links.world("bob", present, reference, Loaded::All);
                    let list = links.list(name, "bob", &world.unwrap());
                    let list = list.ok()?;
                    let rows = list.rows.iter().map(|row| (row.id, row.record.clone()));
                    Some((list.existence, rows.collect::<Vec<_>>()))
                });
                assert_eq!(before, after, "{name}");
            }
        }
    }
}

/// Alice may read the tasks. The reference says less than that, so a value that
/// she computes from it gets the label of the list of tasks.
#[test]
fn a_public_reference_to_a_private_row_stays() {
    for readers in [ALICE, OWN] {
        let mut links = Links::new(readers);
        let world = links.world("alice", false, Reference::Public, Loaded::All);
        let world = world.unwrap();
        let mut row = |name| links.row(name, "alice", &world).unwrap();
        assert_eq!(row("notes"), [text("note")]);
        assert_eq!(row("also"), [text("note"), failed()]);
        assert_eq!(row("tested"), [text("note"), Value::Bool(true)]);
        let output = links.list("tested", "alice", &world).unwrap();
        let fields = |value: &Value| match value {
            Value::Record(fields) => fields.values().cloned().collect::<Vec<_>>(),
            value => panic!("{value:?}"),
        };
        // A record of one field is itself the value of its row.
        let row = fields(&output.rows[0].record.value);
        let [note, gone] = &fields(&row[0].value)[..] else {
            panic!("{row:?}");
        };
        let bob = links.reader("bob");
        let mut reads = |value: &Datum| {
            let labels = &mut links.labels;
            labels.can_access_id(bob.clearance(), &value.label).unwrap()
        };
        assert!(reads(note));
        assert!(!reads(gone));
    }
}

/// A tab can send the ID of any row. Bob's tab gets the same for a task of
/// Alice's that the host left out and for one that is gone.
#[test]
fn a_tab_does_not_learn_that_a_row_was_withheld() {
    let mut links = Links::new(OWN);
    let mut world = links
        .world("bob", false, Reference::Bobs, Loaded::All)
        .unwrap();
    let task = RowKey {
        relation: links.relation("tasks"),
        id: commonfabric_core_ir::identity::Id::from_bytes([1; 32]),
    };
    let relation = links.relation("links");
    let also = FieldId(links.field(relation, "also"));
    let ty = &links.plan.relations[&relation].fields[&also].ty;
    let reader = links.reader("bob");
    let [gone, withheld] = [false, true].map(|withheld| {
        if withheld {
            world.omitted.insert(task.clone(), ());
        }
        let sent = Datum::new(
            Value::Reference(commonfabric_core_exec::Reference::Row(task.clone())),
            links.labels.public(),
        );
        let loaded = |_: RelationId| true;
        let clearance = reader.clearance();
        SessionValue::new(
            &world,
            &links.plan,
            ty,
            sent,
            clearance,
            &loaded,
            &mut links.labels,
        )
        .unwrap()
        .datum
    });
    assert_eq!(gone, withheld);
    assert_eq!(*gone.value, Value::Undefined);
}

/// Nobody wrote that the row is gone, so the absent value has no author.
#[test]
fn an_absent_value_does_not_claim_the_author_of_its_reference() {
    let mut links = Links::new(ALICE);
    let authored = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        integrity: vec![commonfabric_core_kernel::IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: None,
        }],
    };
    links.private[0] = links.labels.intern(authored).unwrap();
    let [present, absent] = [true, false].map(|present| {
        let world = links.world("alice", present, Reference::Private, Loaded::All);
        let world = world.unwrap();
        let relation = links.relation("links");
        let also = FieldId(links.field(relation, "also"));
        let mut rows = world.rows.iter();
        let (_, row) = rows.find(|(key, _)| key.relation == relation).unwrap();
        let label = &row.fields[&also].label;
        let label = links.labels.resolve(label).unwrap();
        (label.confidentiality().to_vec(), label.integrity().len())
    });
    assert_eq!(present.0, absent.0);
    assert_eq!((present.1, absent.1), (1, 0));
}

#[test]
fn an_image_without_the_list_of_the_row_has_to_be_loaded_again() {
    let mut links = Links::new(ALICE);
    for loaded in [Loaded::Exact, Loaded::Some] {
        let world = links.world("alice", false, Reference::Private, loaded);
        assert!(matches!(world, Err(Refusal::Missing)));
    }
    let world = links.world("alice", false, Reference::Private, Loaded::Unknown);
    let world = world.unwrap();
    assert_eq!(links.row("notes", "alice", &world).unwrap(), [text("note")]);
}

/// A view can go on showing the note when its task was withheld. A probe
/// learns the same thing as when the task was removed.
#[test]
fn a_withheld_task_leaves_the_note_readable() {
    let mut links = Links::new(OWN);
    let mut world = links
        .world("alice", false, Reference::Private, Loaded::All)
        .unwrap();
    let task = RowKey {
        relation: links.relation("tasks"),
        id: commonfabric_core_ir::identity::Id::from_bytes([1; 32]),
    };
    world.partial = false;
    world.tombstones.remove(&task);
    world.omitted.insert(task, ());
    assert_eq!(
        links.row("titles", "alice", &world).unwrap(),
        [text("note"), failed()]
    );
    assert_eq!(
        links.row("tested", "alice", &world).unwrap(),
        [text("note"), Value::Bool(true)]
    );
}

/// A partial image does not prove the absence of a row it did not send.
#[test]
fn a_field_reference_waits_for_a_missing_part_of_the_image() {
    use commonfabric_core_exec::sources::Access;
    let mut links = Links::new(ALICE);
    let mut world = links
        .world("alice", false, Reference::Private, Loaded::Unknown)
        .unwrap();
    let relation = links.relation("tasks");
    let task = RowKey {
        relation,
        id: commonfabric_core_ir::identity::Id::from_bytes([1; 32]),
    };
    let link = Datum::new(
        Value::Reference(commonfabric_core_exec::Reference::Field {
            row: task.clone(),
            field: FieldId(links.field(relation, "title")),
            writable: false,
        }),
        links.labels.public(),
    );
    let session = links.reader("alice");
    let read = |world: &World, labels: &mut LabelDictionary| {
        Access {
            world,
            session: &session,
            plan: &links.plan,
            labels,
        }
        .dereference(&link)
    };
    world.partial = true;
    world.tombstones.remove(&task);
    assert_eq!(read(&world, &mut links.labels), Err(Refusal::Missing));
    world.tombstones.insert(task, links.labels.public());
    assert_eq!(read(&world, &mut links.labels), Ok(None));
}

#[test]
fn an_available_row_of_the_tab_loses_its_optional_reference() {
    use commonfabric_core_exec::Reference::Row;
    let mut plan = fixture();
    let mut link = field(REF);
    link.optional = true;
    let row = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, link)].into(),
        },
    );
    let available = plan_type(&mut plan, TypeDef::Available { value: row });
    let mut column = field(available);
    column.optional = true;
    assert_eq!(
        optional_field_targets(&plan, &column).collect::<Vec<_>>(),
        [REL]
    );

    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[11; 32]);
    let target = Datum::new(Value::Reference(Row(key(&identity, 1))), labels.public());
    let row = Datum::new(Value::Record([(KEY.0, target)].into()), labels.public());
    let value = Datum::new(Value::Some(row), labels.public());
    assert!(valid_input(&plan, &column, &value));
    let settled = SessionValue::new(
        &world(&labels),
        &plan,
        &column,
        value,
        viewer.clearance(),
        &|_| true,
        &mut labels,
    )
    .unwrap();
    let Value::Some(row) = &*settled.datum.value else {
        panic!("the row is available")
    };
    let Value::Record(fields) = &*row.value else {
        panic!("expected a row")
    };
    assert_eq!(*fields[&KEY.0].value, Value::Undefined);
}
