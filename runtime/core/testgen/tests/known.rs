//! Minimal cases of the known differences between the interpreters.
//!
//! `compare.rs` excuses each of these differences in generated cases, until
//! somebody decides which interpreter is right. A test here fails when its
//! difference is gone. Then remove the test and its entry in `Known`.
#![cfg(not(target_arch = "wasm32"))]

mod interpreters;

use std::collections::BTreeMap;

use commonfabric_core_ir::{identity::SiteId, plan::*};
use commonfabric_core_kernel::{
    Atom, Clause, Clearance, FactoredLabel, IntegrityAtom, Label, MemoPosition, make_principal,
};
use commonfabric_core_testgen::{
    case::Case,
    choices::Choices,
    handlers::Shape,
    schema::*,
    state::{Cell, Data, Exchange, LabelIndex, NOW, StoredRow, policy, release, row_id},
};
use interpreters::compare::{Check, Known, check};

/// A handler written by hand, which runs on public data in its own state.
struct Fixed {
    case: Case,
    instructions: Vec<Instruction>,
    results: u32,
}

/// The positions of the handler's parameters.
const ITEM: ValueId = ValueId(1);
const BLOB: ValueId = ValueId(12);

fn cell(data: Data) -> Cell {
    Cell { data, label: 0 }
}

fn publish(cell: &mut Cell) {
    cell.label = 0;
    match &mut cell.data {
        Data::Some(value) | Data::Union(_, value) => publish(value),
        Data::Record(fields) => fields.values_mut().for_each(publish),
        Data::Array(items) => items.iter_mut().for_each(publish),
        _ => {}
    }
}

impl Fixed {
    fn new(exchange: Exchange) -> Self {
        let mut case = Case::new(&mut Choices::seeded(0), Shape::default(), exchange);
        case.budget = 20_000;
        let (catalog, state) = (&mut case.pair.catalog, &mut case.pair.left);
        catalog.origin = EventOrigin::Session;
        catalog.principal = 0;
        for label in [&mut catalog.existence, &mut catalog.bounds] {
            label.values_mut().for_each(|label| *label = 0);
        }
        catalog.fields.values_mut().for_each(|label| *label = 0);
        for ceiling in catalog.ceilings.values_mut() {
            ceiling.label = 1;
            ceiling.integrity = None;
        }
        state.arguments.iter_mut().for_each(publish);
        state.rows.clear();
        state.tombstones.clear();
        let results = state.arguments.len() as u32;
        let mut fixed = Self {
            case,
            instructions: vec![],
            results,
        };
        fixed.actor(&["a", "b", "c"]);
        let row = row_id(ITEMS, 0);
        fixed.case.pair.left.arguments[ITEM.0 as usize] = cell(Data::Row(ITEMS, row));
        fixed
    }

    fn actor(&mut self, people: &[&str]) {
        let facts: Vec<_> = people
            .iter()
            .map(|name| Atom::User((*name).into()))
            .collect();
        let actor = Clearance::new(&make_principal(NOW, &facts), &[], MemoPosition::default());
        self.case.pair.catalog.actor = actor.clone();
        self.case.pair.catalog.viewer = actor;
    }

    fn label(&mut self, confidentiality: Vec<Clause>, integrity: Vec<IntegrityAtom>) -> LabelIndex {
        let catalog = &mut self.case.pair.catalog;
        let label = Label {
            confidentiality,
            integrity,
        };
        let label = FactoredLabel::try_from(label).expect("a well-formed label");
        catalog
            .labels
            .push(catalog.dictionary.intern(label).expect("room for a label"));
        catalog.hidden.push(false);
        catalog.labels.len() - 1
    }

    fn private(&mut self, name: &str) -> LabelIndex {
        self.label(vec![vec![Atom::User(name.into())]], vec![])
    }

    /// A label whose policy clause its own evidence releases.
    fn released(&mut self) -> LabelIndex {
        let index = self.label(vec![vec![Atom::ModulePolicy(Box::new(policy()))]], vec![]);
        let catalog = &mut self.case.pair.catalog;
        let label = catalog.labels[index].clone();
        catalog.labels[index] = catalog
            .dictionary
            .stamp(&label, std::slice::from_ref(&label), &release())
            .expect("an interned label");
        index
    }

    /// Stores the row that `ITEM` names.
    fn store(&mut self) -> &mut StoredRow {
        let fields = BTreeMap::from([
            (COUNT, cell(Data::Int(0))),
            (DONE, cell(Data::Bool(false))),
            (SCORE, cell(Data::Number(Number::new(0.0)))),
            (TAGS, cell(Data::Array(vec![]))),
            (
                DETAIL,
                cell(Data::Record(BTreeMap::from([
                    (0, cell(Data::Int(0))),
                    (1, cell(Data::Bool(false))),
                ]))),
            ),
        ]);
        let row = StoredRow {
            existence: 0,
            fields,
            order: None,
        };
        let rows = &mut self.case.pair.left.rows;
        rows.entry((ITEMS, row_id(ITEMS, 0))).or_insert(row)
    }

