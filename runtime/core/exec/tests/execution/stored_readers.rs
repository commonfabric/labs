//! A stored value keeps the readers of its place if their declaration names
//! the acting person. The engine and the reference store the same labels.

use super::*;
use commonfabric_core_exec::{
    cfc,
    runtime::{Change, Staged},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::TimedLabel;

const ACTOR: &str = "alice";

const SOURCE: &str = r#"import {handler, pattern, type AnyOf, type Confidential, type CurrentPrincipal,
  type Default, type PatternState, type PerUser, type Text} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
type Pair = readonly [AnyOf<readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal},
  {type: "https://commonfabric.org/cfc/atom/User"; subject: "bob"}]>];
type Desk = readonly [AnyOf<readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal},
  {type: "https://commonfabric.org/cfc/atom/User"; subject: "alice"}]>];
type Team = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "team"}];
interface Entry {
  size: number;
  done: Default<boolean, false>;
  count: Confidential<Default<number, 0>, Own>;
  hint?: Confidential<number, Own>;
}
type State = {
  own: Confidential<number, Own>;
  note: Confidential<Default<Text, "">, Own>;
  open: number;
  team: Confidential<number, Team>;
  mine: PerUser<Confidential<number, Own>>;
  list: Confidential<Default<Entry[], []>, Own>;
  pair: Confidential<Default<Entry[], []>, Pair>;
  shared: Default<Entry[], []>;
  desk: Confidential<Default<Entry[], []>, Desk>;
};
const run = handler<{value: number}, State>(({value}, s) => { BODY });
export const App = pattern((s: PatternState<State>) => ({run: run(s)}));"#;

fn user(name: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        ..Default::default()
    }
}

type Readers = Vec<Vec<Atom>>;

fn only(name: &str) -> Readers {
    user(name).confidentiality
}

fn everyone() -> Readers {
    vec![]
}

/// The readers of each value that a handler stores.
struct Stored {
    /// The readers of the work that the receipt reports.
    observed: Readers,

    /// Each field that the handler set, by its name in the pattern.
    fields: BTreeMap<String, Readers>,

    /// The existence of each row that it created, and the row's fields.
    rows: Vec<(Readers, BTreeMap<String, Readers>)>,
}

/// What `body` stores if it is admitted. The fields `own` and `note` hold
/// values with the label `earlier`.
fn store(body: &str, earlier: Label) -> Stored {
    run(body, earlier).unwrap_or_else(|| panic!("{body} is refused"))
}

/// Runs `body` as Alice in both machines. Returns nothing if both refuse it.
fn run(body: &str, earlier: Label) -> Option<Stored> {
    run_with_rows(body, earlier, None)
}

