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
  tested: s.links.map((l) => ({{ text: l.note, gone: isUnavailable(l.task.title) }})),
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
        let class = u32::from(reference == Reference::Private);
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
        evaluator.query(query, &[], &mut self.labels, 65536, &mut counts)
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
        Ok(fields
            .values()
            .map(|field| (*field.value).clone())
            .collect())
    }
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn gone(_: RelationId) -> Extent {
    Extent::Whole
}

fn visible(_: RelationId) -> Extent {
    Extent::Visible
}

#[test]
fn whoever_may_read_a_reference_learns_that_its_row_is_gone() {
    for readers in [ALICE, OWN] {
        for extent in [gone, visible] {
            let mut links = Links::new(readers);
            let missing = MissingTarget::Gone(&extent);
            let world = links
                .world("alice", false, Reference::Private, missing)
                .unwrap();
            let mut row = |name| links.row(name, "alice", &world).unwrap();
            assert_eq!(row("notes"), [text("note")]);
            assert_eq!(row("also"), [text("note"), text("none")]);
            let failed = Value::Reason(UnavailableReason::Error);
            assert_eq!(row("titles"), [text("note"), failed]);
            assert_eq!(row("tested"), [text("note"), Value::Bool(true)]);
        }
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
                let missing = MissingTarget::Gone(&gone);
                let world = links
                    .world("bob", present, Reference::Public, missing)
                    .unwrap();
                links.row(name, "bob", &world)
            });
            assert_eq!(before, after, "{name}");
            assert_eq!(before.is_ok(), name == "notes", "{name}");
        }
        // This image has only the rows that Bob may see. The missing one can
        // then be another person's.
        let missing = MissingTarget::Gone(&visible);
        let world = links.world("bob", false, Reference::Public, missing);
        assert!(matches!(world, Err(Refusal::Refused)));
    }
}

/// Alice may read the tasks, so a read tells her that the row is gone, unless
/// the policy says who may read a row for each person.
#[test]
fn a_public_reference_to_a_private_row_stays() {
    for (readers, found) in [(ALICE, true), (OWN, false)] {
        let mut links = Links::new(readers);
        let missing = MissingTarget::Gone(&gone);
        let world = links
            .world("alice", false, Reference::Public, missing)
            .unwrap();
        assert_eq!(links.row("notes", "alice", &world).unwrap(), [text("note")]);
        let tested = links.row("tested", "alice", &world);
        assert_eq!(tested.is_ok(), found, "{tested:?}");
        // The optional field still has its reference, and reading it fails.
        let also = links.row("also", "alice", &world);
        let failed = Value::Reason(UnavailableReason::Error);
        assert_eq!(also.ok(), found.then(|| vec![text("note"), failed]));
    }
}

#[test]
fn an_image_with_a_part_of_a_relation_has_to_be_loaded_again() {
    let mut links = Links::new(ALICE);
    let part = |_: RelationId| Extent::Part;
    for missing in [MissingTarget::Refused, MissingTarget::Gone(&part)] {
        let world = links.world("alice", false, Reference::Private, missing);
        assert!(matches!(world, Err(Refusal::Refused)));
    }
    let world = links
        .world("alice", false, Reference::Private, MissingTarget::Unknown)
        .unwrap();
    assert_eq!(links.row("notes", "alice", &world).unwrap(), [text("note")]);
}
