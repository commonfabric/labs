//! A typed builder of function bodies.
//!
//! The builder tracks what the verifier tracks: each value's type, the
//! origins of the references it holds, and which optional or union case a
//! branch has proved. An operation that needs an operand draws an existing
//! value of the right type or produces one, so each instruction it appends
//! is valid where it stands. It records the effects of each operation as it
//! goes, and the finished function declares exactly those.

use std::collections::BTreeSet;

use commonfabric_core_ir::{identity::SiteId, plan::*};
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Profile;

use crate::{
    choices::Choices,
    schema::{self, Schema, Types},
};

/// The verifier's origin bits. The low bits name reference parameters.
const LOCAL: u128 = 1 << 126;
const UNBOUND: u128 = 1 << 127;

/// Nested blocks a body can hold, counting the function's own.
const MAX_FRAMES: usize = 5;
/// Operands produced for the sake of another operand.
const MAX_DEPTH: usize = 3;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tag {
    Unknown,
    Case(u32),
    IsSome(ValueId),
}

#[derive(Clone, Copy)]
struct Slot {
    ty: TypeId,
    origins: u128,
    tag: Tag,
    /// Whether an input of the run contributed to the value.
    observed: bool,
    /// Whether the value is a collection this run created, which it can
    /// change in place.
    owned: bool,
}

struct Frame {
    parameters: Vec<TypeId>,
    slots: Vec<Slot>,
    instructions: Vec<Instruction>,
    result: Option<TypeId>,
    looping: bool,
}

/// A function that later bodies can call.
#[derive(Clone)]
pub struct Helper {
    pub id: FunctionId,
    pub kind: FunctionKind,
    pub parameters: Vec<TypeId>,
    pub result: TypeId,
    pub effects: EffectSummary,
}

/// The library operations a body can call. Records differ between the two
/// interpreters' result representations, so these return scalars or arrays.
pub const LIBRARY: &[Profile] = &[
    Profile::StringConcat,
    Profile::StringLength,
    Profile::StringTrim,
    Profile::StringLess,
    Profile::StringIncludes,
    Profile::StringRepeat,
    Profile::MathMax,
    Profile::MathFloor,
    Profile::NumberParseFloat,
];

/// Every operation a body can hold, with the weight of drawing it.
pub const OPERATIONS: &[(&str, usize)] = &[
    ("Constant", 1),
    ("Not", 1),
    ("BoolEq", 1),
    ("NumberArithmetic", 1),
    ("IntArithmetic", 1),
    ("DecimalArithmetic", 1),
    ("NumberCompare", 1),
    ("IntCompare", 1),
    ("DecimalCompare", 1),
    ("NumberNegate", 1),
    ("IntNegate", 1),
    ("DecimalNegate", 1),
    ("Convert", 1),
    ("Library", 2),
    ("RecordNew", 1),
    ("RecordGet", 2),
    ("RecordWith", 1),
    ("OptionalNone", 1),
    ("OptionalSome", 1),
    ("OptionalIsSome", 1),
    ("OptionalGet", 3),
    ("UnionNew", 1),
    ("UnionTag", 1),
    ("UnionGet", 3),
    ("EnumEq", 1),
    ("ArrayNew", 1),
    ("ArrayLen", 1),
    ("ArrayGet", 2),
    ("ArrayPush", 2),
    ("ArraySet", 1),
    ("ArraySlice", 1),
    ("ArrayConcat", 1),
    ("ArrayPop", 1),
    ("ArrayShift", 1),
    ("ArraySplice", 1),
    ("ArrayReverse", 1),
    ("ArrayFill", 1),
    ("ArraySort", 2),
    ("MapNew", 1),
    ("MapGet", 1),
    ("MapSet", 2),
    ("MapHas", 1),
    ("MapDelete", 1),
    ("MapSize", 1),
    ("MapEntries", 1),
    ("MapClear", 1),
    ("SetNew", 1),
    ("SetAdd", 2),
    ("SetHas", 1),
    ("SetDelete", 1),
    ("SetSize", 1),
    ("SetValues", 1),
    ("SetClear", 1),
    ("RefEq", 1),
    ("RowGet", 4),
    ("RowExists", 3),
    ("FieldGet", 2),
    ("Query", 2),
    ("QueryRef", 1),
    ("TextSearch", 1),
    ("Nearest", 1),
    ("RowProbe", 2),
    ("RowScan", 2),
    ("RowSeek", 2),
    ("RowResolve", 2),
    ("RowCreate", 4),
    ("RowSet", 6),
    ("RowRemove", 3),
    ("RowMoveAfter", 2),
    ("FieldSet", 3),
    ("CollectionRead", 1),
    ("CollectionPointRead", 1),
    ("CollectionAppend", 2),
    ("CollectionInsert", 1),
    ("CollectionMove", 1),
    ("CollectionRemove", 1),
    ("OutputRead", 1),
    ("InstanceCreate", 1),
    ("InstanceCreateRef", 1),
    ("PatternRef", 1),
    ("PatternBind", 1),
    ("LabelMeets", 1),
    ("RequireIntegrity", 1),
    ("PrincipalOf", 1),
    ("ReasonOf", 1),
    ("ReasonIs", 1),
    ("Send", 3),
    ("Enqueue", 3),
    ("Space", 2),
    ("SendMember", 2),
    ("SendVerb", 2),
    ("Context", 2),
    ("ContextNumber", 1),
    ("Null", 1),
    ("Copy", 1),
    ("ToVector", 1),
    ("Distance", 1),
    ("SearchRanks", 2),
    ("Embedding", 1),
    ("BlobType", 1),
    ("BlobSize", 1),
    ("BlobEq", 1),
    ("LocalGet", 2),
    ("LocalSet", 3),
    ("Block", 4),
    ("If", 10),
    ("Switch", 5),
    ("Loop", 5),
    ("Call", 5),
];

/// Operations the generator leaves out, with the reason for each.
pub const LEFT_OUT: &[(&str, &str)] = &[
    (
        "MyRole",
        "Only pure functions can read a viewer role, and the reference \
         interpreter returns a fixed role instead of evaluating it.",
    ),
    (
        "Issue",
        "Only a writer rule's pure projection can hold it, and the reference \
         interpreter returns a fixed record instead of evaluating it.",
    ),
    (
        "Request",
        "Only a pure function can ask for the reply that a demand rule stores, \
         and the reference interpreter stores none, so each request is pending.",
    ),
];

/// Operations that only a handler can run.
const HANDLER_ONLY: &[&str] = &[
    "RowScan",
    "RowSeek",
    "RowCreate",
    "RowSet",
    "RowRemove",
    "RowMoveAfter",
    "FieldSet",
    "CollectionAppend",
    "CollectionInsert",
    "CollectionMove",
    "CollectionRemove",
    "InstanceCreate",
    "InstanceCreateRef",
    "Send",
    "Enqueue",
    "Space",
    "SendMember",
    "SendVerb",
    "Context",
];

/// Builds one function against a schema.
pub struct Builder<'a> {
    pub choices: &'a mut Choices,
    pub schema: &'a mut Schema,
    t: Types,
    kind: FunctionKind,
    parameters: Vec<TypeId>,
    result: TypeId,
    locals: Vec<TypeId>,
    effects: EffectSummary,
    calls: BTreeSet<FunctionId>,
    frames: Vec<Frame>,
    helpers: Vec<Helper>,
    /// The mean number of statements in the function's own block.
    length: usize,
    depth: usize,
    /// Instructions left before the body stops growing.
    budget: usize,
    /// Whether an operand of the current statement depends on an input.
    observed: bool,
}

impl<'a> Builder<'a> {
    /// Starts a function whose parameters are its first values.
    pub fn new(
        choices: &'a mut Choices,
        schema: &'a mut Schema,
        kind: FunctionKind,
        parameters: Vec<TypeId>,
        result: TypeId,
        helpers: Vec<Helper>,
        length: usize,
    ) -> Self {
        let t = schema.types;
        let slots = parameters
            .iter()
            .enumerate()
            .map(|(index, &ty)| Slot {
                ty,
                origins: match &schema.plan.types[ty.0 as usize] {
                    TypeDef::Reference { .. } => 1 << index,
                    _ if holds_reference(&schema.plan.types, ty) => UNBOUND,
                    _ => 0,
                },
                tag: Tag::Unknown,
                observed: true,
                owned: false,
            })
            .collect();
        Self {
            choices,
            schema,
            t,
            kind,
            frames: vec![Frame {
                parameters: parameters.clone(),
                slots,
                instructions: vec![],
                result: None,
                looping: false,
            }],
            parameters,
            result,
            locals: vec![],
            effects: EffectSummary::default(),
            calls: BTreeSet::new(),
            helpers,
            length,
            depth: 0,
            budget: 160,
            observed: false,
        }
    }

    /// Builds the whole body and appends the function to the plan.
    ///
    /// `focus` names an operation the body holds in its own block, before
    /// any other statement.
    pub fn finish(mut self, focus: Option<&str>) -> Helper {
        for ty in [self.t.int, self.t.bool, self.t.ints, self.t.maybe_int] {
            let local = LocalId(self.locals.len() as u32);
            self.locals.push(ty);
            let value = self.leaf(ty).expect("locals have a literal type");
            self.push(Operation::LocalSet { local, value }, None, 0);
        }
        self.project_event();
        if let Some(name) = focus {
            // An operand can be unavailable in one attempt and not the next.
            for _ in 0..8 {
                let before = self.count(name);
                self.emit(name);
                if self.count(name) > before {
                    break;
                }
            }
        }
        self.statements(self.length);
        let exit = match self.choices.below(40) {
            38 if focus.is_none() => match self.need(self.t.text) {
                Some(reason) => Exit::Fault { reason },
                None => Exit::InvalidValue,
            },
            39 if focus.is_none() => Exit::InvalidValue,
            _ => self.return_exit(),
        };
        let frame = self.frames.pop().expect("the function's frame");
        assert!(self.frames.is_empty());
        let body = Block {
            parameters: frame.parameters,
            result: None,
            instructions: frame.instructions,
            exit,
        };
        let id = schema::push_function(
            &mut self.schema.plan,
            self.kind.clone(),
            self.result,
            self.locals,
            body,
            self.effects.clone(),
            self.calls,
        );
        Helper {
            id,
            kind: self.kind,
            parameters: self.parameters,
            result: self.result,
            effects: self.effects,
        }
    }