/// Runs `body` where each list holds a row with the label `row`.
fn run_with_rows(body: &str, earlier: Label, row: Option<Label>) -> Option<Stored> {
    let compiled = compile_pattern(&SOURCE.replace("BODY", body));
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let verified = verify_plan(&plan).unwrap();
    let lock = &compiled.updated_lock;
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let previous = labels.intern(earlier).unwrap();

    let listed = row.map(|label| labels.intern(label).unwrap());

    // The host binds each policy that names the acting person.
    let mut policy = BrowserPolicy::default();
    let mut classes = PlanTable::new();
    for (&id, declaration) in &plan.policies {
        let readers = &declaration.confidentiality;
        if readers.names_actor() {
            let confidentiality = cfc::resolve_readers(readers, ACTOR, &PlanTable::new()).unwrap();
            let label = Label {
                confidentiality,
                ..Default::default()
            };
            let class = classes.len() as u32 + 1;
            classes.insert(class, labels.intern(label).unwrap());
            policy.bindings.insert(id, class);
        }
    }
    let mut world = World::default();
    cfc::resolve(&plan, &policy, &classes, &mut labels, &mut world).unwrap();
    for (&relation, names) in &lock.fields {
        let relation = RelationId(relation);
        let row = RowKey {
            relation,
            id: Id::from_bytes([relation.0 as u8 + 1; 32]),
        };
        let mut fields = BTreeMap::new();
        for (name, &field) in &names.active {
            let inputs = ["state", "input"].map(|kind| {
                lock.exports
                    .active
                    .get(&format!("{kind}:{}.{name}", compiled.root))
            });
            let [Some(state), Some(input)] = inputs else {
                continue;
            };
            let label = match name.as_str() {
                "own" | "note" => &previous,
                _ => &public,
            };
            let value = match name.as_str() {
                "note" => Value::Text("Rye".into()),
                _ => Value::Number(Number::new(1.)),
            };
            fields.insert(FieldId(field), Datum::new(value, label.clone()));
            for id in [state, input] {
                world
                    .inputs
                    .insert(InputId(*id), (row.clone(), FieldId(field)));
            }
        }
        if let Some(existence) = &listed
            && let Some(&size) = names.active.get("size")
        {
            let value = |value| Datum::new(value, public.clone());
            let fields = [
                (FieldId(size), value(Value::Number(Number::new(1.)))),
                (FieldId(names.active["done"]), value(Value::Bool(false))),
            ];
            let (existence, fields) = (existence.clone(), fields.into());
            world.row_order.insert(row.clone(), (0, public.clone()));
            world.rows.insert(row, Row { existence, fields });
            continue;
        }
        if plan.relations[&relation].scope != Scope::PerSpace {
            // The row of the person whom `session` below names.
            world.partitions.insert(row.clone(), vec![0]);
        }
        if !fields.is_empty() {
            let existence = public.clone();
            world.rows.insert(row, Row { existence, fields });
        }
    }

    let alice = session(&labels, ACTOR, 0);
    let identity = SpaceIdentity::new(&[2; 32]);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &alice, &identity, &bindings, &authority);
    let (&handler, definition) = plan.handlers.iter().next().unwrap();
    let TypeDef::Row { fields } = &plan.types[definition.argument_row_type.0 as usize] else {
        panic!("{definition:?}")
    };
    let value = Value::Number(Number::new(7.));
    let event = fields
        .keys()
        .map(|field| (field.0, Datum::new(value.clone(), public.clone())))
        .collect();
    let mut args = vec![Datum::new(Value::Record(event), public.clone())];
    for input in definition.state.values() {
        args.push(evaluator.input(*input, &mut labels).unwrap());
    }

    let mut oracle = oracle_world(&world);
    let issuer = Value::Principal(ACTOR.into());
    let issuer = oracle_value(&Datum::new(issuer, public.clone()));
    oracle.context.insert(ContextValue::Principal, issuer);
    for (destination, policy) in &world.destinations {
        let destination = match destination {
            Destination::Field(relation, field) => oracle::Destination::Field(*relation, *field),
            Destination::Membership(relation) => oracle::Destination::Membership(*relation),
            _ => continue,
        };
        let ceiling = policy.ceiling.clone();
        let integrity = policy.integrity.clone();
        oracle
            .destinations
            .insert(destination, oracle::WritePolicy { ceiling, integrity });
    }
    let expected = oracle::interpret_handler(
        &plan,
        handler,
        args.iter().map(oracle_value).collect(),
        &Environment {
            delegate: None,
            origin: Default::default(),
            world: &oracle,
            clearance: alice.clearance(),
            reader: None,
            library: &BTreeMap::new(),
            identity: &identity,
            ingress: 1,
        },
        &mut labels,
        65_536,
    )
    .unwrap();
    let run = evaluator.run_handler(handler, args, 1, &mut labels, 65_536);
    assert_eq!(run.is_err(), expected.result.is_err(), "{body}");
    let run = run.ok()?;

    let readers = |label: &TimedLabel| labels.resolve(label).unwrap().confidentiality().to_vec();
    let name = |relation: &RelationId, field: &FieldId| {
        let names = lock.fields[&relation.0].active.iter();
        let mut names = names.filter(|(_, id)| **id == field.0);
        names.next().unwrap().0.clone()
    };
    assert_eq!(
        readers(&run.fuel_label),
        readers(&expected.fuel_label),
        "{body}"
    );
    let mut stored = Stored {
        observed: readers(&run.fuel_label),
        fields: BTreeMap::new(),
        rows: vec![],
    };
    assert_eq!(run.changes.len(), expected.changes.len(), "{body}");
    for (Staged { change, .. }, other) in run.changes.iter().zip(&expected.changes) {
        match (change, &other.change) {
            (Change::Set(row, field, value), oracle::Change::Set(_, _, other)) => {
                assert_eq!(readers(&value.label), readers(&other.label), "{body}");
                stored
                    .fields
                    .insert(name(&row.relation, field), readers(&value.label));
            }
            (Change::Remove(row), oracle::Change::Remove(other)) => assert_eq!(row.id, other.id),
            (Change::Create(key, row), oracle::Change::Create(_, other)) => {
                assert_eq!(readers(&row.existence), readers(&other.existence), "{body}");
                let fields = row.fields.iter().map(|(field, value)| {
                    let other = readers(&other.fields[field].label);
                    assert_eq!(readers(&value.label), other, "{body}");
                    (name(&key.relation, field), other)
                });
                stored
                    .rows
                    .push((readers(&row.existence), fields.collect()));
            }
            changes => panic!("{body}: {changes:?}"),
        }
    }
    Some(stored)
}

