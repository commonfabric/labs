//! What a stored reference tells about a row that is missing (DATA-15).
use super::*;
use commonfabric_core_exec::eval::QueryOutput;
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_store::{image, schema};

const ALICE: &str =
    r#"readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }]"#;
const OWN: &str =
    r#"readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]"#;

/// One link, whose references name a task of Alice's.
struct Links {
    plan: ExecutablePlan,
    lock: commonfabric_core_compiler::PlanLock,
    labels: LabelDictionary,
    /// What only Alice may read, and what only Bob may.
    private: [TimedLabel; 2],
}

/// Who may read the reference.
#[derive(Clone, Copy, PartialEq)]
enum Reference {
    Public,
    Private,
    Bobs,
}

impl Links {
    /// Compiles the pattern for tasks that `readers` may read.
    fn new(readers: &str) -> Self {
        let compiled = compile_pattern(&format!(
            r#"import {{type Confidential, type CurrentPrincipal, type Default, isUnavailable, pattern, type PatternState}} from "@commonfabric/pattern-language";
interface Task {{ title: string }}
interface Link {{ note: string; task: Task; also?: Task }}
interface State {{ tasks: Confidential<Default<Task[], []>, {readers}>; links: Link[] }}
export const Links = pattern((s: PatternState<State>) => ({{
  notes: s.links.map((l) => ({{ text: l.note }})),
  also: s.links.map((l) => ({{ text: l.note, title: l.also?.title ?? "none" }})),
  titles: s.links.map((l) => ({{ text: l.note, title: l.task.title }})),
  tested: s.links.map((l) => ({{ text: l.note, unread: isUnavailable(l.task.title) }})),
}}));"#
        ));
        let mut labels = LabelDictionary::new();
        let private = ["alice", "bob"].map(|name| {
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
        }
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
        missing: MissingTarget,
    ) -> Result<World, Refusal> {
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
            task.labels.existence = 1;
            task.field_labels = [(title, 1)].into();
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
        let [alice, bob] = self.private.clone();
        let classes = [(1, alice), (2, bob)].into();
        materialize_with(
            &policy,
            &self.plan,
            rows,
            &mut self.labels,
            &classes,
            missing,
        )
    }

    /// Evaluates one of the lists for a reader.
    fn list(&mut self, name: &str, reader: &str, world: &World) -> Result<QueryOutput, Refusal> {
        let verified = verify_plan(&self.plan).unwrap();
        let view = ViewId(self.lock.views.active[&format!("entry#Links.{name}")]);
        let query = self.plan.views[&view].query;
        let session = session(&self.labels, reader, 1);
        let identity = SpaceIdentity::new(&[8; 32]);
        let (bindings, authority) = Default::default();
        let evaluator =
            Evaluator::new(&verified, world, &session, &identity, &bindings, &authority);
        let mut counts = EvalCounters::default();
        let labels = &mut self.labels;
        evaluator
            .available_query(query, &[], labels, 65536, &mut counts)
            .map_err(|_| Refusal::Refused)
    }

    /// The fields of the only row of a list.
    fn row(&mut self, name: &str, reader: &str, world: &World) -> Result<Vec<Value>, Refusal> {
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

/// The host loaded every list, and the row is in none of them.
const GONE: MissingTarget = MissingTarget::Gone(&|_| true);

#[test]
fn whoever_may_read_a_reference_learns_that_its_row_is_gone() {
    for readers in [ALICE, OWN] {
        let mut links = Links::new(readers);
        let world = links.world("alice", false, Reference::Private, GONE);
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
                let world = links.world("bob", present, Reference::Public, GONE);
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
    for name in ["notes", "also", "titles", "tested"] {
        let [before, after] = [true, false].map(|present| {
            let world = links.world("bob", present, Reference::Bobs, GONE);
            links.row(name, "bob", &world.unwrap()).unwrap()
        });
        assert_eq!(before, after, "{name}");
        if name == "also" {
            assert_eq!(after, [text("note"), text("none")]);
        }
    }
    // The same for a reference that Alice may read, which names Alice's row.
    let world = links
        .world("alice", true, Reference::Private, GONE)
        .unwrap();
    let also = links.row("also", "alice", &world).unwrap();
    assert_eq!(also, [text("note"), text("Alice's")]);
}

/// Alice may read the tasks. The reference says less than that, so a value that
/// she computes from it gets the label of the list of tasks.
#[test]
fn a_public_reference_to_a_private_row_stays() {
    for readers in [ALICE, OWN] {
        let mut links = Links::new(readers);
        let world = links.world("alice", false, Reference::Public, GONE);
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
        let bob = session(&links.labels, "bob", 1);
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
    let mut world = links.world("bob", false, Reference::Bobs, GONE).unwrap();
    let task = RowKey {
        relation: links.relation("tasks"),
        id: commonfabric_core_ir::identity::Id::from_bytes([1; 32]),
    };
    let relation = links.relation("links");
    let also = FieldId(links.field(relation, "also"));
    let ty = &links.plan.relations[&relation].fields[&also].ty;
    let reader = session(&links.labels, "bob", 1);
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
        let world = links.world("alice", present, Reference::Private, GONE);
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
    let unloaded = |_: RelationId| false;
    for missing in [MissingTarget::Refused, MissingTarget::Gone(&unloaded)] {
        let world = links.world("alice", false, Reference::Private, missing);
        assert!(matches!(world, Err(Refusal::Refused)));
    }
    let world = links.world("alice", false, Reference::Private, MissingTarget::Unknown);
    let world = world.unwrap();
    assert_eq!(links.row("notes", "alice", &world).unwrap(), [text("note")]);
}