    fn return_exit(&mut self) -> Exit {
        let value = if self.result == self.t.unit {
            None
        } else {
            Some(self.need(self.result).expect("results have a literal type"))
        };
        Exit::Return { value }
    }

    /// Reads some of the event's fields, so later operands can use them.
    fn project_event(&mut self) {
        for index in 0..self.parameters.len() {
            let ty = self.parameters[index];
            let TypeDef::Row { fields } = &self.schema.plan.types[ty.0 as usize] else {
                continue;
            };
            for (field, ty) in fields.clone() {
                if self.choices.chance(60) {
                    self.project(ValueId(index as u32), field, &ty);
                }
            }
        }
    }

    /// Reads one field of a record held as a value.
    fn project(&mut self, row: ValueId, field: FieldId, ty: &FieldType) -> Option<ValueId> {
        self.observed = true;
        let result = self.field_type(ty);
        let origins = self.slot(row).origins;
        self.push(Operation::RowGet { row, field }, Some(result), origins)
    }

    fn field_type(&mut self, field: &FieldType) -> TypeId {
        if field.optional {
            self.ty(TypeDef::Optional { value: field.ty })
        } else {
            field.ty
        }
    }

    fn ty(&mut self, ty: TypeDef) -> TypeId {
        schema::intern(&mut self.schema.plan.types, ty)
    }

    fn count(&self, name: &str) -> usize {
        self.frames[0]
            .instructions
            .iter()
            .filter(|instruction| crate::coverage::variant(&instruction.operation) == name)
            .count()
    }

    fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("an open frame")
    }

    fn slot(&self, id: ValueId) -> Slot {
        self.frames.last().expect("an open frame").slots[id.0 as usize]
    }

    /// Appends an instruction and returns the value it defines.
    fn push(
        &mut self,
        operation: Operation,
        result: Option<TypeId>,
        origins: u128,
    ) -> Option<ValueId> {
        self.budget = self.budget.saturating_sub(1);
        let tag = match &operation {
            Operation::OptionalSome { .. } => Tag::Case(1),
            Operation::OptionalNone => Tag::Case(0),
            Operation::UnionNew { tag, .. } => Tag::Case(*tag),
            Operation::OptionalIsSome { value } => Tag::IsSome(*value),
            Operation::Copy { value } => self.slot(*value).tag,
            _ => Tag::Unknown,
        };
        let owned = match &operation {
            Operation::ArrayNew { .. }
            | Operation::ArrayConcat { .. }
            | Operation::ArraySlice { .. }
            | Operation::MapNew { .. }
            | Operation::SetNew { .. } => true,
            Operation::ArraySet { array, .. }
            | Operation::ArrayReverse { array }
            | Operation::ArrayFill { array, .. }
            | Operation::ArraySort { array, .. } => self.slot(*array).owned,
            Operation::MapSet { map, .. } | Operation::MapClear { map } => self.slot(*map).owned,
            Operation::SetAdd { set, .. } | Operation::SetClear { set } => self.slot(*set).owned,
            Operation::Copy { value } => self.slot(*value).owned,
            _ => false,
        };
        let slot = result.map(|ty| {
            let origins = match (holds_reference(&self.schema.plan.types, ty), origins) {
                (false, _) => 0,
                (true, 0) => UNBOUND,
                (true, origins) => origins,
            };
            Slot {
                ty,
                origins,
                tag,
                observed: self.observed,
                owned,
            }
        });
        let frame = self.frame();
        frame.instructions.push(Instruction { result, operation });
        let slot = slot?;
        frame.slots.push(slot);
        Some(ValueId(frame.slots.len() as u32 - 1))
    }

    fn statements(&mut self, mean: usize) {
        while self.budget > 0 && self.choices.chance(100 * mean / (mean + 1)) {
            self.statement();
        }
    }

    fn statement(&mut self) {
        self.observed = false;
        let total: usize = OPERATIONS.iter().map(|(_, weight)| weight).sum();
        let mut choice = self.choices.below(total);
        for (name, weight) in OPERATIONS {
            if choice < *weight {
                self.emit(name);
                return;
            }
            choice -= weight;
        }
    }

    // Operands

    /// Finds or produces a value of a type. Values that depend on an input
    /// are preferred, because a constant carries no information.
    fn need(&mut self, ty: TypeId) -> Option<ValueId> {
        self.need_where(ty, |_| true)
            .or_else(|| self.produce(ty))
            .inspect(|value| self.observed |= self.slot(*value).observed)
    }

    fn need_where(&mut self, ty: TypeId, accept: impl Fn(&Slot) -> bool) -> Option<ValueId> {
        let frame = self.frames.last().expect("an open frame");
        let mut known = vec![];
        let mut observed = vec![];
        for (index, slot) in frame.slots.iter().enumerate() {
            if slot.ty == ty && accept(slot) {
                known.push(ValueId(index as u32));
                if slot.observed {
                    observed.push(ValueId(index as u32));
                }
            }
        }
        if known.is_empty() || (self.depth < MAX_DEPTH && self.choices.chance(20)) {
            return None;
        }
        let from = if !observed.is_empty() && !self.choices.chance(25) {
            &observed
        } else {
            &known
        };
        let value = *self.choices.pick(from);
        self.observed |= self.slot(value).observed;
        Some(value)
    }

    fn produce(&mut self, ty: TypeId) -> Option<ValueId> {
        let options = self.producers(ty);
        if self.depth < MAX_DEPTH && self.budget > 0 && !options.is_empty() {
            // The first choice is the plain value.
            let choice = self.choices.below(options.len() + 1);
            if choice > 0 {
                self.depth += 1;
                let value = self.emit(options[choice - 1]);
                self.depth -= 1;
                if let Some(value) = value
                    && self.slot(value).ty == ty
                {
                    return Some(value);
                }
            }
        }
        self.leaf(ty)
    }

    /// Operations whose result can have the type.
    fn producers(&self, ty: TypeId) -> &'static [&'static str] {
        let t = &self.t;
        match ty {
            ty if ty == t.bool => &[
                "Not",
                "BoolEq",
                "IntCompare",
                "NumberCompare",
                "RowExists",
                "RowGet",
                "OptionalIsSome",
                "RefEq",
                "SetHas",
                "RowProbe",
                "LabelMeets",
                "FieldGet",
            ],
            ty if ty == t.int => &[
                "IntArithmetic",
                "ArrayLen",
                "RecordGet",
                "RowGet",
                "FieldGet",
                "UnionTag",
                "ArrayPush",
                "SetSize",
                "MapSize",
                "Call",
                "LocalGet",
            ],
            ty if ty == t.number => &["NumberArithmetic", "RowGet", "Distance", "Library"],
            ty if ty == t.text => &["Library", "BlobType", "RowGet"],
            ty if ty == t.ints => &[
                "ArrayNew",
                "ArraySlice",
                "SetValues",
                "RowGet",
                "ArrayConcat",
            ],
            ty if ty == t.pair => &["RecordNew", "RecordWith", "RowGet"],
            ty if ty == t.maybe_int => {
                &["ArrayPop", "ArrayShift", "MapGet", "OptionalSome", "RowGet"]
            }
            ty if ty == t.vector => &["ToVector"],
            ty if ty == t.time => &["Context"],
            ty if ty == t.principal => &["Context", "RowGet"],
            ty if ty == t.map => &["MapSet"],
            ty if ty == t.set => &["SetAdd"],
            ty if ty == t.item_ref => &["RowCreate", "RowResolve", "ArrayGet"],
            ty if ty == t.item_refs => &["RowScan", "RowSeek"],
            ty if ty == t.items => &["Query", "OutputRead", "QueryRef"],
            ty if ty == t.occurrence_ref => &["CollectionAppend"],
            _ => &[],
        }
    }

    /// Produces the simplest value of a type, where the frame can hold one.
    fn leaf(&mut self, ty: TypeId) -> Option<ValueId> {
        if let Some(literal) = self.literal(ty) {
            return self.constant(ty, literal);
        }
        let t = self.t;
        if ty == t.map {
            self.push(Operation::MapNew { entries: vec![] }, Some(ty), 0)
        } else if ty == t.set {
            self.push(Operation::SetNew { values: vec![] }, Some(ty), 0)
        } else if ty == t.principal {
            self.context(ContextValue::Principal)
        } else if ty == t.pattern_open {
            self.pattern()
        } else if ty == t.item_refs {
            self.scan()
        } else if ty == t.item {
            self.item_record()
        } else if ty == t.item_ref {
            self.create(schema::ITEMS)
        } else {
            None
        }
    }

    fn constant(&mut self, ty: TypeId, value: Literal) -> Option<ValueId> {
        let constant = Constant::Value { ty, value };
        let constants = &mut self.schema.plan.constants;
        let index = constants
            .iter()
            .position(|known| *known == constant)
            .unwrap_or_else(|| {
                constants.push(constant);
                constants.len() - 1
            });
        self.push(
            Operation::Constant {
                constant: ConstantId(index as u32),
            },
            Some(ty),
            0,
        )
    }

    fn literal(&mut self, ty: TypeId) -> Option<Literal> {
        literal(self.choices, &self.schema.plan.types, ty)
    }
}