#[test]
fn a_value_keeps_the_acting_person_as_the_reader_of_its_place() {
    let stored = store("s.own = value;", Label::default());
    assert_eq!(stored.fields["own"], only(ACTOR));

    let stored = store("s.list.push({size: value});", Label::default());
    let (existence, fields) = &stored.rows[0];
    assert_eq!(*existence, only(ACTOR));
    // The default of `done` belongs to the row as the given size does.
    assert_eq!(fields["size"], only(ACTOR));
    assert_eq!(fields["done"], only(ACTOR));

    let body = "s.shared.push({size: value, hint: value});";
    let stored = store(body, Label::default());
    let (existence, fields) = &stored.rows[0];
    assert_eq!(*existence, everyone());
    assert_eq!(fields["size"], everyone());
    assert_eq!(fields["hint"], only(ACTOR));
    assert_eq!(fields["count"], everyone());

    let stored = store("s.shared.push({size: value, count: 0});", Label::default());
    assert_eq!(stored.rows[0].1["count"], only(ACTOR));
}

/// A row keeps the readers that it got when it was added, also for what others
/// write into it later. A field with readers of its own limits them further.
#[test]
fn a_later_write_into_a_row_keeps_the_readers_of_the_row() {
    let both = Label {
        confidentiality: vec![vec![Atom::User(ACTOR.into()), Atom::User("bob".into())]],
        ..Default::default()
    };
    let write = |body: &str, row: &Label| {
        let stored = run_with_rows(body, Label::default(), Some(row.clone()));
        stored.map(|stored| stored.fields)
    };
    let body = "for (const item of s.pair) { item.size = value; item.hint = value; }";
    let fields = write(body, &both).unwrap();
    assert_eq!(fields["size"], both.confidentiality);
    // A clause for Alice alone absorbs one for Alice or Bob (§3.1.8).
    assert_eq!(fields["hint"], only(ACTOR));

    // A row that was stored before rows kept readers can name nobody.
    let body = "for (const item of s.list) { item.size = value; item.hint = value; }";
    let fields = write(body, &Label::default()).unwrap();
    assert_eq!(fields["size"], only(ACTOR));
    // It can also name people who come from the data that it was made from. What the
    // loop finds in the list is for Alice, and Bob would learn of it.
    assert_eq!(write(body, &both), None);
    // If the list is also for Bob, he reads the value, and nobody else does,
    // although everybody may know the row.
    let body = "for (const item of s.pair) { item.size = value; }";
    let fields = write(body, &Label::default()).unwrap();
    assert_eq!(fields["size"], both.confidentiality);
    let label = Label {
        confidentiality: fields["size"].clone(),
        ..Default::default()
    };
    for (name, reads) in [(ACTOR, true), ("bob", true), ("carol", false)] {
        let facts = [Atom::User(name.into())];
        let person = commonfabric_core_kernel::make_principal(0, &facts);
        let allowed = commonfabric_core_kernel::can_access(&person, &label);
        assert_eq!(allowed, reads, "{name}");
    }
    // A seeded row may name Alice and Carol where the declaration names
    // Alice and Bob. The write cannot disclose the row to Bob.
    let seed = Label {
        confidentiality: vec![vec![Atom::User(ACTOR.into()), Atom::User("carol".into())]],
        ..Default::default()
    };
    assert_eq!(write(body, &seed), None);
    // Whoever may not know the row cannot write into it.
    assert_eq!(write(body, &user("bob")), None);

    let body = "for (const item of s.shared) { item.hint = value; item.size = value; }";
    let fields = write(body, &Label::default()).unwrap();
    assert_eq!(fields["hint"], only(ACTOR));
    assert_eq!(fields["size"], everyone());
}

/// A copy belongs to whoever writes it, and keeps the readers of the original
/// as a further limit. A value without readers, as one stored before places kept
/// them, gives its copy no other limit.
#[test]
fn a_copy_belongs_to_whoever_writes_it_and_keeps_the_limits_of_the_original() {
    let pair = vec![Atom::User(ACTOR.into()), Atom::User("bob".into())];
    let shared = Label {
        confidentiality: vec![pair],
        ..Default::default()
    };

    let copies = [
        "s.list.push({size: s.own});",
        "for (const size of [s.own].map(size => size)) s.list.push({size});",
    ];
    for body in copies {
        for original in [shared.clone(), Label::default()] {
            let stored = store(body, original);
            assert_eq!(stored.rows[0].1["size"], only(ACTOR), "{body}");
        }
        // Whoever may not read the original cannot copy it.
        assert!(run(body, user("bob")).is_none(), "{body}");
    }
}

/// The fixed readers of a shared field apply at each read.
#[test]
fn a_shared_field_with_fixed_readers_needs_no_stored_clause() {
    let stored = store("s.team = value;", Label::default());
    assert_eq!(stored.fields["team"], everyone());
}