    fn effect(&mut self, operation: Operation) {
        self.instructions.push(Instruction {
            result: None,
            operation,
        });
    }

    fn value(&mut self, ty: TypeId, operation: Operation) -> ValueId {
        self.instructions.push(Instruction {
            result: Some(ty),
            operation,
        });
        self.results += 1;
        ValueId(self.results - 1)
    }

    fn constant(&mut self, ty: TypeId, value: Literal) -> ValueId {
        let constants = &mut self.case.schema.plan.constants;
        constants.push(Constant::Value { ty, value });
        let constant = ConstantId(constants.len() as u32 - 1);
        self.value(ty, Operation::Constant { constant })
    }

    fn text(&mut self, text: &str) -> ValueId {
        let ty = self.case.schema.types.text;
        self.constant(ty, Literal::String { value: text.into() })
    }

    /// Runs the handler, which ends in `exit`, and expects one difference.
    fn differs(mut self, exit: Exit, known: Known) {
        let plan = &mut self.case.schema.plan;
        let id = plan.handlers[&MAIN].function;
        let function = &mut plan.functions[id.0 as usize];
        function.calls.clear();
        function.body.instructions = self.instructions;
        function.body.exit = exit;
        // A handler can declare more than it does.
        let field = |field| FieldUse {
            relation: ITEMS,
            field,
        };
        let effects = &mut function.effects;
        effects.reads.relations.insert(ITEMS);
        effects.reads.fields.extend([COUNT, DONE].map(field));
        effects.reads.queries.extend([SCAN, FILTERED]);
        effects.creates.insert(ITEMS);
        let written = &mut effects.writes_through_parameters;
        written.entry(ParameterId(ITEM.0)).or_default().insert(NOTE);
        let effects = effects.clone();
        plan.handlers.get_mut(&MAIN).expect("the handler").effects = effects;
        self.case
            .schema
            .verify()
            .map(|_| ())
            .expect("a verified plan");
        self.case.pair.right = self.case.pair.left.clone();
        let (findings, _) = check(&mut self.case);
        assert!(!findings.is_empty(), "{known:?} is gone");
        for finding in findings {
            let found = (finding.check, finding.known);
            assert_eq!(
                found,
                (Check::Interpreters, Some(known)),
                "{}",
                finding.detail
            );
        }
    }
}

/// Ends a handler with a fault that both interpreters report alike.
const STOP: Exit = Exit::InvalidValue;

#[test]
fn a_query_is_charged_differently() {
    let mut fixed = Fixed::new(Exchange::None);
    fixed.store();
    let query = Operation::Query {
        query: SCAN,
        arguments: vec![],
        cardinality: Cardinality::Many,
    };
    fixed.value(fixed.case.schema.types.items, query);
    fixed.differs(STOP, Known::QueryFuel);
}

#[test]
fn only_the_executor_charges_for_the_payload_of_a_copied_blob() {
    let mut fixed = Fixed::new(Exchange::None);
    fixed.value(
        fixed.case.schema.types.blob,
        Operation::Copy { value: BLOB },
    );
    fixed.differs(STOP, Known::BlobFuel);
}

#[test]
fn only_the_executor_charges_for_a_row_whose_order_refuses_the_scan() {
    let mut fixed = Fixed::new(Exchange::None);
    fixed.actor(&["a"]);
    let hidden = fixed.private("b");
    fixed.store().order = Some((0, hidden));
    let scan = Operation::RowScan { relation: ITEMS };
    fixed.value(fixed.case.schema.types.item_refs, scan);
    fixed.differs(STOP, Known::ScanFuel);
}

#[test]
fn only_the_executor_charges_for_tracing_written_text() {
    let mut fixed = Fixed::new(Exchange::None);
    fixed.store();
    let value = fixed.text("x");
    fixed.effect(Operation::RowSet {
        row: ITEM,
        field: NOTE,
        value,
    });
    fixed.differs(STOP, Known::WriteFuel);
}

#[test]
fn only_the_executor_stores_the_events_bytes_outside_the_budget() {
    let mut fixed = Fixed::new(Exchange::None);
    fixed.case.pair.catalog.origin = EventOrigin::Engine;
    fixed.store();
    let field = 4;
    let Data::Record(event) = &mut fixed.case.pair.left.arguments[0].data else {
        panic!("an event record");
    };
    event.insert(field, cell(Data::Text("x".repeat(1_000))));
    let read = Operation::RowGet {
        row: ValueId(0),
        field: FieldId(field),
    };
    let value = fixed.value(fixed.case.schema.types.text, read);
    fixed.effect(Operation::RowSet {
        row: ITEM,
        field: NOTE,
        value,
    });
    // Less than the text costs, and more than everything else.
    fixed.case.budget = 900;
    fixed.differs(STOP, Known::EventBytes);
}

