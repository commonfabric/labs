//! A stored value can hold evidence that an approved function computed it. The
//! evidence releases what the function read. It does not release what led to
//! the value, such as the private vote through which the app found it (§5.3.5).

use super::*;
use commonfabric_core_exec::Reference;
use commonfabric_core_kernel::{
    ExchangeRule, IntegrityAtom, ModulePolicy, Operation as Approved, PolicyRef, TimedLabel,
};

const INPUT: InputId = InputId(5);
const MODULE: [u8; 32] = [6; 32];
const SPACE: [u8; 32] = [7; 32];
const FUEL: u64 = 1000;

/// What the policy protects besides the notes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Private {
    Nothing,
    /// The field that holds the summary.
    Field,
    /// The data that led to the row, such as a reference to it.
    Link,
    /// The existence of a row.
    Row,
}

/// Declares that the function reads the field through a reference parameter.
fn reads_through(plan: &mut ExecutablePlan, function: FunctionId, parameter: u32) {
    let reads = &mut plan.functions[function.0 as usize].effects.reads;
    let parameter = ParameterId(parameter);
    reads.through_parameters.insert(parameter, [KEY].into());
}

/// The session of Bob, who may read what the policy protects.
fn bob(labels: &LabelDictionary) -> Session {
    let reader = Atom::SpaceReader {
        space: SPACE,
        principal: "bob".into(),
    };
    session(labels, "bob", &[Atom::User("bob".into()), reader])
}

fn session(labels: &LabelDictionary, name: &str, facts: &[Atom]) -> Session {
    let principal = make_principal(0, facts);
    let clearance = Clearance::new(&principal, &[], MemoPosition::default(), None);
    let public = labels.public();
    Session::authenticated(name.into(), public, clearance, vec![0], vec![], 0)
}

struct Case {
    plan: ExecutablePlan,
    direct: FunctionId,
    nested: FunctionId,
    world: World,
    labels: LabelDictionary,
    link: Datum,
    private: TimedLabel,
}

