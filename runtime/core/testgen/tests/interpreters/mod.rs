//! Runs a generated case on each interpreter.
//!
//! The reference and the executor declare the same value and world types
//! separately. One adapter converts a generated state to either.

pub mod compare;

use std::collections::BTreeMap;

use commonfabric_core_exec::{cfc::Session, eval::Evaluator};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Clearance, LabelDictionary, Recipient, TimedLabel};
use commonfabric_core_oplib::{Fuel, profile::BootstrapLibraryOp as Profile};
use commonfabric_core_reference::plan_exec as oracle;
use commonfabric_core_testgen::{
    builder::LIBRARY,
    schema::{self, MAIN, Schema},
    state::{ACTOR, Catalog, Cell, Data, HostRead, MODEL, NOW, State, Target, identity},
};

/// The complete record of a run, in a form both interpreters share.
///
/// Label identifiers come from the case's one dictionary, so equal text
/// means equal labels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trace {
    /// The labeled value, or the fault and its label.
    pub result: Result<String, (String, TimedLabel)>,
    pub changes: Vec<String>,
    pub fuel: (u64, TimedLabel),
}

impl Trace {
    pub fn exhausted(&self) -> bool {
        matches!(&self.result, Err((fault, _)) if fault == "FuelExhausted")
    }
}

/// What one viewer can observe of a run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Observation {
    pub outcome: Outcome,
    /// The outcome with its readable parts.
    pub delivered: String,
    /// The changes the viewer can read. Every entry carries the label of
    /// the whole batch, so a viewer reads all of a batch or none of it. An
    /// unreadable batch shows no count (LABEL-32, LABEL-33, CALL-15).
    pub changes: Vec<String>,
    /// Whether the viewer reads some of a batch but not all of it.
    pub partial: bool,
    pub fuel: Option<u64>,
}

