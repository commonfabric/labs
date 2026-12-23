//! What a pattern learns from a call of another instance's query.
use super::*;
use commonfabric_core_exec::{
    Reference,
    availability::{Outcome, Reason, Unavailable},
    eval::{
        QueryOutput,
        member::{Member, QuerySource},
    },
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_verify::InstalledPlan;
use std::rc::Rc;

const PROVIDER: &str = r#"
import { type Default, pattern, type PatternState } from "@commonfabric/pattern-language";
type Item = { repo: string; note: string };
export const Store = pattern((s: PatternState<{ items: Default<Item[], []> }>) => ({
  byRepo: (q: { repo: string }) => s.items.filter((r) => r.repo === q.repo).map((r) => r.note),
}));
"#;

const READER: &str = r#"
import { type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";
type Store = InstanceRef<{ byRepo: (q: { repo: string }) => string[] }>;
export const Reader = pattern((s: PatternState<{ store: Store }>) => ({
  found: s.store.byRepo({ repo: "match" }).length + s.store.byRepo({ repo: "match" }).length,
}));
"#;

fn row_id(n: u32) -> Id {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Id::from_bytes(bytes)
}

fn private(labels: &mut LabelDictionary) -> TimedLabel {
    let confidentiality = vec![vec![Atom::User("alice".into())]];
    let integrity = vec![];
    labels
        .intern(Label {
            confidentiality,
            integrity,
        })
        .unwrap()
}

/// Where the provider is. Only alice can read what it has.
#[derive(Clone, Copy, Debug)]
enum Provider {
    SameSpace,
    /// Another space has a label dictionary of its own.
    OtherSpace,
    /// Its items are public, but the space has only one reader.
    PrivateSpace,
}

const PROVIDERS: [Provider; 3] = [
    Provider::SameSpace,
    Provider::OtherSpace,
    Provider::PrivateSpace,
];

struct Plans {
    provider: Rc<InstalledPlan>,
    /// The field of the provider's items that the query compares.
    repo: FieldId,
    reader: Rc<InstalledPlan>,
}

fn plans() -> Plans {
    let [provider, reader] = [PROVIDER, READER].map(compile_pattern);
    let mut fields = provider.updated_lock.fields.values();
    let repo = FieldId(fields.find_map(|f| f.active.get("repo").copied()).unwrap());
    let [provider, reader] = [provider, reader].map(|compiled| {
        let hash = PlanHash(compiled.plan_hash);
        Rc::new(InstalledPlan::install(&compiled.plan_bytes, hash).unwrap())
    });
    Plans {
        provider,
        repo,
        reader,
    }
}

/// Reads the view of the reader, which calls the provider's query twice.
#[derive(Clone, Copy, Debug)]
struct Read {
    provider: Provider,
    person: &'static str,
    rows: u32,
    /// The bytes that each row adds to an answer.
    note: usize,
    fuel: u64,
}

struct Found {
    outcome: Outcome<QueryOutput>,
    used: u64,
    public: TimedLabel,
    alice: TimedLabel,
}

impl Read {
    fn new(provider: Provider) -> Self {
        Self {
            provider,
            person: "alice",
            rows: 10,
            note: 1,
            fuel: 10_000_000,
        }
    }

    fn run(self, plans: &Plans) -> Found {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let alice = private(&mut labels);
        let mut own = (!matches!(self.provider, Provider::SameSpace)).then(LabelDictionary::new);
        let provided = own.as_mut().unwrap_or(&mut labels);
        let shared = provided.public();
        let (class, audience) = match self.provider {
            Provider::PrivateSpace => (shared.clone(), alice.clone()),
            _ => (private(provided), public.clone()),
        };
        let source = session(provided, self.person, 0);

        let verified = plans.provider.verified();
        let mut world = World::default();
        let (&items, definition) = verified.relations.iter().next().unwrap();
        world.existence.insert(items, shared.clone());
        let note = "x".repeat(self.note);
        let mut fields = PlanTable::new();
        for &field in definition.fields.keys() {
            let text = if field == plans.repo { "match" } else { &note };
            let text = Datum::new(Value::Text(text.into()), class.clone());
            fields.insert(field, text);
            world.field_labels.insert((items, field), class.clone());
        }
        for n in 0..self.rows {
            let row = RowKey {
                relation: items,
                id: row_id(n),
            };
            let existence = shared.clone();
            let fields = fields.clone();
            world.rows.insert(row, Row { existence, fields });
        }
        let caller = session(&labels, self.person, 0);
        let source = QuerySource::new(plans.provider.clone(), world, source, own, audience);

        let verified = plans.reader.verified();
        let (&interface, contract) = verified.interface.requires.iter().next().unwrap();
        let method = Member::Method(*contract.queries.keys().next().unwrap());
        let store = row_id(7);
        let mut world = World::default();
        world
            .member_queries
            .entry((store, interface))
            .or_default()
            .insert(method, Rc::new(source));
        for (&relation, definition) in &verified.relations {
            world.existence.insert(relation, public.clone());
            for &field in definition.fields.keys() {
                world.field_labels.insert((relation, field), public.clone());
                let handle = Value::Reference(Reference::Handle(store));
                let row = RowKey {
                    relation,
                    id: row_id(0),
                };
                let fields = [(field, Datum::new(handle, public.clone()))].into();
                let existence = public.clone();
                world.rows.insert(row.clone(), Row { existence, fields });
                for &input in verified.inputs.keys() {
                    world.inputs.insert(input, (row.clone(), field));
                }
            }
        }
        let identity = SpaceIdentity::new(&[7; 32]);
        let (random, instances) = Default::default();
        let evaluator = Evaluator::new(&verified, &world, &caller, &identity, &random, &instances);
        let output = verified.interface.outputs.keys().next().unwrap();
        let query = verified.views[output].query;
        let mut counters = EvalCounters::default();
        let outcome = evaluator.available_query(query, &[], &mut labels, self.fuel, &mut counters);
        Found {
            outcome,
            used: counters.fuel_used,
            public,
            alice,
        }
    }
}

/// The reads that a limit ends: too little work for the query, too many rows,
/// too many bytes in one answer, and too many bytes in both.
fn limited(provider: Provider, cost: u64) -> [Read; 4] {
    let read = Read::new(provider);
    let fuel = cost / 2;
    let rows = 4_097;
    // One text can have this size.
    let note = 1 << 20;
    [
        Read { fuel, ..read },
        Read { rows, ..read },
        Read {
            rows: 40,
            note,
            ..read
        },
        Read {
            rows: 20,
            note,
            ..read
        },
    ]
}

#[test]
fn a_provider_call_that_a_limit_ends_has_the_label_and_the_cost_of_what_it_read() {
    let plans = plans();
    for provider in PROVIDERS {
        let complete = Read::new(provider).run(&plans);
        let Ok(output) = complete.outcome else {
            panic!("{provider:?}")
        };
        assert_eq!(output.rows[0].record.label, complete.alice, "{provider:?}");

        for read in limited(provider, complete.used) {
            let found = read.run(&plans);
            let failed = found.outcome.err().unwrap();
            assert_eq!(failed.label, found.alice, "{read:?}");
            assert!(
                matches!(failed.reason, Reason::Error { .. }),
                "{read:?}: {failed:?}"
            );
            let least = u64::from(read.rows).min(read.fuel / 2);
            assert!(found.used >= least, "{read:?}: {}", found.used);
        }
    }
}

/// The label of the failure never goes back to public with more work.
#[test]
fn every_limit_after_the_first_private_read_has_its_label() {
    let plans = plans();
    for provider in PROVIDERS {
        let read = Read::new(provider);
        let mut private = false;
        for fuel in 0..read.run(&plans).used {
            let found = Read { fuel, ..read }.run(&plans);
            let label = found.outcome.err().unwrap().label;
            private |= label == found.alice;
            let expected = if private { found.alice } else { found.public };
            assert_eq!(label, expected, "{provider:?} {fuel}");
        }
        assert!(private, "{provider:?}");
    }
}

/// Bob cannot read the space, and gets one reason for a query that has an
/// answer and for one that has none.
#[test]
fn a_person_who_cannot_read_the_space_does_not_learn_which_calls_fail() {
    let plans = plans();
    let provider = Provider::PrivateSpace;
    let complete = Read::new(provider);
    let cost = complete.run(&plans).used;
    for read in limited(provider, cost).into_iter().chain([complete]) {
        let read = Read {
            person: "bob",
            ..read
        };
        let found = read.run(&plans);
        let refused = Unavailable {
            label: found.public,
            reason: Reason::Refused,
        };
        assert_eq!(found.outcome.err(), Some(refused), "{read:?}");
    }
}