#[test]
fn a_thrown_message_keeps_its_author_only_in_the_executor() {
    let mut fixed = Fixed::new(Exchange::None);
    let author = IntegrityAtom::AuthoredBy {
        sender: "b".into(),
        message_id: None,
    };
    let authored = fixed.label(vec![vec![Atom::User("a".into())]], vec![author]);
    let field = 4;
    let Data::Record(event) = &mut fixed.case.pair.left.arguments[0].data else {
        panic!("an event record");
    };
    event.get_mut(&field).expect("the event's text").label = authored;
    let read = Operation::RowGet {
        row: ValueId(0),
        field: FieldId(field),
    };
    let reason = fixed.value(fixed.case.schema.types.text, read);
    fixed.differs(Exit::Fault { reason }, Known::FaultAuthorship);
}

fn seek(fixed: &mut Fixed) {
    let types = fixed.case.schema.types;
    let key = fixed.constant(types.int, Literal::Int { value: 0 });
    let seek = Operation::RowSeek {
        relation: ITEMS,
        index: BY_COUNT,
        values: vec![key],
        first: false,
    };
    fixed.value(types.item_refs, seek);
}

#[test]
fn a_refused_seek_reports_a_different_label() {
    let mut fixed = Fixed::new(Exchange::None);
    fixed.actor(&["a"]);
    let (first, second) = (fixed.private("b"), fixed.private("c"));
    let row = fixed.store();
    row.existence = first;
    row.fields.get_mut(&COUNT).expect("the key").label = second;
    seek(&mut fixed);
    fixed.differs(STOP, Known::RefusalLabel);
}

#[test]
fn a_seek_over_a_released_key_is_refused_only_by_the_executor() {
    let mut fixed = Fixed::new(Exchange::Release);
    let released = fixed.released();
    fixed.store().fields.get_mut(&COUNT).expect("the key").label = released;
    seek(&mut fixed);
    fixed.differs(STOP, Known::ReleasedJoin);
}

#[test]
fn an_existence_test_reads_the_rows_own_label_only_in_the_executor() {
    let mut fixed = Fixed::new(Exchange::Release);
    let released = fixed.released();
    fixed.store().existence = released;
    let exists = Operation::RowExists { row: ITEM };
    fixed.value(fixed.case.schema.types.bool, exists);
    fixed.differs(STOP, Known::ExistenceLabel);
}

#[test]
fn a_missing_distance_counts_as_zero_only_in_the_reference() {
    let mut fixed = Fixed::new(Exchange::None);
    let types = fixed.case.schema.types;
    let zero = Literal::Vector {
        origin: VectorOrigin::Numbers,
        components: vec![Component::new(0.0).expect("a finite component")],
    };
    let zero = fixed.constant(types.vector, zero);
    let distance = Operation::Distance {
        left: zero,
        right: zero,
        metric: Metric::Cosine,
    };
    let count = fixed.value(types.number, distance);
    let text = fixed.text("x");
    let repeat = Operation::Library {
        op: LibraryOpId(31),
        arguments: vec![text, count],
        regex: None,
    };
    let value = fixed.value(types.text, repeat);
    fixed.differs(Exit::Fault { reason: value }, Known::MissingDistance);
}

#[test]
fn a_created_optional_value_stops_a_filter_only_in_the_executor() {
    let mut fixed = Fixed::new(Exchange::None);
    let types = fixed.case.schema.types;
    let detail = Literal::Record {
        fields: vec![
            LiteralField {
                field: 0,
                value: Literal::Int { value: 0 },
            },
            LiteralField {
                field: 1,
                value: Literal::Bool { value: false },
            },
        ],
    };
    let present = Literal::Some {
        value: Box::new(Literal::String { value: "x".into() }),
    };
    let fields = [
        (COUNT, types.int, Literal::Int { value: 0 }),
        (DONE, types.bool, Literal::Bool { value: false }),
        (
            SCORE,
            types.number,
            Literal::Number {
                value: Number::new(0.0),
            },
        ),
        (NOTE, types.maybe_text, present),
        (TAGS, types.ints, Literal::Array { elements: vec![] }),
        (DETAIL, types.pair, detail),
    ]
    .into_iter()
    .map(|(field, ty, value)| RecordEntry {
        field: field.0,
        value: fixed.constant(ty, value),
    })
    .collect();
    let record = fixed.value(types.item, Operation::RecordNew { fields });
    let create = Operation::RowCreate {
        relation: ITEMS,
        site: SiteId([9; 32]),
        record,
    };
    fixed.value(types.item_ref, create);
    let query = Operation::Query {
        query: FILTERED,
        arguments: vec![],
        cardinality: Cardinality::Many,
    };
    fixed.value(types.items, query);
    fixed.differs(STOP, Known::CreatedOptional);
}