impl Observation {
    pub fn exhausted(&self) -> bool {
        self.delivered.contains("FuelExhausted")
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Outcome {
    Completed,
    Faulted,
    Refused,
}

macro_rules! adapter {
    ($name:ident, $($api:ident)::+, $execute:path, $blob:expr) => {
        pub mod $name {
            use super::*;
            use $($api)::+::{
                self as api, Datum, Destination, EmbeddingBinding, Read, ReadFault, ReadValue,
                Reference, Row, RowKey, RunFault, SnapshotReader, Staged, Value, Visible, World,
                WritePolicy,
            };

            fn value(catalog: &Catalog, cell: &Cell) -> Datum {
                let inner = |cell: &Cell| value(catalog, cell);
                let key = |relation: &RelationId, id| RowKey {
                    relation: *relation,
                    id,
                };
                let data = match &cell.data {
                    Data::Undefined => Value::Undefined,
                    Data::Null => Value::Null,
                    Data::Some(cell) => Value::Some(inner(cell)),
                    Data::Bool(value) => Value::Bool(*value),
                    Data::Int(value) => Value::Int(*value),
                    Data::Number(value) => Value::Number(*value),
                    Data::Decimal(coefficient, scale) => Value::Decimal {
                        coefficient: *coefficient,
                        scale: *scale,
                    },
                    Data::Text(value) => Value::Text(value.as_str().into()),
                    Data::Principal(value) => Value::Principal(value.as_str().into()),
                    Data::Time(value) => Value::Time(*value),
                    Data::Date(value) => Value::Date(*value),
                    Data::Enum(value) => Value::Enum(*value),
                    Data::Record(fields) => Value::Record(
                        fields.iter().map(|(id, cell)| (*id, inner(cell))).collect(),
                    ),
                    Data::Union(tag, payload) => Value::Union {
                        tag: *tag,
                        payload: inner(payload),
                    },
                    Data::Array(cells) => Value::Array(cells.iter().map(inner).collect()),
                    Data::Vector(origin, components) => Value::Vector {
                        origin: origin.clone(),
                        components: components.clone(),
                    },
                    Data::Row(relation, id) => Value::Reference(Reference::Row(key(relation, *id))),
                    Data::Field {
                        relation,
                        row,
                        field,
                        writable,
                    } => Value::Reference(Reference::Field {
                        row: key(relation, *row),
                        field: *field,
                        writable: *writable,
                    }),
                    Data::Handle(id) => Value::Reference(Reference::Handle(*id)),
                    Data::Blob(index) => $blob(*index),
                };
                Datum::new(data, catalog.labels[cell.label].clone())
            }

            /// Answers host reads from the state's table.
            struct Host<'a> {
                catalog: &'a Catalog,
                state: &'a State,
            }

            impl SnapshotReader for Host<'_> {
                fn read(
                    &self,
                    request: Read,
                    _: &World,
                    _: &[Staged],
                    fuel: &mut Fuel,
                ) -> Result<ReadValue, ReadFault> {
                    let read = match request {
                        Read::QueryRef(_, _, Cardinality::OptionalRow)
                        | Read::Output(_, Cardinality::OptionalRow) => HostRead::OptionalRow,
                        Read::QueryRef(..)
                        | Read::Output(..)
                        | Read::TextSearch(..)
                        | Read::Nearest(..) => HostRead::Rows,
                        Read::Collection(_) => HostRead::Occurrences,
                        Read::CollectionPoint(..) => HostRead::Occurrence,
                        Read::Embedding { .. } => HostRead::Embedding,
                    };
                    let answer = &self.state.answers[&read];
                    let label = |index: usize| self.catalog.labels[index].clone();
                    fuel.charge(answer.work.0).map_err(|_| ReadFault {
                        fault: RunFault::FuelExhausted,
                        label: label(answer.work.1),
                    })?;
                    match &answer.value {
                        Ok(cell) => Ok(ReadValue {
                            value: value(self.catalog, cell),
                            work_label: label(answer.work.1),
                        }),
                        Err(missing) => Err(ReadFault {
                            fault: RunFault::MissingRow,
                            label: label(*missing),
                        }),
                    }
                }
            }

            fn world(catalog: &Catalog, state: &State) -> World {
                let label = |index: &usize| catalog.labels[*index].clone();
                // Both kinds of services occur, because some ceilings are public.
                let recipient = |ceiling: &TimedLabel| match *ceiling == catalog.labels[0] {
                    true => Recipient::Everyone,
                    false => Recipient::Service,
                };
                let key = |(relation, id): &(RelationId, _)| RowKey {
                    relation: *relation,
                    id: *id,
                };
                let mut world = World {
                    embeddings: [(
                        schema::EMBEDDING_SINK.to_owned(),
                        EmbeddingBinding {
                            model: MODEL.0,
                            dimension: MODEL.1,
                            recipient: recipient(&label(&catalog.embedding.0)),
                            response: label(&catalog.embedding.1),
                        },
                    )]
                    .into(),
                    existence: catalog
                        .existence
                        .iter()
                        .map(|(id, index)| (*id, label(index)))
                        .collect(),
                    existence_ceilings: catalog
                        .bounds
                        .iter()
                        .map(|(id, index)| (*id, label(index)))
                        .collect(),
                    policies: [(schema::CLAIM, label(&catalog.claim.0))]
                        .into_iter()
                        .collect(),
                    integrity: [(schema::CLAIM, catalog.claim.1.clone())]
                        .into_iter()
                        .collect(),
                    field_labels: catalog
                        .fields
                        .iter()
                        .map(|(id, index)| (*id, label(index)))
                        .collect(),
                    context: [(ContextValue::Owner, value(catalog, &state.owner))]
                        .into_iter()
                        .collect(),
                    ..Default::default()
                };
                for (target, ceiling) in &catalog.ceilings {
                    if let Target::Effect(id) = *target {
                        world.services.insert(id, recipient(&label(&ceiling.label)));
                        continue;
                    }
                    let destination = match *target {
                        Target::Field(relation, field) => Destination::Field(relation, field),
                        Target::Membership(relation) => Destination::Membership(relation),
                        Target::Handler(id) => Destination::Handler(id),
                        Target::Effect(_) => unreachable!(),
                        Target::Space => Destination::Space,
                        Target::Member(interface, verb) => Destination::Member(interface, verb),
                        Target::Verb(id) => Destination::Verb(id),
                        Target::Collection(id) => Destination::Collection(id),
                        Target::Instance(id) => Destination::Instance(id),
                    };
                    world.destinations.insert(
                        destination,
                        WritePolicy {
                            ceiling: label(&ceiling.label),
                            integrity: ceiling.integrity.clone(),
                        },
                    );
                }
                for (id, row) in &state.rows {
                    world.rows.insert(
                        key(id),
                        Row {
                            existence: label(&row.existence),
                            fields: row
                                .fields
                                .iter()
                                .map(|(field, cell)| (*field, value(catalog, cell)))
                                .collect(),
                        },
                    );
                    if let Some((position, index)) = &row.order {
                        world.row_order.insert(key(id), (*position, label(index)));
                    }
                }
                for (id, index) in &state.tombstones {
                    world.tombstones.insert(key(id), label(index));
                }
                world
            }

            fn trace(run: &api::Run) -> Trace {
                Trace {
                    result: match &run.result {
                        Ok(value) => Ok(format!("{value:?}")),
                        Err(failed) => Err((format!("{:?}", failed.fault), failed.label.clone())),
                    },
                    changes: run.changes.iter().map(|c| format!("{c:?}")).collect(),
                    fuel: (run.fuel_used, run.fuel_label.clone()),
                }
            }

            fn observe(
                run: &api::Run,
                viewer: &Clearance,
                labels: &mut LabelDictionary,
            ) -> Observation {
                let visible = run.visible_to(viewer, labels).expect("current labels");
                Observation {
                    outcome: match &visible.outcome {
                        Visible::Readable(Ok(_)) => Outcome::Completed,
                        Visible::Readable(Err(_)) => Outcome::Faulted,
                        Visible::Refused => Outcome::Refused,
                    },
                    delivered: format!("{:?}", visible.outcome),
                    changes: visible.changes.iter().map(|c| format!("{c:?}")).collect(),
                    partial: !visible.changes.is_empty()
                        && visible.changes.len() != run.changes.len(),
                    fuel: match visible.fuel {
                        Visible::Readable(fuel) => Some(fuel),
                        Visible::Refused => None,
                    },
                }
            }

            pub fn run(
                schema: &Schema,
                catalog: &mut Catalog,
                state: &State,
                budget: u64,
            ) -> Result<(Trace, Observation), String> {
                let world = world(catalog, state);
                let arguments = state
                    .arguments
                    .iter()
                    .map(|cell| value(catalog, cell))
                    .collect();
                let mut labels = std::mem::take(&mut catalog.dictionary);
                let host = Host { catalog, state };
                let run = $execute(schema, catalog, &host, world, arguments, &mut labels, budget)
                    .map(|run| (trace(&run), observe(&run, &catalog.viewer, &mut labels)));
                catalog.dictionary = labels;
                run
            }
        }
    };
}

