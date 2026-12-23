//! What a pattern learns from a call of another instance's query.
use super::*;
use commonfabric_core_exec::{
    Reference, availability,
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
export const Store = pattern((s: PatternState<{ items: Default<{ repo: string }[], []> }>) => ({
  byRepo: (q: { repo: string }) => s.items.filter((r) => r.repo === q.repo).map((r) => r.repo),
}));
"#;

const READER: &str = r#"
import { type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";
type Store = InstanceRef<{ byRepo: (q: { repo: string }) => string[] }>;
export const Reader = pattern((s: PatternState<{ store: Store }>) => ({
  found: s.store.byRepo({ repo: "match" }).length,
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

/// Reads `found` over `rows` private items with `fuel`. `foreign` gives the
/// provider a label dictionary of its own, as in another space. The result is
/// the answer, the fuel used, and the label of the items.
fn found(
    rows: u32,
    fuel: u64,
    foreign: bool,
) -> (availability::Outcome<QueryOutput>, u64, TimedLabel) {
    let [provider, reader] = [PROVIDER, READER].map(|source| {
        let compiled = compile_pattern(source);
        let hash = PlanHash(compiled.plan_hash);
        InstalledPlan::install(&compiled.plan_bytes, hash).unwrap()
    });
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut own = foreign.then(LabelDictionary::new);
    let provided = own.as_mut().unwrap_or(&mut labels);
    let (shared, class) = (provided.public(), private(provided));
    let source = session(provided, "alice", 0);

    let verified = provider.verified();
    let mut world = World::default();
    let (&items, definition) = verified.relations.iter().next().unwrap();
    let field = *definition.fields.keys().next().unwrap();
    world.existence.insert(items, shared.clone());
    world.field_labels.insert((items, field), class.clone());
    for n in 0..rows {
        let row = RowKey {
            relation: items,
            id: row_id(n),
        };
        let text = Datum::new(Value::Text("match".into()), class.clone());
        let existence = shared.clone();
        let fields = [(field, text)].into();
        world.rows.insert(row, Row { existence, fields });
    }
    let caller = session(&labels, "alice", 0);
    let source = QuerySource::new(Rc::new(provider), world, source, own, public.clone());

    let verified = reader.verified();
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
    let result = evaluator.available_query(query, &[], &mut labels, fuel, &mut counters);
    let expected = private(&mut labels);
    (result, counters.fuel_used, expected)
}

#[test]
fn a_failed_provider_call_has_the_label_and_the_cost_of_what_it_read() {
    for foreign in [false, true] {
        let (result, cost, private) = found(10, 1_000_000, foreign);
        let Ok(output) = result else {
            panic!("{foreign}")
        };
        assert_eq!(output.rows[0].record.label, private, "{foreign}");

        // Too little fuel for the provider's items.
        let (result, used, private) = found(10, cost / 2, foreign);
        let label = result.err().map(|unavailable| unavailable.label);
        assert_eq!(label, Some(private), "{foreign}");
        assert!(used > cost / 4, "{foreign}: {used} of {cost}");
    }
}
