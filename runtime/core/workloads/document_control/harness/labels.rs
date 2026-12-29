//! The information-flow check of one commit, with more and more different
//! labels among the rows that the commit reads.

use super::*;
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::{
    Refusal,
    client::{BrowserPolicy, ConfirmedRow, encode_field, materialize},
    eval::constant_datum,
};
use commonfabric_core_kernel::{IntegrityAtom, Label};
use commonfabric_core_store::labels::LabelStore;
use commonfabric_core_verify::InstalledPlan;

#[allow(dead_code)]
#[path = "../../topics/statistics.rs"]
mod statistics;

const LABELS: [usize; 3] = [10, 100, 1000];
const ROWS: usize = 1000;
const FUEL: u64 = 10_000_000;

/// A test application. `count` reads every offer and keeps the result for the
/// owner. `publish` tries to show the same number to everyone.
const SOURCE: &str = r#"
    import {
      type Confidential, type CurrentPrincipal, type Default, handler, pattern,
      type PatternState,
    } from "@commonfabric/pattern-language";
    interface Offer { from: string; open: boolean }
    type Owner = readonly [{
      type: "https://commonfabric.org/cfc/atom/User";
      subject: CurrentPrincipal;
    }];
    interface State {
      offers: Default<Offer[], []>;
      waiting: Confidential<Default<number, 0>, Owner>;
      shown: Default<number, 0>;
    }
    function open(offers: readonly Offer[]): number {
      return offers.filter((offer) => offer.open && offer.from !== "").length;
    }
    const count = handler<void, State>((_, s) => { s.waiting = open(s.offers); });
    const publish = handler<void, State>((_, s) => { s.shown = open(s.offers); });
    export default pattern((s: PatternState<State>) => ({
      waiting: s.waiting, count: count(s), publish: publish(s),
    }));
"#;

/// A name as long as the one that a person has in a space.
fn person(n: usize) -> String {
    format!("did:key:z{n:0>47}")
}

fn owner() -> String {
    person(0)
}

/// The label of a value that only the owner may read.
fn owner_label() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(owner())]],
        ..Default::default()
    }
}

/// The label of an offer that only the owner may read, with evidence of who
/// sent it.
fn offer_label(sender: usize) -> Label {
    Label {
        integrity: vec![IntegrityAtom::RepresentsPrincipal {
            subject: person(sender),
        }],
        ..owner_label()
    }
}

/// An inbox of [`ROWS`] offers whose senders have `labels` different labels.
struct Inbox {
    store: Store,
    _dir: tempfile::TempDir,
    installed: InstalledPlan,
    policy: BrowserPolicy,
    rows: Vec<ConfirmedRow>,
    handlers: BTreeMap<&'static str, HandlerId>,
}

impl Inbox {
    fn new(labels: usize) -> Self {
        let response = compile_in_process(&CompileRequest {
            entry: "inbox.tsx".into(),
            modules: [("inbox.tsx".into(), SOURCE.into())].into(),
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
        let installed =
            InstalledPlan::install(&compiled.plan_bytes, PlanHash(compiled.plan_hash)).unwrap();
        let plan = installed.verified().executable();

        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        let (private, senders) = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                tx.intern_class(Label::default())?;
                let private = tx.intern_class(owner_label())?;
                let senders = (1..=labels)
                    .map(|sender| tx.intern_class(offer_label(sender)))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((private, senders))
            })
            .unwrap();

        let lock = &compiled.updated_lock;
        let root = &compiled.root;
        let offers = RelationId(lock.relations.active[&format!("{root}.offers")]);
        let (_, &state) = lock
            .relations
            .active
            .iter()
            .find(|(path, _)| path.starts_with(&format!("{root}/")))
            .unwrap();
        let state = RelationId(state);
        let mut policy = BrowserPolicy::default();
        for (&id, def) in &plan.policies {
            if !def.confidentiality.clauses.is_empty() {
                policy.bindings.insert(id, private);
            }
        }
        for (name, &field) in &lock.fields[&state.0].active {
            let input = InputId(lock.exports.active[&format!("state:{root}.{name}")]);
            let field = FieldId(field);
            let relation = state;
            policy.inputs.insert(input, FieldUse { relation, field });
        }

        let public = LabelDictionary::new().public();
        let defaults = plan.relations[&state]
            .fields
            .iter()
            .filter_map(|(field, def)| {
                let Constant::Value { value, .. } = &plan.constants[def.default?.0 as usize] else {
                    panic!("Expected a literal default")
                };
                let value = constant_datum(value, &public);
                Some((field.0, encode_field(plan, def.ty.ty, &value).unwrap()))
            })
            .collect();
        let mut state_row = row(state, 0, defaults, 0);
        let waiting = lock.fields[&state.0].active["waiting"];
        *state_row.row.field_labels.get_mut(&waiting).unwrap() = private;
        let mut rows = vec![state_row];
        let field = |name: &str| lock.fields[&offers.0].active[name];
        for n in 0..ROWS {
            let fields = [
                (field("from"), text(person(n % labels + 1))),
                (field("open"), Value::Bool(true)),
            ];
            rows.push(row(offers, n + 1, fields.into(), senders[n % labels]));
        }
        let handlers = ["count", "publish"].map(|name| {
            let id = lock.handlers.active[&format!("entry#{name}")];
            (name, HandlerId(id))
        });
        // The next load finds the label records in memory.
        LabelStore::open(&store).unwrap();
        Self {
            store,
            _dir: dir,
            installed,
            policy,
            rows,
            handlers: handlers.into(),
        }
    }