/// Generates a literal of a type, where the type has literals.
pub(crate) fn literal(choices: &mut Choices, types: &[TypeDef], ty: TypeId) -> Option<Literal> {
    const INTS: [i64; 8] = [0, 1, 2, 3, -1, 4, 9, i64::MAX];
    const NUMBERS: [f64; 7] = [0.0, 1.0, 2.0, 0.5, -3.0, f64::NAN, 1e300];
    const TEXTS: [&str; 5] = ["", "a", "ab", "b a", "7"];
    Some(match &types[ty.0 as usize] {
        TypeDef::Null => Literal::Null,
        TypeDef::Bool => Literal::Bool {
            value: choices.below(2) == 1,
        },
        TypeDef::Int => Literal::Int {
            value: *choices.pick(&INTS),
        },
        TypeDef::Number => Literal::Number {
            value: Number::new(*choices.pick(&NUMBERS)),
        },
        TypeDef::Decimal { scale } => Literal::Decimal {
            coefficient: *choices.pick(&INTS),
            scale: *scale,
        },
        TypeDef::String => Literal::String {
            value: (*choices.pick(&TEXTS)).into(),
        },
        TypeDef::Time => Literal::Time {
            ticks: choices.below(4) as i64,
        },
        TypeDef::Date => Literal::Date {
            days: choices.below(4) as i64,
        },
        TypeDef::Enum { .. } => Literal::Enum {
            tag: choices.below(2) as u32,
        },
        TypeDef::Array { element } => {
            let length = choices.below(4);
            // An unsupported element type has no literal at any length.
            literal(choices, types, *element)?;
            Literal::Array {
                elements: (0..length)
                    .map(|_| literal(choices, types, *element))
                    .collect::<Option<_>>()?,
            }
        }
        TypeDef::Optional { value } => {
            let inner = literal(choices, types, *value)?;
            if choices.chance(60) {
                Literal::Some {
                    value: Box::new(inner),
                }
            } else {
                Literal::None
            }
        }
        TypeDef::Union { cases } => {
            let tag = choices.below(cases.len()) as u32;
            Literal::Union {
                tag,
                payload: Box::new(literal(choices, types, cases[&tag])?),
            }
        }
        TypeDef::Record { fields } => Literal::Record {
            fields: fields
                .iter()
                .map(|(&field, ty)| {
                    Some(LiteralField {
                        field,
                        value: literal(choices, types, ty.ty)?,
                    })
                })
                .collect::<Option<_>>()?,
        },
        TypeDef::Vector {
            source: VectorSource::Numbers,
        } => Literal::Vector {
            origin: VectorOrigin::Numbers,
            components: (0..2)
                .map(|_| Component::new(choices.below(4) as f32).expect("a finite component"))
                .collect(),
        },
        _ => return None,
    })
}