/// A personal field can start with a public value. Writing it protects the
/// new value and the receipt, independently of the order of the writes.
#[test]
fn a_personal_field_limits_the_value_and_receipt_but_leaves_other_writes_public() {
    for body in [
        "s.mine = value; s.open = value;",
        "s.open = value; s.mine = value;",
    ] {
        let stored = store(body, Label::default());
        assert_eq!(stored.fields["open"], everyone(), "{body}");
        assert_eq!(stored.fields["mine"], only(ACTOR), "{body}");
        assert_eq!(stored.observed, only(ACTOR), "{body}");
    }
}

/// The readers of one place say nothing about the other values of the event.
#[test]
fn a_private_write_does_not_limit_a_shared_write_beside_it() {
    for body in [
        "s.own = value; s.open = value;",
        "s.open = value; s.own = value;",
        "s.list.push({size: value}); s.own = value; s.open = value;",
        "s.shared.push({size: value, hint: value}); s.own = value; s.open = value;",
    ] {
        // What Alice replaces is her own value or the one of somebody else.
        for earlier in [ACTOR, "bob"] {
            let stored = store(body, user(earlier));
            assert_eq!(stored.fields["own"], only(ACTOR), "{body} {earlier}");
            assert_eq!(stored.fields["open"], everyone(), "{body} {earlier}");
        }
    }
}

/// Alice replaces a value without a look at it. What she reads before that
/// counts as it does for each write.
#[test]
fn what_a_handler_reads_of_a_private_place_still_limits_its_writes() {
    let body = "s.own = s.own + value;";
    assert_eq!(store(body, user(ACTOR)).fields["own"], only(ACTOR));
    assert!(run(body, user("bob")).is_none());

    // The shared value would tell everybody about the private one.
    for body in [
        "s.own = s.own + value; s.open = value;",
        "s.open = s.own;",
        "if (s.own > 0) s.open = value;",
    ] {
        assert!(run(body, user(ACTOR)).is_none(), "{body}");
    }
}

/// The person whose value is replaced finds it gone, so nothing private may
/// decide that.
#[test]
fn a_private_fact_does_not_decide_that_another_persons_value_is_replaced() {
    let body = "if (s.mine > 0) s.own = value;";
    assert_eq!(store(body, user(ACTOR)).fields["own"], only(ACTOR));
    assert!(run(body, user("bob")).is_none());

    let body = "if (s.open > 0) s.own = value;";
    assert_eq!(store(body, user("bob")).fields["own"], only(ACTOR));
}

/// An edit holds the length of the text before it, and the field keeps the
/// history of its text.
#[test]
fn a_private_text_is_written_only_by_a_person_who_may_read_it() {
    let body = "s.note = 'Oat';";
    assert_eq!(store(body, Label::default()).fields["note"], only(ACTOR));
    assert_eq!(store(body, user(ACTOR)).fields["note"], only(ACTOR));
    assert!(run(body, user("bob")).is_none());
}

/// Bob and Alice know a row that is for both. Something that only Alice may read
/// decides neither about its values nor whether it stays.
#[test]
fn a_private_fact_does_not_decide_that_a_row_of_two_people_changes() {
    let both = Label {
        confidentiality: vec![vec![Atom::User(ACTOR.into()), Atom::User("bob".into())]],
        ..Default::default()
    };
    for change in ["item.size = value;", "s.desk.remove(item);"] {
        let body = format!("if (s.own > 0) for (const item of s.desk) {change}");
        let write = |row: Label| run_with_rows(&body, user(ACTOR), Some(row));
        assert!(write(both.clone()).is_none(), "{body}");
        assert!(write(user(ACTOR)).is_some(), "{body}");
    }
    // Both may know how many rows the list `pair` has.
    for change in ["item.size = value;", "s.pair.remove(item);"] {
        let body = format!("for (const item of s.pair) {change}");
        let stored = run_with_rows(&body, Label::default(), Some(both.clone()));
        assert!(stored.is_some(), "{body}");
        // The list names Bob beside whoever acts. He may not read what Alice has.
        let body = format!("if (s.own > 0) {body}");
        let stored = run_with_rows(&body, user(ACTOR), Some(both.clone()));
        assert!(stored.is_none(), "{body}");
    }
}

/// Bob may not read the value, and he may know the row. He finds the value gone.
#[test]
fn a_private_fact_replaces_only_a_value_that_its_readers_alone_know() {
    let bob_knows = Label {
        confidentiality: vec![vec![Atom::User(ACTOR.into()), Atom::User("bob".into())]],
        ..Default::default()
    };
    let body = "if (s.own > 0) for (const item of s.shared) item.hint = value;";
    assert!(run_with_rows(body, user(ACTOR), Some(bob_knows)).is_none());
    let stored = run_with_rows(body, user(ACTOR), Some(user(ACTOR))).unwrap();
    assert_eq!(stored.fields["hint"], only(ACTOR));
}
