//! Hand-written executable for the Topics board.

use commonfabric_core_ir::{function::Value, plan::*};

use crate::PlanBuilder;

pub const TOPICS: RelationId = RelationId(0);
pub const COMMENTS: RelationId = RelationId(1);
pub const LINKS: RelationId = RelationId(2);
pub const MENTIONS: RelationId = RelationId(3);
pub const COUNTERS: RelationId = RelationId(4);

pub const NUMBER: FieldId = FieldId(0);
pub const TITLE: FieldId = FieldId(1);
pub const BODY: FieldId = FieldId(2);
pub const FILED: FieldId = FieldId(3);
pub const ACTIVITY_AT: FieldId = FieldId(4);
pub const COMMENT_COUNT: FieldId = FieldId(5);
pub const AUTHOR: FieldId = FieldId(6);
pub const COMMENT_TOPIC: FieldId = FieldId(10);
pub const COMMENT_TEXT: FieldId = FieldId(11);
pub const LINK_TOPIC: FieldId = FieldId(20);
pub const URL: FieldId = FieldId(21);
pub const LINK_KIND: FieldId = FieldId(22);
pub const CAPTION: FieldId = FieldId(23);
pub const SOURCE: FieldId = FieldId(30);
pub const TARGET: FieldId = FieldId(31);
pub const SOURCE_NUMBER: FieldId = FieldId(32);
pub const TARGET_NUMBER: FieldId = FieldId(33);
pub const LAST_NUMBER: FieldId = FieldId(40);
pub const FILED_COUNT: FieldId = FieldId(41);

pub const FILE: HandlerId = HandlerId(0);
pub const UPDATE_TOPIC: HandlerId = HandlerId(1);
pub const COMMENT: HandlerId = HandlerId(2);
pub const LINK: HandlerId = HandlerId(3);
pub const MENTION: HandlerId = HandlerId(4);
pub const INITIALIZE: HandlerId = HandlerId(5);
pub const RETRACT_MENTION: HandlerId = HandlerId(6);
pub const FILE_RESTRICTED: HandlerId = HandlerId(7);
pub const UPDATE_BODY: HandlerId = HandlerId(8);
pub const RETRACT_COMMENT: HandlerId = HandlerId(9);
pub const RETRACT_LINK: HandlerId = HandlerId(10);

pub const ACTIVITY: ViewId = ViewId(0);
pub const LISTING: ViewId = ViewId(1);
pub const DETAIL: ViewId = ViewId(2);
pub const DETAIL_COMMENTS: ViewId = ViewId(3);
pub const DETAIL_LINKS: ViewId = ViewId(4);
pub const MENTIONED_BY: ViewId = ViewId(5);
pub const STRICT_BACKLINKS: ViewId = ViewId(6);
pub const TEXT_SEARCH: ViewId = ViewId(7);
pub const TWO_HOP: ViewId = ViewId(8);
pub const TOTAL_FILED: ViewId = ViewId(9);

pub const ACTIVITY_INDEX: SearchIndexId = SearchIndexId(0);
pub const FILING_INDEX: SearchIndexId = SearchIndexId(1);
pub const TEXT_INDEX: SearchIndexId = SearchIndexId(2);
pub const WINDOW_ROWS: i64 = 50;

#[derive(Clone, Copy)]
struct Relation {
    id: RelationId,
    row: TypeId,
    reference: TypeId,
}