impl Case {
    fn new(vote: Private, evidence: bool) -> Self {
        let mut plan = fixture();
        let get = |row| Operation::RowGet {
            row: ValueId(row),
            field: KEY,
        };
        let record = |value| Operation::RecordNew {
            fields: vec![RecordEntry {
                field: KEY.0,
                value: ValueId(value),
            }],
        };
        let mut body = PureBody::new(vec![REF]);
        let value = body.add(INT, get(0));
        let direct = body.finish(&mut plan, INT, value);
        let holder = record_type(&mut plan, &[INT]);
        let mut body = PureBody::new(vec![REF]);
        body.add(INT, get(0));
        let value = body.add(holder, record(1));
        let nested = body.finish(&mut plan, holder, value);
        for function in [direct, nested] {
            reads_through(&mut plan, function, 0);
        }

        // The handler copies the summary into a new public row.
        confirm_click(&mut plan);
        plan.inputs.insert(
            INPUT,
            InputDef {
                wish: None,
                scope: None,
                ty: REF,
                kind: InputKind::Reference {
                    reads: [KEY].into(),
                    writes: Default::default(),
                },
                default: None,
                requires_integrity: None,
            },
        );
        let signature = plan_type(
            &mut plan,
            TypeDef::Signature {
                parameters: vec![ROW, REF],
                result: UNIT,
            },
        );
        let handler = plan.handlers.get_mut(&HANDLER).unwrap();
        handler.state.insert(ParameterId(1), INPUT);
        let id = handler.function;
        let function = &mut plan.functions[id.0 as usize];
        function.signature = signature;
        function.body.parameters.push(REF);
        function.body.instructions = vec![
            instruction(Some(INT), get(1)),
            instruction(Some(ROW), record(2)),
            instruction(
                Some(REF),
                Operation::RowCreate {
                    relation: REL,
                    site: SiteId([3; 32]),
                    record: ValueId(3),
                },
            ),
        ];
        reads_through(&mut plan, id, 1);
        let effects = plan.functions[id.0 as usize].effects.clone();
        plan.handlers.get_mut(&HANDLER).unwrap().effects = effects.clone();
        plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = effects;

        let mut labels = LabelDictionary::new();
        let reference = PolicyRef {
            module: MODULE,
            symbol: "rules".into(),
            digest: [5; 32],
            space: SPACE,
        };
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::ModulePolicy(Box::new(reference.clone()))]],
                ..Default::default()
            })
            .unwrap();
        let summarize = Approved::Verified {
            code_hash: MODULE,
            operation: "summarize".into(),
        };
        labels.install_exchange(vec![ModulePolicy {
            reference,
            rules: vec![
                ExchangeRule::Reader,
                ExchangeRule::Transform {
                    required: vec![summarize.clone()],
                    to_seal: false,
                },
            ],
        }]);
        // The function read only private notes, so its result is public.
        let summary = labels
            .transformed(&private, std::slice::from_ref(&private), &summarize)
            .unwrap();
        assert!(
            labels
                .resolve(&summary)
                .unwrap()
                .confidentiality()
                .is_empty()
        );
        let public = labels.public();
        let summary = if evidence { summary } else { public.clone() };

        let mut world = world(&labels);
        let identity = SpaceIdentity::new(&[42; 32]);
        let fields = [(KEY, Value::Int(3))];
        let key = insert_ordered(&mut world, REL, &identity, &labels, 1, fields);
        let row = world.rows.get_mut(&key).unwrap();
        row.fields.get_mut(&KEY).unwrap().label = summary;
        if vote == Private::Row {
            row.existence = private.clone();
        }
        if vote == Private::Field {
            world.field_labels.insert((REL, KEY), private.clone());
        }
        let label = match vote {
            Private::Link => private.clone(),
            _ => public,
        };
        let link = Datum::new(Value::Reference(Reference::Row(key)), label);
        Self {
            plan,
            direct,
            nested,
            world,
            labels,
            link,
            private,
        }
    }

    /// Runs `act` for Bob, who may read the vote.
    fn with<T>(&mut self, act: impl FnOnce(&Evaluator<'_>, &mut LabelDictionary) -> T) -> T {
        let bob = bob(&self.labels);
        self.with_session(&bob, act)
    }

    fn with_session<T>(
        &mut self,
        session: &Session,
        act: impl FnOnce(&Evaluator<'_>, &mut LabelDictionary) -> T,
    ) -> T {
        let verified = verify_plan(&self.plan).unwrap();
        let identity = SpaceIdentity::new(&[42; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &self.world,
            session,
            &identity,
            &bindings,
            &authority,
        );
        act(&evaluator, &mut self.labels)
    }

    fn call(&mut self, function: FunctionId) -> Datum {
        let args = vec![self.link.clone()];
        self.with(|evaluator, labels| {
            let run = evaluator.function(function, args.clone(), labels, FUEL);
            let result = run.unwrap().result.unwrap();
            let expected = oracle_run(evaluator, function, &args, labels).result;
            assert_eq!(oracle_value(&result), expected.unwrap());
            result
        })
    }

    /// Whether the handler may copy the summary into a new public row.
    fn press(&mut self) -> bool {
        let public = self.labels.public();
        let event = [(KEY.0, Datum::new(Value::Int(1), public.clone()))];
        let event = Datum::new(Value::Record(event.into()), public);
        let args = vec![event, self.link.clone()];
        self.with(|evaluator, labels| evaluator.handler(HANDLER, args, 1, labels, FUEL))
            .is_ok()
    }

    fn is_released(&mut self, label: &TimedLabel) -> bool {
        let public = self.labels.public();
        self.labels.can_write_ids(label, &public).unwrap()
    }

    fn has_evidence(&self, label: &TimedLabel) -> bool {
        let label = self.labels.resolve(label).unwrap();
        let mut claims = label.integrity().iter();
        claims.any(|atom| matches!(atom, IntegrityAtom::TransformedBy(_)))
    }
}

/// Every way from a private vote to the public summary.
const PRIVATE: [Private; 2] = [Private::Link, Private::Row];

#[test]
fn a_private_vote_stays_with_the_summary_that_a_function_returns() {
    for vote in PRIVATE {
        let mut case = Case::new(vote, true);
        let result = case.call(case.direct);
        assert!(!case.is_released(&result.label), "{vote:?}");
    }
    let mut case = Case::new(Private::Nothing, true);
    let result = case.call(case.direct);
    assert!(case.is_released(&result.label) && case.has_evidence(&result.label));
}

#[test]
fn a_private_vote_stays_with_the_summary_inside_a_record() {
    for vote in PRIVATE {
        for evidence in [false, true] {
            let mut case = Case::new(vote, evidence);
            let result = case.call(case.nested);
            assert!(!case.is_released(&result.label), "{vote:?}");
            let part = result.children().next().unwrap().label.clone();
            assert!(!case.is_released(&part), "{vote:?}, evidence: {evidence}");
        }
    }
    let mut case = Case::new(Private::Nothing, true);
    let result = case.call(case.nested);
    let part = result.children().next().unwrap().label.clone();
    assert!(case.is_released(&part) && case.has_evidence(&part));
}

#[test]
fn a_summary_releases_what_its_own_field_declares() {
    for evidence in [false, true] {
        let mut case = Case::new(Private::Field, evidence);
        let result = case.call(case.nested);
        let part = result.children().next().unwrap().label.clone();
        assert_eq!(case.is_released(&part), evidence);
        assert_eq!(case.has_evidence(&part), evidence);
    }
}

#[test]
fn a_handler_does_not_copy_a_summary_found_through_a_private_vote() {
    for vote in PRIVATE {
        for evidence in [false, true] {
            assert!(!Case::new(vote, evidence).press(), "{vote:?}");
        }
    }
    assert!(Case::new(Private::Nothing, true).press());
}

#[test]
fn a_row_that_does_not_exist_is_missing_also_if_its_field_is_private() {
    for exists in [true, false] {
        let mut case = Case::new(Private::Field, false);
        if !exists {
            case.world.rows.clear();
        }
        // Somebody who may see the list, and not what the policy protects.
        let guest = session(&case.labels, "guest", &[]);
        let (function, args) = (case.direct, vec![case.link.clone()]);
        let (fault, expected) = case.with_session(&guest, |evaluator, labels| {
            let run = evaluator.function(function, args.clone(), labels, FUEL);
            let expected = oracle_run(evaluator, function, &args, labels).result;
            (run.unwrap().result.unwrap_err().fault, expected)
        });
        let expected = expected.unwrap_err().fault;
        if exists {
            assert_eq!(fault, RunFault::ReadRefused);
            assert_eq!(expected, oracle::RunFault::ReadRefused);
        } else {
            assert_eq!(fault, RunFault::MissingRow);
            assert_eq!(expected, oracle::RunFault::MissingRow);
        }
    }
}

/// Shows the option that each vote names.
const THROUGH_THE_VOTE: &str = r#"
import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Option { name: string; picture: string }
interface Vote { option: Option; choice: string }
interface State { options: Option[]; votes: Vote[] }
export const Poll = pattern((s: PatternState<State>) => ({
  [UI]: <main>{s.votes.map((vote) => <section><p>{vote.option.name}</p><cf-copy-button text={vote.option.picture} /></section>)}</main>,
}));
"#;

/// Shows the options that have a vote.
const SELECTED_BY_THE_VOTE: &str = r#"
import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Option { name: string; picture: string }
interface Vote { option: Option; choice: string }
interface State { options: Option[]; votes: Vote[] }
export const Poll = pattern((s: PatternState<State>) => ({
  [UI]: <main>{s.options.filter((option) => s.votes.some((vote) => vote.choice === option.name)).map((option) => <section><p>{option.name}</p><cf-copy-button text={option.picture} /></section>)}</main>,
}));
"#;

const PICTURE: &str = "https://pictures.example/soup.png";

/// The texts that Bob's page shows for one vote: the option's name, and the
/// address of its picture in a component that gets only public values.
fn page(source: &str, vote: Private, evidence: bool) -> Vec<String> {
    let compiled = compile_pattern(source);
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let case = Case::new(Private::Nothing, evidence);
    let mut labels = case.labels;
    let public = labels.public();
    let mut world = World::default();
    for (&relation, definition) in &plan.relations {
        world.existence.insert(relation, public.clone());
        for &field in definition.fields.keys() {
            world.field_labels.insert((relation, field), public.clone());
        }
    }
    let [options, votes] = ["options", "votes"].map(|name| {
        let active = &lock.relations.active;
        RelationId(active[&format!("entry#Poll.{name}")])
    });
    let field = |relation: RelationId, name: &str| FieldId(lock.fields[&relation.0].active[name]);
    let picture = field(options, "picture");
    let identity = SpaceIdentity::new(&[42; 32]);
    let fields = [
        (field(options, "name"), Value::Text("Soup".into())),
        (picture, Value::Text(PICTURE.into())),
    ];
    let option = insert_ordered(&mut world, options, &identity, &labels, 1, fields);
    let (_, summary) = case.world.rows.into_iter().next().unwrap();
    let row = world.rows.get_mut(&option).unwrap();
    row.fields.get_mut(&picture).unwrap().label = summary.fields[&KEY].label.clone();
    let fields = [
        (
            field(votes, "option"),
            Value::Reference(Reference::Row(option)),
        ),
        (field(votes, "choice"), Value::Text("Soup".into())),
    ];
    let key = insert_ordered(&mut world, votes, &identity, &labels, 2, fields);
    let row = world.rows.get_mut(&key).unwrap();
    match vote {
        Private::Nothing => {}
        Private::Field => {
            let declared = world.field_labels.get_mut(&(options, picture));
            *declared.unwrap() = case.private.clone();
        }
        Private::Link => {
            for value in row.fields.values_mut() {
                value.label = case.private.clone();
            }
        }
        Private::Row => row.existence = case.private.clone(),
    }

    let verified = verify_plan(&plan).unwrap();
    let bob = bob(&labels);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &bob, &identity, &bindings, &authority);
    let mut views = plan.views.iter();
    let (&view, _) = views.find(|(_, view)| view.template.is_some()).unwrap();
    let request = Subscription {
        view,
        ..request(&verified, bob.clone())
    };
    let mut counters = EvalCounters::default();
    let delivery = SubscriptionManager::default()
        .subscribe(
            1,
            request,
            &evaluator,
            &mut labels,
            &mut counters,
            1_000_000,
        )
        .unwrap();
    let changes = delivery.render.changes.into_iter();
    changes
        .filter_map(|change| match change {
            Change::SetHole { value, .. } => match &*value.value {
                Value::Text(text) => String::from_utf8(text.index_key().to_vec()).ok(),
                value => panic!("{value:?}"),
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_page_gives_a_component_no_value_found_through_a_private_vote() {
    for source in [THROUGH_THE_VOTE, SELECTED_BY_THE_VOTE] {
        for evidence in [false, true] {
            let shown = page(source, Private::Nothing, evidence);
            assert_eq!(shown, ["Soup", PICTURE], "{source}");
            let pages = PRIVATE.map(|vote| page(source, vote, evidence));
            assert_eq!(pages, [["Soup"]; 2], "evidence: {evidence}, {source}");
        }
    }
}

#[test]
fn a_page_gives_a_component_a_value_whose_evidence_releases_its_own_field() {
    for source in [THROUGH_THE_VOTE, SELECTED_BY_THE_VOTE] {
        assert_eq!(page(source, Private::Field, false), ["Soup"], "{source}");
        let shown = page(source, Private::Field, true);
        assert_eq!(shown, ["Soup", PICTURE], "{source}");
    }
}