    /// Does what the server does with labels between the arrival of an event and
    /// the write to the disk. It opens the labels of the space, gives each row
    /// its label, runs the handler and checks what the handler writes. Returns
    /// the written value with its label.
    fn commit(&self, handler: &str, rows: Vec<ConfirmedRow>) -> Result<(Datum, Label), Refusal> {
        let stored = LabelStore::open(&self.store).unwrap();
        let mut labels = LabelDictionary::new();
        let mut classes = BTreeMap::new();
        for class in rows.iter().flat_map(|row| row.row.field_labels.values()) {
            classes.entry(*class).or_insert_with(|| {
                let shape = stored.class_shape(*class).unwrap();
                labels.intern(shape.clone()).unwrap()
            });
        }
        let verified = self.installed.verified();
        let world = materialize(
            &self.policy,
            verified.executable(),
            rows,
            &mut labels,
            &classes.into_iter().collect(),
        )?;
        let session = Session::authenticated(
            owner().as_str().into(),
            labels.public(),
            clearance(&owner()),
            vec![],
            vec![],
            0,
        );
        let space = SpaceIdentity::new(&[1; 32]);
        let (inputs, authority) = Default::default();
        let evaluator = Evaluator::new(&verified, &world, &session, &space, &inputs, &authority);
        let handler = self.handlers[handler];
        let mut arguments = vec![Datum::new(
            Scalar::Record(Default::default()),
            labels.public(),
        )];
        for &input in verified.executable().handlers[&handler].state.values() {
            arguments.push(evaluator.input(input, &mut labels)?);
        }
        let mut steps = evaluator.handler(handler, arguments, 1, &mut labels, FUEL)?;
        assert_eq!(steps.len(), 1);
        let Change::Set(_, _, value) = steps.remove(0).change else {
            panic!("Expected one changed field")
        };
        let label = labels.resolve(&value.label).unwrap();
        let label = Label {
            confidentiality: label.confidentiality().to_vec(),
            integrity: label.integrity().to_vec(),
        };
        Ok((value, label))
    }
}

fn row(relation: RelationId, n: usize, fields: BTreeMap<u32, Value>, label: u32) -> ConfirmedRow {
    let row = Row {
        id: *id(n as i64).as_bytes(),
        partition: 0,
        owner: [0; 32],
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: (n > 0).then(|| (n as u64).to_be_bytes().to_vec()),
        field_labels: fields.keys().map(|&field| (field, label)).collect(),
        fields,
        reference_labels: Default::default(),
        visibility: Default::default(),
    };
    ConfirmedRow {
        relation,
        row: row.into(),
    }
}

/// Prints how long the check of a commit takes for each number of labels.
pub fn run(samples: usize) {
    let inboxes = LABELS.map(Inbox::new);
    let mut times = LABELS.map(|_| Vec::with_capacity(samples));
    for sample in 0..samples {
        // Each size takes its turn first, so that none always follows another.
        for turn in 0..LABELS.len() {
            let size = (sample + turn) % LABELS.len();
            let inbox = &inboxes[size];
            let rows = inbox.rows.clone();
            let started = Instant::now();
            let result = inbox.commit("count", rows).unwrap();
            times[size].push(started.elapsed().as_secs_f64() * 1000.);
            assert_eq!(result.0.value, counted());
        }
    }
    for (labels, times) in LABELS.into_iter().zip(times) {
        let mut figure = json!({
            "kind": "figure",
            "workload": "labels",
            "operation": "commit",
            "arm": "rows",
            "size": labels,
            "rows_checked": ROWS,
        });
        let statistics = statistics::timing_statistics(&times);
        figure
            .as_object_mut()
            .unwrap()
            .extend(statistics.as_object().unwrap().clone());
        println!("{figure}");
    }
}

fn counted() -> std::rc::Rc<Scalar> {
    std::rc::Rc::new(Scalar::Number(Number::new(ROWS as f64)))
}

#[test]
fn a_commit_checks_the_label_of_each_row_that_it_reads() {
    for labels in LABELS {
        let inbox = Inbox::new(labels);
        let used = inbox.rows[1..]
            .iter()
            .flat_map(|row| row.row.field_labels.values().copied())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(used.len(), labels);

        let (value, label) = inbox.commit("count", inbox.rows.clone()).unwrap();
        assert_eq!(value.value, counted());
        // No two senders are the same person, so no evidence of a sender is left.
        assert_eq!(label, owner_label());

        // Everyone may learn the number only if no offer in it is private.
        let public = |offers: std::ops::Range<usize>| {
            let mut rows = inbox.rows.clone();
            for row in &mut rows[offers] {
                for class in row.row.field_labels.values_mut() {
                    *class = 0;
                }
            }
            rows
        };
        let publish = |rows| inbox.commit("publish", rows);
        assert_eq!(publish(public(1..ROWS + 1)).unwrap().1, Label::default());
        for visible in [1..ROWS, 0..0] {
            assert!(
                matches!(publish(public(visible)), Err(Refusal::Observed(reason))
                if reason.class() == commonfabric_core_store::schema::outcome::ReasonClass::Label)
            );
        }
    }
}