fn required(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn row_type(builder: &mut PlanBuilder, fields: &[(FieldId, TypeId)]) -> TypeId {
    builder.ty(TypeDef::Row {
        fields: fields
            .iter()
            .map(|&(field, ty)| (field, required(ty)))
            .collect(),
    })
}

fn relation(builder: &mut PlanBuilder, id: RelationId, fields: &[(FieldId, TypeId)]) -> Relation {
    let row = row_type(builder, fields);
    let reference = builder.ty(TypeDef::Reference {
        kind: RefKind::RowRef { row_type: row },
    });
    builder.plan.relations.insert(
        id,
        RelationDef {
            row_type: row,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: fields
                .iter()
                .map(|&(id, ty)| {
                    (
                        id,
                        FieldDef {
                            ty: required(ty),
                            storage: StorageClass::Packed,
                            nested_path: None,
                            default: None,
                            floor: None,
                            write_ceiling: None,
                        },
                    )
                })
                .collect(),
            owner_column: None,
            policies: RelationPolicies::default(),
            allow_skip: true,
            indexes: Default::default(),
            source: RelationSource::Stored,
        },
    );
    Relation { id, row, reference }
}

struct Body {
    parameters: Vec<TypeId>,
    instructions: Vec<Instruction>,
    effects: EffectSummary,
}

impl Body {
    fn new(parameters: Vec<TypeId>) -> Self {
        Self {
            parameters,
            instructions: vec![],
            effects: EffectSummary::default(),
        }
    }

    fn value(&mut self, ty: TypeId, operation: Operation) -> ValueId {
        let id = ValueId(
            (self.parameters.len()
                + self
                    .instructions
                    .iter()
                    .filter(|i| i.result.is_some())
                    .count()) as u32,
        );
        self.instructions.push(Instruction {
            result: Some(ty),
            operation,
        });
        id
    }

    fn emit(&mut self, operation: Operation) {
        self.instructions.push(Instruction {
            result: None,
            operation,
        });
    }

    fn record(&mut self, ty: TypeId, fields: &[(FieldId, ValueId)]) -> ValueId {
        self.value(
            ty,
            Operation::RecordNew {
                fields: fields
                    .iter()
                    .map(|&(field, value)| RecordEntry {
                        field: field.0,
                        value,
                    })
                    .collect(),
            },
        )
    }

    fn get(&mut self, row: ValueId, field: FieldId, ty: TypeId) -> ValueId {
        self.value(ty, Operation::RowGet { row, field })
    }

    fn resolve(&mut self, relation: Relation, row: ValueId) -> ValueId {
        self.effects.reads.relations.insert(relation.id);
        self.value(
            relation.reference,
            Operation::RowResolve {
                relation: relation.id,
                row,
            },
        )
    }

    fn read(&mut self, relation: Relation, row: ValueId, field: FieldId, ty: TypeId) -> ValueId {
        self.effects.reads.relations.insert(relation.id);
        self.effects.reads.fields.insert(FieldUse {
            relation: relation.id,
            field,
        });
        self.get(row, field, ty)
    }

    fn set(&mut self, relation: Relation, row: ValueId, field: FieldId, value: ValueId) {
        self.effects.writes.insert(FieldUse {
            relation: relation.id,
            field,
        });
        self.emit(Operation::RowSet { row, field, value });
    }

    fn create(&mut self, relation: Relation, handler: HandlerId, fields: &[(FieldId, ValueId)]) {
        let record = self.record(relation.row, fields);
        self.effects.creates.insert(relation.id);
        self.value(
            relation.reference,
            Operation::RowCreate {
                relation: relation.id,
                site: SiteId([handler.0 as u8 + 1; 32]),
                record,
            },
        );
    }

    fn remove(&mut self, relation: Relation, row: ValueId) {
        self.effects.removes.insert(relation.id);
        self.emit(Operation::RowRemove { row });
    }

    fn context(&mut self, ty: TypeId, value: ContextValue) -> ValueId {
        self.effects.context.insert(value.clone());
        self.value(ty, Operation::Context { value })
    }

    fn constant(&mut self, ty: TypeId, constant: ConstantId) -> ValueId {
        self.value(ty, Operation::Constant { constant })
    }

    fn arithmetic(&mut self, ty: TypeId, op: Arithmetic, left: ValueId, right: ValueId) -> ValueId {
        self.value(ty, Operation::IntArithmetic { op, left, right })
    }

    fn finish(
        self,
        builder: &mut PlanBuilder,
        kind: FunctionKind,
        result: TypeId,
        value: Option<ValueId>,
    ) -> FunctionId {
        let signature = builder.ty(TypeDef::Signature {
            parameters: self.parameters.clone(),
            result,
        });
        builder.function(Function {
            signature,
            kind,
            locals: vec![],
            calls: Default::default(),
            result_label: LabelExpr::Dynamic,
            effects: self.effects,
            body: Block {
                parameters: self.parameters,
                result: None,
                instructions: self.instructions,
                exit: Exit::Return { value },
            },
        })
    }

    fn handler(self, builder: &mut PlanBuilder, id: HandlerId, name: &str) {
        let argument_row_type = self.parameters[0];
        let effects = self.effects.clone();
        let result = builder.ty(TypeDef::Unit);
        let function = self.finish(builder, FunctionKind::Handler, result, None);
        let verb = VerbId(id.0);
        builder.plan.handlers.insert(
            id,
            HandlerDef {
                function,
                argument_row_type,
                result,
                state: Default::default(),
                exported_verb: Some(verb),
                bound: false,
                effects: effects.clone(),
            },
        );
        builder.plan.interface.verbs.insert(
            verb,
            ExportVerb {
                name: ExportName {
                    current: name.into(),
                    former: Default::default(),
                },
                handler: id,
                argument_row_type,
                result,
                effects,
                caller_requirements: None,
                work: WorkCounts {
                    rows_returned: false,
                    changes_since_read: false,
                    relations_scanned: Default::default(),
                    reference_hops: 0,
                    other_spaces: 0,
                    first_result_round_trips: 0,
                },
            },
        );
    }
}

struct Board {
    topics: Relation,
    comments: Relation,
    links: Relation,
    mentions: Relation,
    counters: Relation,
    int: TypeId,
    text: TypeId,
    time: TypeId,
    principal: TypeId,
    boolean: TypeId,
    zero: ConstantId,
    one: ConstantId,
}

impl Board {
    fn new(builder: &mut PlanBuilder) -> Self {
        let int = builder.ty(TypeDef::Int);
        let text = builder.ty(TypeDef::String);
        let time = builder.ty(TypeDef::Time);
        let principal = builder.ty(TypeDef::Principal);
        let boolean = builder.ty(TypeDef::Bool);
        let topics = relation(
            builder,
            TOPICS,
            &[
                (NUMBER, int),
                (TITLE, text),
                (BODY, text),
                (FILED, time),
                (ACTIVITY_AT, time),
                (COMMENT_COUNT, int),
                (AUTHOR, principal),
            ],
        );
        let comments = relation(
            builder,
            COMMENTS,
            &[
                (COMMENT_TOPIC, topics.reference),
                (COMMENT_TEXT, text),
                (FILED, time),
                (AUTHOR, principal),
            ],
        );
        let links = relation(
            builder,
            LINKS,
            &[
                (LINK_TOPIC, topics.reference),
                (URL, text),
                (LINK_KIND, text),
                (CAPTION, text),
                (FILED, time),
                (AUTHOR, principal),
            ],
        );
        let mentions = relation(
            builder,
            MENTIONS,
            &[
                (SOURCE, topics.reference),
                (TARGET, topics.reference),
                (SOURCE_NUMBER, int),
                (TARGET_NUMBER, int),
            ],
        );
        let counters = relation(builder, COUNTERS, &[(LAST_NUMBER, int), (FILED_COUNT, int)]);
        let zero = builder.constant(Value::Int(0));
        let one = builder.constant(Value::Int(1));
        Self {
            topics,
            comments,
            links,
            mentions,
            counters,
            int,
            text,
            time,
            principal,
            boolean,
            zero,
            one,
        }
    }
}

/// Builds the server and reference evaluator workload from the same plan.
pub fn plan() -> ExecutablePlan {
    let mut builder = PlanBuilder::new(LineageId([0x74; 32]));
    builder.plan.header.execution_profile = commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
    let board = Board::new(&mut builder);
    board.handlers(&mut builder);
    board.views(&mut builder);
    builder.finish()
}

mod handlers;
mod views;