impl Builder<'_> {
    // References

    /// Finds or produces a reference whose origin the verifier can follow.
    fn bound(&mut self, ty: TypeId) -> Option<ValueId> {
        if let Some(value) = self.need_where(ty, |slot| slot.origins & UNBOUND == 0) {
            return Some(value);
        }
        if let Some(value) = self.need_where(ty, |_| true) {
            if self.slot(value).origins & UNBOUND == 0 {
                return Some(value);
            }
            return self.resolve(value);
        }
        if ty == self.t.item_ref && self.kind == FunctionKind::Handler {
            if self.choices.chance(50) {
                let refs = self.scan()?;
                return self.first_of(refs);
            }
            return self.create(schema::ITEMS);
        }
        None
    }

    /// Finds a parameter's reference where its origin is still known.
    fn binding(&mut self, ty: TypeId) -> Option<ValueId> {
        let frame = self.frames.last().expect("an open frame");
        let index = frame
            .slots
            .iter()
            .position(|slot| slot.ty == ty && slot.origins & (UNBOUND | LOCAL) == 0)?;
        self.observed = true;
        Some(ValueId(index as u32))
    }

    fn relation(&self, row_ref: TypeId) -> Option<RelationId> {
        match row_ref {
            ty if ty == self.t.item_ref => Some(schema::ITEMS),
            ty if ty == self.t.signed_ref => Some(schema::SIGNED),
            _ => None,
        }
    }

    /// Returns the origins of a row reference that are such references too.
    fn row_parameters(&self, row: ValueId) -> u128 {
        let slot = self.slot(row);
        let mut origins = 0;
        for (index, ty) in self.parameters.iter().enumerate() {
            if *ty == slot.ty {
                origins |= slot.origins & (1 << index);
            }
        }
        origins
    }

    /// Checks that a reference names a row and records the reads it implies.
    fn resolve(&mut self, row: ValueId) -> Option<ValueId> {
        let slot = self.slot(row);
        let relation = self.relation(slot.ty)?;
        self.effects.reads.relations.insert(relation);
        let mut resolved = slot.origins & LOCAL | self.row_parameters(row);
        if slot.origins & UNBOUND != 0 || resolved == 0 {
            resolved |= LOCAL;
        }
        self.push(
            Operation::RowResolve { relation, row },
            Some(slot.ty),
            resolved,
        )
    }

    fn scan(&mut self) -> Option<ValueId> {
        if self.kind == FunctionKind::Pure {
            return None;
        }
        self.effects.reads.relations.insert(schema::ITEMS);
        self.observed = true;
        self.push(
            Operation::RowScan {
                relation: schema::ITEMS,
            },
            Some(self.t.item_refs),
            LOCAL,
        )
    }

    fn first_of(&mut self, refs: ValueId) -> Option<ValueId> {
        let index = self.index()?;
        let origins = self.slot(refs).origins;
        self.push(
            Operation::ArrayGet {
                array: refs,
                index,
                out_of_range: OutOfRange::Fault,
            },
            Some(self.t.item_ref),
            origins,
        )
    }

    /// Records a field access through a reference with known origins.
    fn access(&mut self, origins: u128, relation: RelationId, field: FieldId, write: bool) {
        for index in 0..self.parameters.len() {
            if origins & (1 << index) != 0 {
                let uses = if write {
                    &mut self.effects.writes_through_parameters
                } else {
                    &mut self.effects.reads.through_parameters
                };
                uses.entry(ParameterId(index as u32))
                    .or_default()
                    .insert(field);
            }
        }
        if origins & LOCAL != 0 {
            let field = FieldUse { relation, field };
            if write {
                self.effects.writes.insert(field);
            } else {
                self.effects.reads.relations.insert(relation);
                self.effects.reads.fields.insert(field);
            }
        }
    }

    /// Records a read through a collection, query or output binding.
    fn bound_read(&mut self, binding: ValueId, relation: RelationId) {
        self.effects.reads.relations.insert(relation);
        let origins = self.slot(binding).origins;
        for (index, input) in self.schema.state.inputs().into_iter().enumerate() {
            if origins & (1 << (index + 1)) != 0 {
                self.effects.reads.inputs.insert(input);
            }
        }
    }

    // Records and rows

    fn item_record(&mut self) -> Option<ValueId> {
        self.record_of(self.t.item)
    }

    /// Builds a complete record of a record or row type.
    fn record_of(&mut self, ty: TypeId) -> Option<ValueId> {
        let fields: Vec<(u32, FieldType)> = match &self.schema.plan.types[ty.0 as usize] {
            TypeDef::Record { fields } => fields.iter().map(|(id, ty)| (*id, ty.clone())).collect(),
            TypeDef::Row { fields } => fields.iter().map(|(id, ty)| (id.0, ty.clone())).collect(),
            _ => return None,
        };
        let mut entries = vec![];
        let mut origins = 0;
        self.depth += 1;
        for (field, definition) in fields {
            let value = if definition.optional {
                if !self.choices.chance(40) {
                    continue;
                }
                let optional = self.ty(TypeDef::Optional {
                    value: definition.ty,
                });
                let wanted = if self.choices.chance(50) {
                    optional
                } else {
                    definition.ty
                };
                self.need(wanted)
            } else {
                self.need(definition.ty)
            };
            let value = match value {
                Some(value) => value,
                None if definition.optional => continue,
                None => {
                    self.depth -= 1;
                    return None;
                }
            };
            origins |= self.slot(value).origins;
            entries.push(RecordEntry { field, value });
        }
        self.depth -= 1;
        self.push(Operation::RecordNew { fields: entries }, Some(ty), origins)
    }

    fn create(&mut self, relation: RelationId) -> Option<ValueId> {
        if self.kind == FunctionKind::Pure {
            return None;
        }
        let (row, reference) = if relation == schema::ITEMS {
            (self.t.item, self.t.item_ref)
        } else {
            (self.t.signed, self.t.signed_ref)
        };
        let record = self.record_of(row)?;
        self.effects.creates.insert(relation);
        // Two creations can share a site, which draws successive ordinals.
        let site = SiteId([10 + self.choices.below(3) as u8; 32]);
        self.push(
            Operation::RowCreate {
                relation,
                site,
                record,
            },
            Some(reference),
            LOCAL,
        )
    }

    /// Chooses a field of a row type and the type a read of it yields.
    fn choose_field(&mut self, row: TypeId) -> (FieldId, FieldType) {
        let TypeDef::Row { fields } = &self.schema.plan.types[row.0 as usize] else {
            unreachable!("a row type")
        };
        let fields: Vec<_> = fields.iter().map(|(id, ty)| (*id, ty.clone())).collect();
        self.choices.pick(&fields).clone()
    }

    fn context(&mut self, value: ContextValue) -> Option<ValueId> {
        if self.kind == FunctionKind::Pure {
            return None;
        }
        self.effects.context.insert(value.clone());
        let ty = match value {
            ContextValue::Time => self.t.time,
            ContextValue::Random => self.t.number,
            ContextValue::Owner => self.t.item_ref,
            ContextValue::Principal | ContextValue::SessionKey => self.t.principal,
        };
        self.observed = true;
        self.push(Operation::Context { value }, Some(ty), 0)
    }

    fn pattern(&mut self) -> Option<ValueId> {
        self.push(
            Operation::PatternRef {
                sub_plan: schema::CHILD,
            },
            Some(self.t.pattern_open),
            0,
        )
    }

    // Blocks

    /// Chooses the values a nested block receives.
    fn captures(&mut self) -> Vec<ValueId> {
        let slots = self.frames.last().expect("an open frame").slots.clone();
        let mut captured = vec![];
        for (index, slot) in slots.iter().enumerate() {
            let likely = match self.schema.plan.types[slot.ty.0 as usize] {
                TypeDef::Reference { .. } | TypeDef::Blob => 70,
                _ if slot.observed => 45,
                _ => 15,
            };
            if self.choices.chance(likely) {
                captured.push(ValueId(index as u32));
            }
        }
        captured
    }

    fn can_nest(&self) -> bool {
        self.frames.len() < MAX_FRAMES && self.budget > 8
    }

    fn block_result(&mut self) -> Option<TypeId> {
        let t = self.t;
        *self.choices.pick(&[
            None,
            Some(t.int),
            Some(t.bool),
            Some(t.maybe_int),
            Some(t.ints),
            Some(t.text),
        ])
    }

    /// Runs `inside` in a nested block and closes it with a generated exit.
    fn nested(
        &mut self,
        slots: Vec<Slot>,
        result: Option<TypeId>,
        looping: bool,
        inside: impl FnOnce(&mut Self),
        exit: impl FnOnce(&mut Self) -> Exit,
    ) -> Block {
        let depth = std::mem::take(&mut self.depth);
        self.frames.push(Frame {
            parameters: slots.iter().map(|slot| slot.ty).collect(),
            slots,
            instructions: vec![],
            result,
            looping,
        });
        inside(self);
        let exit = exit(self);
        self.depth = depth;
        let frame = self.frames.pop().expect("the nested frame");
        Block {
            parameters: frame.parameters,
            result: frame.result,
            instructions: frame.instructions,
            exit,
        }
    }

    /// Builds an arm. `refined` names a value whose case the arm proves.
    fn arm(
        &mut self,
        result: Option<TypeId>,
        refined: Option<(ValueId, u32)>,
        inside: impl FnOnce(&mut Self, Option<ValueId>),
    ) -> Arm {
        let mut arguments = self.captures();
        if let Some((value, _)) = refined
            && !arguments.contains(&value)
        {
            arguments.insert(0, value);
        }
        let mut position = None;
        let slots = arguments
            .iter()
            .enumerate()
            .map(|(index, &value)| {
                let mut slot = self.slot(value);
                match refined {
                    Some((source, case)) if source == value => {
                        slot.tag = Tag::Case(case);
                        position = Some(ValueId(index as u32));
                    }
                    _ if matches!(slot.tag, Tag::IsSome(_)) => slot.tag = Tag::Unknown,
                    _ => {}
                }
                slot
            })
            .collect();
        let body = self.nested(
            slots,
            result,
            false,
            |inner| {
                inside(inner, position);
                inner.statements(2);
            },
            Self::arm_exit,
        );
        Arm { arguments, body }
    }

    /// Leaves an arm by falling through, branching, returning or faulting.
    fn arm_exit(&mut self) -> Exit {
        match self.choices.below(40) {
            0..=24 => {
                let value = self.exit_value(0);
                Exit::Yield { value }
            }
            25..=30 => Exit::Branch {
                target: self.leave(),
            },
            31..=33 => {
                let yes = self.leave();
                let no = self.leave();
                match self.need(self.t.bool) {
                    Some(condition) => Exit::BranchIf { condition, yes, no },
                    None => Exit::Branch { target: yes },
                }
            }
            34..=37 => self.return_exit(),
            38 => match self.need(self.t.text) {
                Some(reason) => Exit::Fault { reason },
                None => Exit::InvalidValue,
            },
            _ => Exit::InvalidValue,
        }
    }

    /// Produces the value an exit passes to the frame `depth` levels up.
    fn exit_value(&mut self, depth: usize) -> Option<ValueId> {
        let ty = self.frames[self.frames.len() - 1 - depth].result?;
        Some(self.need(ty).expect("block results have a literal type"))
    }

    /// Chooses an enclosing block, never the function's own, to leave or to
    /// repeat.
    fn leave(&mut self) -> Branch {
        let depth = self.choices.below(self.frames.len() - 1);
        let target = &self.frames[self.frames.len() - 1 - depth];
        if target.looping && self.choices.chance(50) {
            let parameters = target.parameters.clone();
            if let Some(arguments) = self.repeat(&parameters) {
                return Branch {
                    depth: depth as u32,
                    kind: BranchKind::Continue,
                    arguments,
                };
            }
        }
        Branch {
            depth: depth as u32,
            kind: BranchKind::Leave,
            arguments: self.exit_value(depth).into_iter().collect(),
        }
    }

    /// Produces the next iteration's values.
    fn repeat(&mut self, parameters: &[TypeId]) -> Option<Vec<ValueId>> {
        parameters.iter().map(|&ty| self.need(ty)).collect()
    }

    /// Builds a loop that counts its iterations up to a bound it receives.
    fn looping(&mut self) -> Option<ValueId> {
        let t = self.t;
        let start = self.constant(t.int, Literal::Int { value: 0 })?;
        let bound = if self.choices.chance(60) {
            self.need(t.int)?
        } else {
            let value = 1 + self.choices.below(3) as i64;
            self.constant(t.int, Literal::Int { value })?
        };
        let result = self.block_result();
        let mut initial = vec![start, bound];
        initial.extend(self.captures());
        let parameters = self
            .parameters
            .iter()
            .enumerate()
            .filter(|(_, ty)| holds_reference(&self.schema.plan.types, **ty))
            .map(|(index, ty)| match self.schema.plan.types[ty.0 as usize] {
                TypeDef::Reference { .. } => 1 << index,
                _ => UNBOUND,
            })
            .fold(0, |bits, origin: u128| bits | origin);
        let slots: Vec<_> = initial
            .iter()
            .map(|&value| {
                let mut slot = self.slot(value);
                slot.tag = Tag::Unknown;
                slot.observed = true;
                if slot.origins != 0 {
                    // Any iteration can pass a reference from anywhere.
                    slot.origins |= parameters | UNBOUND;
                }
                slot
            })
            .collect();
        let types: Vec<_> = slots.iter().map(|slot| slot.ty).collect();
        let body = self.nested(
            slots,
            result,
            true,
            |inner| inner.statements(2),
            |inner| {
                let one = inner
                    .constant(t.int, Literal::Int { value: 1 })
                    .expect("an integer constant");
                let next = inner
                    .push(
                        Operation::IntArithmetic {
                            op: Arithmetic::Add,
                            left: ValueId(0),
                            right: one,
                        },
                        Some(t.int),
                        0,
                    )
                    .expect("a sum");
                let condition = inner
                    .push(
                        Operation::IntCompare {
                            op: Comparison::Less,
                            left: next,
                            right: ValueId(1),
                        },
                        Some(t.bool),
                        0,
                    )
                    .expect("a comparison");
                let mut arguments = vec![next, ValueId(1)];
                for (index, &ty) in types.iter().enumerate().skip(2) {
                    let changed = inner
                        .choices
                        .chance(40)
                        .then(|| inner.need_where(ty, |_| true));
                    arguments.push(changed.flatten().unwrap_or(ValueId(index as u32)));
                }
                let value = inner.exit_value(0);
                Exit::BranchIf {
                    condition,
                    yes: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments,
                    },
                    no: Branch {
                        depth: 0,
                        kind: BranchKind::Leave,
                        arguments: value.into_iter().collect(),
                    },
                }
            },
        );
        self.push(
            Operation::Loop {
                initial,
                body: Box::new(body),
            },
            result,
            0,
        )
    }

    /// Calls an earlier function and takes on the effects of the call.
    fn call(&mut self) -> Option<ValueId> {
        let callable: Vec<_> = self
            .helpers
            .iter()
            .filter(|helper| {
                helper.kind == FunctionKind::Pure || self.kind == FunctionKind::Handler
            })
            .cloned()
            .collect();
        if callable.is_empty() {
            return None;
        }
        let helper = self.choices.pick(&callable).clone();
        let mut arguments = vec![];
        for &ty in &helper.parameters {
            let reference = matches!(
                self.schema.plan.types[ty.0 as usize],
                TypeDef::Reference { .. }
            );
            arguments.push(if reference {
                self.bound(ty)?
            } else {
                self.need(ty)?
            });
        }
        let effects = helper.effects;
        for (write, uses) in [
            (false, &effects.reads.through_parameters),
            (true, &effects.writes_through_parameters),
        ] {
            for (parameter, fields) in uses {
                let index = parameter.0 as usize;
                let origins = self.slot(arguments[index]).origins;
                let relation = self.relation(helper.parameters[index])?;
                for &field in fields {
                    self.access(origins, relation, field, write);
                }
            }
        }
        let own = &mut self.effects;
        own.reads.relations.extend(effects.reads.relations);
        own.reads.fields.extend(effects.reads.fields);
        own.reads.queries.extend(effects.reads.queries);
        own.writes.extend(effects.writes);
        own.creates.extend(effects.creates);
        own.creates_instances.extend(effects.creates_instances);
        own.removes.extend(effects.removes);
        own.sends.extend(effects.sends);
        own.effects.extend(effects.effects);
        own.context.extend(effects.context);
        self.calls.insert(helper.id);
        self.observed = true;
        let result = (helper.result != self.t.unit).then_some(helper.result);
        self.push(
            Operation::Call {
                function: helper.id,
                arguments,
            },
            result,
            0,
        )
    }

    // Operations

    /// Appends an operation with operands of the types it requires.
    ///
    /// Returns the value it defines. The result is `None` for an operation
    /// that defines none, and where the frame has no suitable operand, in
    /// which case nothing beyond some operands was appended.
    fn emit(&mut self, name: &str) -> Option<ValueId> {
        use Operation::*;
        if self.kind == FunctionKind::Pure && HANDLER_ONLY.contains(&name) {
            return None;
        }
        let t = self.t;
        match name {
            "Constant" => {
                let ty = *self.choices.pick(&[
                    t.int,
                    t.bool,
                    t.number,
                    t.text,
                    t.decimal,
                    t.time,
                    t.date,
                    t.choice,
                    t.ints,
                    t.texts,
                    t.pair,
                    t.either,
                    t.nullable,
                    t.maybe_int,
                    t.vector,
                ]);
                self.leaf(ty)
            }
            "Not" => {
                let value = self.need(t.bool)?;
                self.push(Not { value }, Some(t.bool), 0)
            }
            "BoolEq" => {
                let (left, right) = (self.need(t.bool)?, self.need(t.bool)?);
                self.push(BoolEq { left, right }, Some(t.bool), 0)
            }
            "NumberArithmetic" => {
                let op = self.arithmetic(6);
                let (left, right) = (self.need(t.number)?, self.need(t.number)?);
                self.push(NumberArithmetic { op, left, right }, Some(t.number), 0)
            }
            "IntArithmetic" => {
                let op = self.arithmetic(5);
                let (left, right) = (self.need(t.int)?, self.need(t.int)?);
                self.push(IntArithmetic { op, left, right }, Some(t.int), 0)
            }
            "DecimalArithmetic" => {
                let op = self.arithmetic(4);
                let (left, right) = (self.need(t.decimal)?, self.need(t.decimal)?);
                let scale = if op == Arithmetic::Multiply { 4 } else { 2 };
                let rounding = (op == Arithmetic::Divide).then(|| {
                    self.choices
                        .pick(&[Rounding::TowardZero, Rounding::HalfEven])
                        .clone()
                });
                let ty = self.ty(TypeDef::Decimal { scale });
                self.push(
                    DecimalArithmetic {
                        op,
                        left,
                        right,
                        scale,
                        rounding,
                    },
                    Some(ty),
                    0,
                )
            }
            "NumberCompare" => {
                let op = self.comparison();
                let (left, right) = (self.need(t.number)?, self.need(t.number)?);
                self.push(NumberCompare { op, left, right }, Some(t.bool), 0)
            }
            "IntCompare" => {
                let op = self.comparison();
                let (left, right) = (self.need(t.int)?, self.need(t.int)?);
                self.push(IntCompare { op, left, right }, Some(t.bool), 0)
            }
            "DecimalCompare" => {
                let op = self.comparison();
                let (left, right) = (self.need(t.decimal)?, self.need(t.decimal)?);
                self.push(DecimalCompare { op, left, right }, Some(t.bool), 0)
            }
            "NumberNegate" => {
                let value = self.need(t.number)?;
                self.push(NumberNegate { value }, Some(t.number), 0)
            }
            "IntNegate" => {
                let value = self.need(t.int)?;
                self.push(IntNegate { value }, Some(t.int), 0)
            }
            "DecimalNegate" => {
                let value = self.need(t.decimal)?;
                self.push(DecimalNegate { value }, Some(t.decimal), 0)
            }
            "Convert" => {
                let numeric = [
                    (NumericType::Number, t.number),
                    (NumericType::Int, t.int),
                    (NumericType::Decimal { scale: 2 }, t.decimal),
                ];
                let (from, source) = self.choices.pick(&numeric).clone();
                let (to, target) = self.choices.pick(&numeric).clone();
                let loss = if self.choices.chance(70) {
                    ConversionLoss::Round {
                        rounding: Rounding::HalfEven,
                    }
                } else {
                    ConversionLoss::Fault
                };
                let value = self.need(source)?;
                self.push(
                    Convert {
                        from,
                        to,
                        value,
                        loss,
                    },
                    Some(target),
                    0,
                )
            }
            "Library" => self.library(),
            "RecordNew" => self.record_of(t.pair),
            "RecordGet" => {
                let records = [t.pair, t.response];
                let ty = *self.choices.pick(&records);
                let record = self
                    .need_where(ty, |_| true)
                    .or_else(|| self.need(t.pair))?;
                let ty = self.slot(record).ty;
                let TypeDef::Record { fields } = &self.schema.plan.types[ty.0 as usize] else {
                    unreachable!("a record type")
                };
                let fields: Vec<_> = fields.iter().map(|(id, ty)| (*id, ty.clone())).collect();
                let (field, definition) = self.choices.pick(&fields).clone();
                let result = self.field_type(&definition);
                self.push(RecordGet { record, field }, Some(result), 0)
            }
            "RecordWith" => {
                let record = self.need(t.pair)?;
                let (field, ty) = *self.choices.pick(&[(0, t.int), (1, t.bool)]);
                let value = self.need(ty)?;
                self.push(
                    RecordWith {
                        record,
                        fields: vec![RecordEntry { field, value }],
                    },
                    Some(t.pair),
                    0,
                )
            }
            "OptionalNone" => {
                let ty = *self.choices.pick(&[t.maybe_int, t.maybe_text]);
                self.push(OptionalNone, Some(ty), 0)
            }
            "OptionalSome" => {
                let value = self.need(t.int)?;
                self.push(OptionalSome { value }, Some(t.maybe_int), 0)
            }
            "OptionalIsSome" => {
                let value = self.optional()?;
                self.push(OptionalIsSome { value }, Some(t.bool), 0)
            }
            "OptionalGet" => self.optional_get(),
            "UnionNew" => {
                let (union, cases) = self.union();
                let tag = self.choices.below(2);
                let value = self.need(cases[tag])?;
                let tag = tag as u32;
                self.push(UnionNew { tag, value }, Some(union), 0)
            }
            "UnionTag" => {
                let (union, _) = self.union();
                let value = self.need(union)?;
                self.push(UnionTag { value }, Some(t.int), 0)
            }
            "UnionGet" => self.union_get(),
            "EnumEq" => {
                let (left, right) = (self.need(t.choice)?, self.need(t.choice)?);
                self.push(EnumEq { left, right }, Some(t.bool), 0)
            }
            "ArrayNew" => {
                let (ty, element) = *self.choices.pick(&[
                    (t.ints, t.int),
                    (t.numbers, t.number),
                    (t.texts, t.text),
                    (t.text_keys, t.texts),
                    (t.vectors, t.vector),
                ]);
                let elements = (0..self.choices.below(4))
                    .map(|_| self.need(element))
                    .collect::<Option<_>>()?;
                self.push(ArrayNew { elements }, Some(ty), 0)
            }
            "ArrayLen" => {
                let ty =
                    *self
                        .choices
                        .pick(&[t.ints, t.numbers, t.item_refs, t.items, t.occurrences]);
                let array = self
                    .need_where(ty, |_| true)
                    .or_else(|| self.need(t.ints))?;
                self.push(ArrayLen { array }, Some(t.int), 0)
            }
            "ArrayGet" => self.array_get(),
            "ArrayPush" => {
                let (array, value) = (self.owned(t.ints)?, self.need(t.int)?);
                self.push(ArrayPush { array, value }, Some(t.int), 0)
            }
            "ArraySet" => {
                let array = self.owned(t.ints)?;
                let (index, value) = (self.index()?, self.need(t.int)?);
                self.push(
                    ArraySet {
                        array,
                        index,
                        value,
                    },
                    Some(t.ints),
                    0,
                )
            }
            "ArraySlice" => {
                let array = self.need(t.ints)?;
                let start = self.index()?;
                let end = self.maybe_int()?;
                self.push(ArraySlice { array, start, end }, Some(t.ints), 0)
            }
            "ArrayConcat" => {
                let arrays = (0..1 + self.choices.below(2))
                    .map(|_| self.need(t.ints))
                    .collect::<Option<_>>()?;
                self.push(ArrayConcat { arrays }, Some(t.ints), 0)
            }
            "ArrayPop" => {
                let array = self.owned(t.ints)?;
                self.push(ArrayPop { array }, Some(t.maybe_int), 0)
            }
            "ArrayShift" => {
                let array = self.owned(t.ints)?;
                self.push(ArrayShift { array }, Some(t.maybe_int), 0)
            }
            "ArraySplice" => {
                let array = self.owned(t.ints)?;
                let (start, delete) = (self.index()?, self.index()?);
                let insert = (0..self.choices.below(3))
                    .map(|_| self.need(t.int))
                    .collect::<Option<_>>()?;
                self.push(
                    ArraySplice {
                        array,
                        start,
                        delete,
                        insert,
                    },
                    Some(t.ints),
                    0,
                )
            }
            "ArrayReverse" => {
                let array = self.owned(t.ints)?;
                self.push(ArrayReverse { array }, Some(t.ints), 0)
            }
            "ArrayFill" => {
                let array = self.owned(t.ints)?;
                let (value, start) = (self.need(t.int)?, self.index()?);
                let end = self.maybe_int()?;
                self.push(
                    ArrayFill {
                        array,
                        value,
                        start,
                        end,
                    },
                    Some(t.ints),
                    0,
                )
            }
            "ArraySort" => {
                let (ty, compare, captures) = if self.choices.below(2) == 0 {
                    let direction = self.need(t.int)?;
                    (t.ints, self.schema.compare_by, vec![direction])
                } else {
                    (t.numbers, self.schema.compare, vec![])
                };
                let array = self.owned(ty)?;
                self.calls.insert(compare);
                self.push(
                    ArraySort {
                        array,
                        compare,
                        captures,
                    },
                    Some(ty),
                    0,
                )
            }
            "MapNew" => {
                let entries = (0..self.choices.below(3))
                    .map(|_| {
                        Some(MapEntry {
                            key: self.need(t.int)?,
                            value: self.need(t.int)?,
                        })
                    })
                    .collect::<Option<_>>()?;
                self.push(MapNew { entries }, Some(t.map), 0)
            }
            "MapGet" => {
                let (map, key) = (self.need(t.map)?, self.need(t.int)?);
                self.push(MapGet { map, key }, Some(t.maybe_int), 0)
            }
            "MapSet" => {
                let map = self.need(t.map)?;
                let (key, value) = (self.need(t.int)?, self.need(t.int)?);
                self.push(MapSet { map, key, value }, Some(t.map), 0)
            }
            "MapHas" => {
                let (map, key) = (self.need(t.map)?, self.need(t.int)?);
                self.push(MapHas { map, key }, Some(t.bool), 0)
            }
            "MapDelete" => {
                let (map, key) = (self.need(t.map)?, self.need(t.int)?);
                self.push(MapDelete { map, key }, Some(t.bool), 0)
            }
            "MapSize" => {
                let map = self.need(t.map)?;
                self.push(MapSize { map }, Some(t.int), 0)
            }
            "MapEntries" => {
                let map = self.need(t.map)?;
                self.push(MapEntries { map }, Some(t.entries), 0)
            }
            "MapClear" => {
                let map = self.need(t.map)?;
                self.push(MapClear { map }, Some(t.map), 0)
            }
            "SetNew" => {
                let values = (0..self.choices.below(3))
                    .map(|_| self.need(t.int))
                    .collect::<Option<_>>()?;
                self.push(SetNew { values }, Some(t.set), 0)
            }
            "SetAdd" => {
                let (set, value) = (self.need(t.set)?, self.need(t.int)?);
                self.push(SetAdd { set, value }, Some(t.set), 0)
            }
            "SetHas" => {
                let (set, value) = (self.need(t.set)?, self.need(t.int)?);
                self.push(SetHas { set, value }, Some(t.bool), 0)
            }
            "SetDelete" => {
                let (set, value) = (self.need(t.set)?, self.need(t.int)?);
                self.push(SetDelete { set, value }, Some(t.bool), 0)
            }
            "SetSize" => {
                let set = self.need(t.set)?;
                self.push(SetSize { set }, Some(t.int), 0)
            }
            "SetValues" => {
                let set = self.need(t.set)?;
                self.push(SetValues { set }, Some(t.ints), 0)
            }
            "SetClear" => {
                let set = self.need(t.set)?;
                self.push(SetClear { set }, Some(t.set), 0)
            }
            "RefEq" => {
                let (left, right) = (self.need(t.item_ref)?, self.need(t.item_ref)?);
                self.push(RefEq { left, right }, Some(t.bool), 0)
            }
            "RowGet" => self.row_get(),
            "RowExists" => {
                let (row, relation) = self.any_row()?;
                self.effects.reads.relations.insert(relation);
                self.observed = true;
                self.push(RowExists { row }, Some(t.bool), 0)
            }
            "FieldGet" => {
                let (ty, field, result) = *self.choices.pick(&[
                    (t.writable, schema::COUNT, t.int),
                    (t.readable, schema::DONE, t.bool),
                ]);
                let reference = self.binding(ty)?;
                let origins = self.slot(reference).origins;
                self.access(origins, schema::ITEMS, field, false);
                self.push(FieldGet { reference }, Some(result), 0)
            }
            "FieldSet" => {
                let reference = self.binding(t.writable)?;
                let value = self.need(t.int)?;
                let origins = self.slot(reference).origins;
                self.access(origins, schema::ITEMS, schema::COUNT, true);
                self.push(FieldSet { reference, value }, None, 0)
            }
            "Query" => {
                let query = *self.choices.pick(&[schema::SCAN, schema::FILTERED]);
                let (cardinality, ty) = self.cardinality();
                self.reads_query(query);
                self.push(
                    Query {
                        query,
                        arguments: vec![],
                        cardinality,
                    },
                    Some(ty),
                    UNBOUND,
                )
            }
            "QueryRef" => {
                let reference = self.binding(t.query)?;
                let argument = self.need(t.int)?;
                let (cardinality, ty) = self.cardinality();
                self.bound_read(reference, schema::ITEMS);
                self.push(
                    QueryRef {
                        reference,
                        arguments: vec![argument],
                        cardinality,
                    },
                    Some(ty),
                    UNBOUND,
                )
            }
            "TextSearch" => {
                let argument = self.need(t.text)?;
                self.reads_query(schema::SEARCH);
                self.push(
                    TextSearch {
                        query: schema::SEARCH,
                        arguments: vec![argument],
                    },
                    Some(t.items),
                    UNBOUND,
                )
            }
            "Nearest" => {
                let argument = self.need(t.vector)?;
                self.reads_query(schema::NEAREST);
                self.push(
                    Nearest {
                        query: schema::NEAREST,
                        arguments: vec![argument],
                    },
                    Some(t.items),
                    UNBOUND,
                )
            }
            "RowProbe" => {
                let row = self.need(t.item_ref)?;
                let field = *self.choices.pick(&[schema::COUNT, schema::DONE]);
                let reason = *self.choices.pick(&[
                    None,
                    Some(UnavailableReason::Refused),
                    Some(UnavailableReason::Syncing),
                ]);
                // A probe names its relation, so it reads that one too.
                let origins = self.row_parameters(row) | LOCAL;
                self.access(origins, schema::ITEMS, field, false);
                self.push(
                    RowProbe {
                        relation: schema::ITEMS,
                        row,
                        field,
                        reason,
                    },
                    Some(t.bool),
                    0,
                )
            }
            "RowScan" => self.scan(),
            "RowSeek" => {
                let value = self.need(t.int)?;
                let first = self.choices.chance(40);
                self.access(LOCAL, schema::ITEMS, schema::COUNT, false);
                self.observed = true;
                self.push(
                    RowSeek {
                        relation: schema::ITEMS,
                        index: schema::BY_COUNT,
                        values: vec![value],
                        first,
                    },
                    Some(if first { t.maybe_item_ref } else { t.item_refs }),
                    LOCAL,
                )
            }
            "RowResolve" => {
                let ty = *self.choices.pick(&[t.item_ref, t.signed_ref]);
                let row = self
                    .need_where(ty, |_| true)
                    .or_else(|| self.need(t.item_ref))?;
                self.resolve(row)
            }
            "RowCreate" => {
                let relation = *self
                    .choices
                    .pick(&[schema::ITEMS, schema::ITEMS, schema::SIGNED]);
                self.create(relation)
            }
            "RowSet" => {
                let (row, relation) = self.mutable_row()?;
                let row_type = self.schema.plan.relations[&relation].row_type;
                let (field, definition) = self.choose_field(row_type);
                let value = if definition.optional && self.choices.chance(50) {
                    let ty = self.field_type(&definition);
                    self.need(ty)?
                } else {
                    self.need(definition.ty)?
                };
                let origins = self.slot(row).origins;
                self.access(origins, relation, field, true);
                self.push(RowSet { row, field, value }, None, 0)
            }
            "RowRemove" => {
                let (row, relation) = self.mutable_row()?;
                self.effects.removes.insert(relation);
                self.push(RowRemove { row }, None, 0)
            }
            "RowMoveAfter" => {
                let (row, previous) = (self.bound(t.item_ref)?, self.bound(t.item_ref)?);
                self.effects.removes.insert(schema::ITEMS);
                self.push(RowMoveAfter { row, previous }, None, 0)
            }
            "CollectionRead" => {
                let collection = self.binding(t.collection)?;
                self.bound_read(collection, schema::OCCURRENCES);
                self.push(CollectionRead { collection }, Some(t.occurrences), UNBOUND)
            }
            "CollectionPointRead" => {
                let collection = self.binding(t.collection)?;
                let reference = self.occurrence()?;
                self.bound_read(collection, schema::OCCURRENCES);
                self.push(
                    CollectionPointRead {
                        collection,
                        reference,
                    },
                    Some(t.maybe_occurrence),
                    UNBOUND,
                )
            }
            "CollectionAppend" => self.append(),
            "CollectionInsert" => {
                let collection = self.binding(t.collection)?;
                let before = self.occurrence()?;
                let value = self.record_of(t.occurrence)?;
                self.effects.creates.insert(schema::OCCURRENCES);
                self.push(
                    CollectionInsert {
                        collection,
                        value,
                        before,
                    },
                    Some(t.occurrence_ref),
                    LOCAL,
                )
            }
            "CollectionMove" => {
                let collection = self.binding(t.collection)?;
                let occurrence = self.occurrence()?;
                let before = if self.choices.chance(50) {
                    Some(self.occurrence()?)
                } else {
                    None
                };
                self.effects.writes.insert(FieldUse {
                    relation: schema::OCCURRENCES,
                    field: schema::ORDER,
                });
                self.push(
                    CollectionMove {
                        collection,
                        occurrence,
                        before,
                    },
                    None,
                    0,
                )
            }
            "CollectionRemove" => {
                let collection = self.binding(t.collection)?;
                let occurrence = self.occurrence()?;
                self.effects.removes.insert(schema::OCCURRENCES);
                self.push(
                    CollectionRemove {
                        collection,
                        occurrence,
                    },
                    None,
                    0,
                )
            }
            "OutputRead" => {
                let output = self.binding(t.output)?;
                let (cardinality, ty) = self.cardinality();
                self.bound_read(output, schema::ITEMS);
                self.push(
                    OutputRead {
                        output,
                        cardinality,
                    },
                    Some(ty),
                    UNBOUND,
                )
            }
            "InstanceCreate" => {
                let bindings = self.child_bindings()?;
                self.effects.creates_instances.insert(schema::CHILD);
                self.push(
                    InstanceCreate {
                        sub_plan: schema::CHILD,
                        bindings,
                    },
                    Some(t.instance),
                    0,
                )
            }
            "InstanceCreateRef" => {
                let reference = self.need(t.pattern_open)?;
                let bindings = self.child_bindings()?;
                self.effects.creates_instances.insert(schema::CHILD_REF);
                self.push(
                    InstanceCreateRef {
                        sub_plan: schema::CHILD_REF,
                        reference,
                        bindings,
                    },
                    Some(t.instance),
                    0,
                )
            }
            "PatternRef" => self.pattern(),
            "PatternBind" => {
                let reference = self.need(t.pattern_open)?;
                let bindings = self.child_bindings()?;
                let origins = self.slot(reference).origins;
                self.push(
                    PatternBind {
                        reference,
                        bindings,
                    },
                    Some(t.pattern),
                    origins,
                )
            }
            "LabelMeets" => {
                let value = self.any_value()?;
                self.push(
                    LabelMeets {
                        value,
                        requirement: schema::CLAIM,
                    },
                    Some(t.bool),
                    0,
                )
            }
            "RequireIntegrity" => {
                let value = self.need(t.int)?;
                let meets = if self.choices.chance(60) {
                    self.push(
                        LabelMeets {
                            value,
                            requirement: schema::CLAIM,
                        },
                        Some(t.bool),
                        0,
                    )?
                } else {
                    self.need(t.bool)?
                };
                self.push(RequireIntegrity { value, meets }, Some(t.int), 0)
            }
            "PrincipalOf" => {
                let kind = *self
                    .choices
                    .pick(&[atom_kind::AUTHORED_BY, atom_kind::REPRESENTS_PRINCIPAL]);
                let values = (0..1 + self.choices.below(2))
                    .map(|_| self.any_value())
                    .collect::<Option<_>>()?;
                self.push(PrincipalOf { kind, values }, Some(t.maybe_principal), 0)
            }
            "ReasonOf" => {
                let index = self.parameters.iter().position(|ty| *ty == t.available)?;
                self.push(
                    ReasonOf {
                        input: ParameterId(index as u32),
                    },
                    Some(t.reason),
                    0,
                )
            }
            "ReasonIs" => {
                let ty = *self.choices.pick(&[t.available, t.reason]);
                let value = match self.need_where(ty, |_| true) {
                    Some(value) => value,
                    None => self.emit("ReasonOf")?,
                };
                let reason = *self
                    .choices
                    .pick(&[UnavailableReason::Pending, UnavailableReason::Refused]);
                self.push(ReasonIs { value, reason }, Some(t.bool), 0)
            }
            "Send" => {
                let event = self.record_of(t.message)?;
                self.effects.sends.insert(EventTarget::Handler {
                    handler: schema::RECEIVE,
                });
                self.push(
                    Send {
                        handler: schema::RECEIVE,
                        event,
                    },
                    None,
                    0,
                )
            }
            "Enqueue" => {
                let request = self.need(t.int)?;
                self.effects.effects.insert(schema::REQUEST);
                self.push(
                    Enqueue {
                        effect: schema::REQUEST,
                        request,
                    },
                    None,
                    0,
                )
            }
            "Space" => {
                let action = SpaceAction::Leave;
                self.effects.sends.insert(EventTarget::Space { action });
                self.push(
                    Space {
                        action,
                        subject: None,
                    },
                    None,
                    0,
                )
            }
            "SendMember" => {
                let member = self.need(t.instance)?;
                let event = self.record_of(t.message)?;
                self.effects.sends.insert(EventTarget::Member {
                    interface: schema::BOUND,
                    verb: schema::RECEIVE_VERB,
                });
                self.push(
                    SendMember {
                        member,
                        interface: schema::BOUND,
                        verb: schema::RECEIVE_VERB,
                        event,
                    },
                    None,
                    0,
                )
            }
            "SendVerb" => {
                let reference = self.binding(t.verb)?;
                let event = self.record_of(t.message)?;
                let origins = self.slot(reference).origins;
                for index in 0..self.parameters.len() {
                    if origins & (1 << index) != 0 {
                        self.effects.sends.insert(EventTarget::VerbParameter {
                            parameter: ParameterId(index as u32),
                        });
                    }
                }
                self.push(SendVerb { reference, event }, None, 0)
            }
            "Context" => {
                // The executor draws `Random` itself, so a run cannot be
                // given the same value as the reference.
                let values = [
                    ContextValue::Principal,
                    ContextValue::Time,
                    ContextValue::SessionKey,
                    ContextValue::Owner,
                ];
                let value = self.choices.pick(&values).clone();
                self.context(value)
            }
            "ContextNumber" => {
                let ty = *self.choices.pick(&[t.time, t.date]);
                let value = self.need(ty)?;
                self.push(ContextNumber { value }, Some(t.number), 0)
            }
            "Null" => self.push(Null, Some(t.null), 0),
            "Copy" => {
                let value = self.any_value()?;
                let slot = self.slot(value);
                self.push(Copy { value }, Some(slot.ty), slot.origins)
            }
            "ToVector" => {
                let numbers = self.need(t.numbers)?;
                self.push(ToVector { numbers }, Some(t.vector), 0)
            }
            "Distance" => {
                let (left, right) = (self.need(t.vector)?, self.need(t.vector)?);
                let metric = self.metric();
                self.push(
                    Distance {
                        left,
                        right,
                        metric,
                    },
                    Some(t.number),
                    0,
                )
            }
            "SearchRanks" => {
                let (keys, target, spec, ty) = if self.choices.below(2) == 0 {
                    let spec = SearchSpec::Text {
                        weights: None,
                        any: self.choices.chance(50),
                        prefix: self.choices.chance(50),
                    };
                    (t.text_keys, t.text, spec, t.text_ranks)
                } else {
                    let metric = self.metric();
                    (
                        t.vectors,
                        t.vector,
                        SearchSpec::Vector { metric },
                        t.vector_ranks,
                    )
                };
                let (keys, target) = (self.need(keys)?, self.need(target)?);
                self.push(SearchRanks { keys, target, spec }, Some(ty), 0)
            }
            "Embedding" => {
                let text = self.need(t.text)?;
                self.push(
                    Embedding {
                        sink: schema::EMBEDDING_SINK.into(),
                        text,
                    },
                    Some(t.response),
                    0,
                )
            }
            "BlobType" => {
                let value = self.need(t.blob)?;
                self.push(BlobType { value }, Some(t.text), 0)
            }
            "BlobSize" => {
                let value = self.need(t.blob)?;
                self.push(BlobSize { value }, Some(t.number), 0)
            }
            "BlobEq" => {
                let (left, right) = (self.need(t.blob)?, self.need(t.blob)?);
                self.push(BlobEq { left, right }, Some(t.bool), 0)
            }
            "LocalGet" => {
                let index = self.choices.below(self.locals.len());
                let ty = *self.locals.get(index)?;
                self.observed = true;
                self.push(
                    LocalGet {
                        local: LocalId(index as u32),
                    },
                    Some(ty),
                    0,
                )
            }
            "LocalSet" => {
                let index = self.choices.below(self.locals.len());
                let value = self.need(*self.locals.get(index)?)?;
                self.push(
                    LocalSet {
                        local: LocalId(index as u32),
                        value,
                    },
                    None,
                    0,
                )
            }
            "Block" => {
                if !self.can_nest() {
                    return None;
                }
                let result = self.block_result();
                let arm = Box::new(self.arm(result, None, |_, _| {}));
                self.push(Block { arm }, result, 0)
            }
            "If" => {
                let condition = self.need(t.bool)?;
                if !self.can_nest() {
                    return None;
                }
                self.branch_on(condition, |_, _| {})
            }
            "Switch" => {
                let value = self.need(t.choice)?;
                if !self.can_nest() {
                    return None;
                }
                let result = self.block_result();
                let left = self.arm(result, None, |_, _| {});
                let right = self.arm(result, None, |_, _| {});
                let (arms, default) = if self.choices.chance(50) {
                    ([(0, left)].into(), Some(Box::new(right)))
                } else {
                    ([(0, left), (1, right)].into(), None)
                };
                self.push(
                    Switch {
                        value,
                        arms,
                        default,
                    },
                    result,
                    0,
                )
            }
            "Loop" => {
                if !self.can_nest() {
                    return None;
                }
                self.looping()
            }
            "Call" => self.call(),
            _ => unreachable!("no recipe for {name}"),
        }
    }

    fn arithmetic(&mut self, count: usize) -> Arithmetic {
        const ALL: [Arithmetic; 6] = [
            Arithmetic::Add,
            Arithmetic::Subtract,
            Arithmetic::Multiply,
            Arithmetic::Divide,
            Arithmetic::Remainder,
            Arithmetic::Power,
        ];
        self.choices.pick(&ALL[..count]).clone()
    }

    fn comparison(&mut self) -> Comparison {
        self.choices
            .pick(&[
                Comparison::Equal,
                Comparison::NotEqual,
                Comparison::Less,
                Comparison::LessEqual,
                Comparison::Greater,
                Comparison::GreaterEqual,
            ])
            .clone()
    }

    fn metric(&mut self) -> Metric {
        self.choices
            .pick(&[Metric::Euclidean, Metric::Cosine])
            .clone()
    }

    /// Produces an array the run can change in place, by copying if needed.
    fn owned(&mut self, ty: TypeId) -> Option<ValueId> {
        if let Some(array) = self.need_where(ty, |slot| slot.owned) {
            return Some(array);
        }
        let array = self.need(ty)?;
        let start = self.constant(self.t.int, Literal::Int { value: 0 })?;
        let copy = Operation::ArraySlice {
            array,
            start,
            end: None,
        };
        self.push(copy, Some(ty), 0)
    }

    /// Produces a position that is often within a short array.
    fn index(&mut self) -> Option<ValueId> {
        if self.choices.chance(40) {
            return self.need(self.t.int);
        }
        let value = self.choices.below(2) as i64;
        self.constant(self.t.int, Literal::Int { value })
    }

    fn maybe_int(&mut self) -> Option<Option<ValueId>> {
        if self.choices.chance(50) {
            Some(Some(self.need(self.t.int)?))
        } else {
            Some(None)
        }
    }

    fn cardinality(&mut self) -> (Cardinality, TypeId) {
        if self.choices.chance(35) {
            (Cardinality::OptionalRow, self.t.maybe_item)
        } else {
            (Cardinality::Many, self.t.items)
        }
    }

    fn reads_query(&mut self, query: QueryId) {
        self.effects.reads.queries.insert(query);
        self.effects.reads.relations.insert(schema::ITEMS);
        self.effects.reads.fields.insert(FieldUse {
            relation: schema::ITEMS,
            field: schema::DONE,
        });
        self.observed = true;
    }

    fn child_bindings(&mut self) -> Option<PlanTable<InputId, ValueId>> {
        let value = self.need(self.t.int)?;
        Some([(schema::OPEN_INPUT, value)].into())
    }

    /// Chooses any existing value, or a constant in an empty frame.
    fn any_value(&mut self) -> Option<ValueId> {
        let count = self.frames.last().expect("an open frame").slots.len();
        if count == 0 {
            return self.leaf(self.t.int);
        }
        let value = ValueId(self.choices.below(count) as u32);
        self.observed |= self.slot(value).observed;
        Some(value)
    }

    fn optional(&mut self) -> Option<ValueId> {
        let t = self.t;
        let ty = *self.choices.pick(&[
            t.maybe_int,
            t.maybe_nullable,
            t.maybe_text,
            t.maybe_item_ref,
            t.maybe_item,
            t.maybe_vector,
            t.maybe_principal,
        ]);
        self.need_where(ty, |_| true)
            .or_else(|| self.need(t.maybe_int))
    }

    fn library(&mut self) -> Option<ValueId> {
        let t = self.t;
        let op = *self.choices.pick(LIBRARY);
        let (parameters, result): (&[TypeId], _) = match op {
            Profile::StringConcat => (&[t.text, t.text], t.text),
            Profile::StringLength => (&[t.text], t.number),
            Profile::StringTrim => (&[t.text], t.text),
            Profile::StringLess | Profile::StringIncludes => (&[t.text, t.text], t.bool),
            Profile::StringRepeat => (&[t.text, t.number], t.text),
            Profile::MathMax => (&[t.number, t.number], t.number),
            Profile::MathFloor => (&[t.number], t.number),
            Profile::NumberParseFloat => (&[t.text], t.number),
            _ => unreachable!("a listed library operation"),
        };
        let arguments = parameters
            .iter()
            .map(|&ty| self.need(ty))
            .collect::<Option<_>>()?;
        self.push(
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments,
                regex: None,
            },
            Some(result),
            0,
        )
    }

    /// Reads an optional where it is known to be present.
    fn optional_get(&mut self) -> Option<ValueId> {
        let proven = self.need_where(self.t.maybe_int, |slot| slot.tag == Tag::Case(1));
        if let Some(value) = proven {
            return self.unwrap(value);
        }
        if self.depth == 0 && self.can_nest() {
            let value = self.optional()?;
            let condition = self.push(Operation::OptionalIsSome { value }, Some(self.t.bool), 0)?;
            return self.branch_on(condition, |inner, proven| {
                if let Some(value) = proven {
                    inner.unwrap(value);
                }
            });
        }
        let value = self.need(self.t.int)?;
        let value = self.push(Operation::OptionalSome { value }, Some(self.t.maybe_int), 0)?;
        self.unwrap(value)
    }

    fn unwrap(&mut self, value: ValueId) -> Option<ValueId> {
        let slot = self.slot(value);
        let TypeDef::Optional { value: ty } = self.schema.plan.types[slot.ty.0 as usize] else {
            return None;
        };
        self.push(Operation::OptionalGet { value }, Some(ty), slot.origins)
    }

    /// A union type and the types of its two cases.
    fn union(&mut self) -> (TypeId, [TypeId; 2]) {
        let t = self.t;
        *self
            .choices
            .pick(&[(t.either, [t.int, t.bool]), (t.nullable, [t.null, t.int])])
    }

    fn union_get(&mut self) -> Option<ValueId> {
        let (ty, cases) = self.union();
        if self.depth > 0 || !self.can_nest() {
            let value = self.need(cases[1])?;
            let union = self.push(Operation::UnionNew { tag: 1, value }, Some(ty), 0)?;
            return self.push(Operation::UnionGet { union, tag: 1 }, Some(cases[1]), 0);
        }
        let value = self.need(ty)?;
        let result = self.block_result();
        let mut arms = PlanTable::new();
        for (tag, ty) in (0..).zip(cases) {
            let arm = self.arm(result, Some((value, tag)), |inner, proven| {
                if let Some(union) = proven {
                    inner.push(Operation::UnionGet { union, tag }, Some(ty), 0);
                }
            });
            arms.insert(tag, arm);
        }
        self.push(
            Operation::Switch {
                value,
                arms,
                default: None,
            },
            result,
            0,
        )
    }

    /// Builds an `If`. Where the condition tests an optional, `yes` receives
    /// the position of the proven value.
    fn branch_on(
        &mut self,
        condition: ValueId,
        yes: impl FnOnce(&mut Self, Option<ValueId>),
    ) -> Option<ValueId> {
        let result = self.block_result();
        let [some, none] = match self.slot(condition).tag {
            Tag::IsSome(value) => [Some((value, 1)), Some((value, 0))],
            _ => [None, None],
        };
        let yes = Box::new(self.arm(result, some, yes));
        let no = Box::new(self.arm(result, none, |_, _| {}));
        self.push(Operation::If { condition, yes, no }, result, 0)
    }

    fn array_get(&mut self) -> Option<ValueId> {
        let t = self.t;
        let (ty, element) = *self.choices.pick(&[
            (t.ints, t.int),
            (t.item_refs, t.item_ref),
            (t.items, t.item),
            (t.occurrences, t.occurrence),
            (t.entries, self.entry()),
        ]);
        let array = match self.need_where(ty, |_| true) {
            Some(array) => array,
            None if self.depth < MAX_DEPTH => self.need(ty)?,
            None => return None,
        };
        let index = self.index()?;
        let origins = self.slot(array).origins;
        let (out_of_range, result) = if self.choices.chance(70) {
            (
                OutOfRange::Absent,
                self.ty(TypeDef::Optional { value: element }),
            )
        } else {
            (OutOfRange::Fault, element)
        };
        self.push(
            Operation::ArrayGet {
                array,
                index,
                out_of_range,
            },
            Some(result),
            origins,
        )
    }

    fn entry(&self) -> TypeId {
        match self.schema.plan.types[self.t.entries.0 as usize] {
            TypeDef::Array { element } => element,
            _ => unreachable!("entries are an array"),
        }
    }

    /// Reads a field through a reference or from a record.
    fn row_get(&mut self) -> Option<ValueId> {
        let t = self.t;
        let kind = *self.choices.pick(&[
            t.item_ref,
            t.item_ref,
            t.item,
            t.signed_ref,
            t.occurrence,
            t.event,
        ]);
        match kind {
            ty if ty == t.item_ref || ty == t.signed_ref => {
                let row = self.bound(ty)?;
                let relation = self.relation(ty)?;
                let row_type = self.schema.plan.relations[&relation].row_type;
                let (field, definition) = self.choose_field(row_type);
                let origins = self.slot(row).origins;
                self.access(origins, relation, field, false);
                self.observed = true;
                let result = self.field_type(&definition);
                self.push(Operation::RowGet { row, field }, Some(result), UNBOUND)
            }
            ty => {
                let row = self.need_where(ty, |_| true)?;
                let (field, definition) = self.choose_field(ty);
                let relation = match ty {
                    ty if ty == t.item => Some(schema::ITEMS),
                    ty if ty == t.occurrence => Some(schema::OCCURRENCES),
                    _ => None,
                };
                if let Some(relation) = relation {
                    self.access(LOCAL, relation, field, false);
                }
                self.project(row, field, &definition)
            }
        }
    }

    /// Chooses a row reference for a read that needs no known origin.
    fn any_row(&mut self) -> Option<(ValueId, RelationId)> {
        let ty = *self
            .choices
            .pick(&[self.t.item_ref, self.t.item_ref, self.t.signed_ref]);
        let row = self
            .need_where(ty, |_| true)
            .or_else(|| self.need(self.t.item_ref))?;
        Some((row, self.relation(self.slot(row).ty)?))
    }

    /// Chooses a row reference that a handler can write through.
    fn mutable_row(&mut self) -> Option<(ValueId, RelationId)> {
        let ty = *self.choices.pick(&[
            self.t.item_ref,
            self.t.item_ref,
            self.t.item_ref,
            self.t.signed_ref,
        ]);
        let row = self.bound(ty)?;
        Some((row, self.relation(ty)?))
    }

    fn append(&mut self) -> Option<ValueId> {
        let collection = self.binding(self.t.collection)?;
        let value = self.record_of(self.t.occurrence)?;
        self.effects.creates.insert(schema::OCCURRENCES);
        self.push(
            Operation::CollectionAppend { collection, value },
            Some(self.t.occurrence_ref),
            LOCAL,
        )
    }

    fn occurrence(&mut self) -> Option<ValueId> {
        self.need_where(self.t.occurrence_ref, |slot| slot.origins & UNBOUND == 0)
            .or_else(|| self.append())
    }
}

/// Whether a value of the type can contain a reference.
fn holds_reference(types: &[TypeDef], ty: TypeId) -> bool {
    let each = |ty: &TypeId| holds_reference(types, *ty);
    match &types[ty.0 as usize] {
        TypeDef::Reference { .. } => true,
        TypeDef::Record { fields } => fields.values().any(|field| each(&field.ty)),
        TypeDef::Row { fields } => fields.values().any(|field| each(&field.ty)),
        TypeDef::Union { cases } => cases.values().any(each),
        TypeDef::Array { element } | TypeDef::Set { element } => each(element),
        TypeDef::Optional { value } | TypeDef::Available { value } => each(value),
        TypeDef::Map { key, value } => each(key) || each(value),
        _ => false,
    }
}