fn media_type(index: u8) -> &'static str {
    ["image/png", "text/plain", "text/plain"][index as usize]
}

adapter!(
    reference,
    commonfabric_core_reference::plan_exec,
    interpret,
    |index: u8| Value::Blob(Box::new((
        [1; 32],
        [index; 32],
        media_type(index).into(),
        u64::from(index) * 100,
    )))
);
adapter!(
    executor,
    commonfabric_core_exec::runtime,
    execute,
    |index: u8| Value::Blob(Box::new(commonfabric_core_store::schema::BlobRef {
        space: [1; 32],
        hash: [index; 32],
        media_type: media_type(index).to_owned(),
        size: u64::from(index) * 100,
        upload: None,
    }))
);

/// The ingress number of every generated event.
const INGRESS: u64 = 1;

fn interpret(
    schema: &Schema,
    catalog: &Catalog,
    host: &dyn oracle::SnapshotReader,
    mut world: oracle::World,
    arguments: Vec<oracle::Datum>,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<oracle::Run, String> {
    use oracle::{Datum, LibraryOp, Value};
    // The executor takes these three from the authenticated session.
    let principal = catalog.labels[catalog.principal].clone();
    for context in [ContextValue::Principal, ContextValue::SessionKey] {
        let name = Value::Principal(ACTOR.into());
        world
            .context
            .insert(context, Datum::new(name, principal.clone()));
    }
    world.context.insert(
        ContextValue::Time,
        Datum::new(Value::Time(NOW as i64), labels.public()),
    );
    let library: BTreeMap<_, _> = LIBRARY
        .iter()
        .map(|&op| {
            let operation = match op {
                Profile::StringConcat => LibraryOp::String("concat"),
                Profile::StringLength => LibraryOp::String("length"),
                Profile::StringTrim => LibraryOp::String("trim"),
                Profile::StringLess => LibraryOp::String("less"),
                Profile::StringIncludes => LibraryOp::String("includes"),
                Profile::StringRepeat => LibraryOp::String("repeat"),
                Profile::MathMax => LibraryOp::Numeric("max"),
                Profile::MathFloor => LibraryOp::Numeric("floor"),
                Profile::NumberParseFloat => LibraryOp::Numeric("parseFloat"),
                op => unreachable!("no reference operation for {op:?}"),
            };
            (LibraryOpId(op as u32), operation)
        })
        .collect();
    let environment = oracle::Environment {
        // No generated event has a delegate.
        delegate: None,
        origin: catalog.origin,
        world: &world,
        clearance: &catalog.actor,
        reader: Some(host),
        library: &library,
        identity: &identity(),
        ingress: INGRESS,
    };
    oracle::interpret_handler(&schema.plan, MAIN, arguments, &environment, labels, budget)
        .map_err(|error| format!("{error:?}"))
}

fn execute(
    schema: &Schema,
    catalog: &Catalog,
    host: &dyn commonfabric_core_exec::runtime::SnapshotReader,
    world: commonfabric_core_exec::World,
    arguments: Vec<commonfabric_core_exec::Datum>,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<commonfabric_core_exec::runtime::Run, String> {
    let verified = schema.verify().expect("a verified plan");
    let session = Session::authenticated(
        ACTOR.into(),
        catalog.labels[catalog.principal].clone(),
        catalog.actor.clone(),
        vec![0],
        vec![],
        NOW as i64,
    );
    let (identity, bindings, authority) = (identity(), BTreeMap::new(), BTreeMap::new());
    let mut evaluator = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    evaluator.origin = catalog.origin;
    evaluator.reader = Some(host);
    evaluator
        .trace_handler(MAIN, arguments, INGRESS, labels, budget)
        .map_err(|refusal| format!("{refusal:?}"))
}
