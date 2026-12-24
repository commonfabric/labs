//! Compares what decides the order and the identity of a bound list's rows.
//!
//! A plan names its types, constants and functions by their positions in its
//! tables, and a field of a record by its place among the names. An edit
//! elsewhere in the pattern moves these positions. Two functions are compared
//! by what the positions stand for. Relations, queries and the other parts
//! with an entry in the lock have permanent numbers. Values, variables and
//! branches are numbered within the function.

use super::*;

#[cfg(test)]
mod tests;

/// Pairs of positions, one in each plan, that have to stand for the same.
#[derive(Default)]
struct Pairs {
    types: Vec<(TypeId, TypeId)>,
    constants: Vec<(ConstantId, ConstantId)>,
    functions: Vec<(FunctionId, FunctionId)>,
}

/// The positions in one function, in the order of their places.
#[derive(Default)]
struct Positions {
    types: Vec<TypeId>,
    constants: Vec<ConstantId>,
    functions: Vec<FunctionId>,
    policies: Vec<PolicyId>,
    /// The names of the record fields that the function reads or sets.
    names: Vec<Option<Text>>,
}

impl Positions {
    fn ty(&mut self, id: &mut TypeId) {
        self.types.push(std::mem::replace(id, TypeId(0)));
    }

    fn constant(&mut self, id: &mut ConstantId) {
        self.constants.push(std::mem::replace(id, ConstantId(0)));
    }

    fn function(&mut self, id: &mut FunctionId) {
        self.functions.push(std::mem::replace(id, FunctionId(0)));
    }

    /// A field whose name the plan does not state keeps its place.
    fn field(&mut self, plan: &ExecutablePlan, record: Option<TypeId>, field: &mut u32) {
        let name = record.and_then(|ty| field_name(plan, ty, *field)).cloned();
        if name.is_some() {
            *field = 0;
        }
        self.names.push(name);
    }

    /// Moves the positions in `body` here and leaves zeros in their places.
    fn take(&mut self, plan: &ExecutablePlan, body: &mut Block) {
        let mut pending = vec![body];
        while let Some(block) = pending.pop() {
            let Block {
                parameters,
                result,
                instructions,
                exit: _, // Values of the block.
            } = block;
            // Parameters precede the results of the instructions.
            let mut values = parameters.clone();
            for ty in parameters.iter_mut().chain(result) {
                self.ty(ty);
            }
            for Instruction { result, operation } in instructions {
                let made = *result;
                if let Some(ty) = result {
                    self.ty(ty);
                }
                self.operation(plan, &values, made, operation, &mut pending);
                values.extend(made);
            }
        }
    }

    fn operation<'a>(
        &mut self,
        plan: &ExecutablePlan,
        values: &[TypeId],
        made: Option<TypeId>,
        operation: &'a mut Operation,
        pending: &mut Vec<&'a mut Block>,
    ) {
        use Operation::*;
        match operation {
            Constant { constant } => self.constant(constant),
            Library {
                op,
                arguments: _,
                regex,
            } => {
                // A read of a member holds the position of the member's type.
                if let Some((kind, mut ty, field)) = op.member_parts()
                    && let Some(read) = LibraryOpId::member(kind, TypeId(0), field)
                {
                    self.ty(&mut ty);
                    *op = read;
                }
                if let Some(constant) = regex {
                    self.constant(constant);
                }
            }
            Call { function, .. }
            | ArraySort {
                compare: function, ..
            } => self.function(function),
            LabelMeets { requirement, .. } => {
                let id = std::mem::replace(requirement, PolicyId(0));
                self.policies.push(id);
            }
            RecordGet { record, field } => {
                let ty = values.get(record.0 as usize).copied();
                self.field(plan, ty, field);
            }
            RecordNew { fields } | RecordWith { fields, .. } => {
                for entry in fields {
                    self.field(plan, made, &mut entry.field);
                }
            }
            Block { arm } => pending.push(&mut arm.body),
            If { yes, no, .. } => pending.extend([&mut yes.body, &mut no.body]),
            Switch { arms, default, .. } => {
                let arms = arms.values_mut().chain(default.as_deref_mut());
                pending.extend(arms.map(|arm| &mut arm.body));
            }
            Loop { body, .. } => pending.push(body),
            // Without a position. A new operation has to be added here or above.
            Not { .. }
            | BoolEq { .. }
            | NumberArithmetic { .. }
            | IntArithmetic { .. }
            | DecimalArithmetic { .. }
            | NumberCompare { .. }
            | IntCompare { .. }
            | DecimalCompare { .. }
            | NumberNegate { .. }
            | IntNegate { .. }
            | DecimalNegate { .. }
            | Convert { .. }
            | OptionalNone
            | OptionalSome { .. }
            | OptionalIsSome { .. }
            | OptionalGet { .. }
            | UnionNew { .. }
            | UnionTag { .. }
            | UnionGet { .. }
            | EnumEq { .. }
            | ArrayNew { .. }
            | ArrayLen { .. }
            | ArrayGet { .. }
            | ArrayPush { .. }
            | ArraySet { .. }
            | ArraySlice { .. }
            | ArrayConcat { .. }
            | MapNew { .. }
            | MapGet { .. }
            | MapSet { .. }
            | MapHas { .. }
            | MapDelete { .. }
            | MapSize { .. }
            | MapEntries { .. }
            | SetNew { .. }
            | SetAdd { .. }
            | SetHas { .. }
            | SetDelete { .. }
            | SetSize { .. }
            | SetValues { .. }
            | RefEq { .. }
            | RowGet { .. }
            | RowExists { .. }
            | FieldGet { .. }
            | Query { .. }
            | RowCreate { .. }
            | RowSet { .. }
            | RowRemove { .. }
            | FieldSet { .. }
            | CollectionAppend { .. }
            | CollectionInsert { .. }
            | CollectionMove { .. }
            | CollectionRemove { .. }
            | InstanceCreate { .. }
            | PatternRef { .. }
            | PatternBind { .. }
            | InstanceCreateRef { .. }
            | ReasonOf { .. }
            | Send { .. }
            | Enqueue { .. }
            | SendMember { .. }
            | SendVerb { .. }
            | Context { .. }
            | LocalGet { .. }
            | LocalSet { .. }
            | ToVector { .. }
            | Distance { .. }
            | TextSearch { .. }
            | Nearest { .. }
            | Copy { .. }
            | QueryRef { .. }
            | ArrayPop { .. }
            | ArrayShift { .. }
            | ArraySplice { .. }
            | ArrayReverse { .. }
            | ArrayFill { .. }
            | MapClear { .. }
            | SetClear { .. }
            | CollectionRead { .. }
            | OutputRead { .. }
            | ReasonIs { .. }
            | CollectionPointRead { .. }
            | Null
            | ContextNumber { .. }
            | RequireIntegrity { .. }
            | SearchRanks { .. }
            | RowScan { .. }
            | RowResolve { .. }
            | RowMoveAfter { .. }
            | Embedding { .. }
            | BlobType { .. }
            | BlobSize { .. }
            | BlobEq { .. }
            | PrincipalOf { .. }
            | RowProbe { .. }
            | MyRole { .. }
            | RowSeek { .. }
            | Issue { .. }
            | Request { .. } => {}
        }
    }
}

fn field_name(plan: &ExecutablePlan, record: TypeId, field: u32) -> Option<&Text> {
    let names = plan.interface.record_names.get(&record)?;
    names.get(field as usize)
}

/// Reports whether two functions compute the same.
pub(super) fn same_function(
    old: &PlanSchema<'_>,
    from: FunctionId,
    new: &PlanSchema<'_>,
    to: FunctionId,
) -> bool {
    let mut pairs = Pairs {
        functions: vec![(from, to)],
        ..Pairs::default()
    };
    // A pair that was seen is the same if nothing else differs, also where a
    // function calls itself. Plans that pair their parts in many different
    // ways are refused before the work grows with the product of their sizes.
    let mut seen = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let size =
        |plan: &ExecutablePlan| plan.types.len() + plan.constants.len() + plan.functions.len();
    let limit = size(old) + size(new);
    loop {
        if seen.0.len() + seen.1.len() + seen.2.len() > limit {
            return false;
        }
        let same = if let Some((x, y)) = pairs.functions.pop() {
            !seen.0.insert((x, y)) || function(old, x, new, y, &mut pairs)
        } else if let Some((x, y)) = pairs.constants.pop() {
            !seen.1.insert((x, y)) || constant(old, x, new, y, &mut pairs)
        } else if let Some((x, y)) = pairs.types.pop() {
            !seen.2.insert((x, y)) || ty(old, x, new, y, &mut pairs)
        } else {
            return true;
        };
        if !same {
            return false;
        }
    }
}

fn function(
    old: &PlanSchema<'_>,
    x: FunctionId,
    new: &PlanSchema<'_>,
    y: FunctionId,
    pairs: &mut Pairs,
) -> bool {
    let part = |plan: &ExecutablePlan, id: FunctionId| {
        let mut function = plan.functions.get(id.0 as usize)?.clone();
        let mut positions = Positions::default();
        positions.take(plan, &mut function.body);
        positions.types.append(&mut function.locals);
        // The verifier checks both against the body.
        function.signature = TypeId(0);
        function.calls = PlanKeys::new();
        let label = std::mem::replace(&mut function.result_label, LabelExpr::Dynamic);
        Some((function, positions, label))
    };
    let (Some((a, x, label)), Some((b, y, other))) = (part(old, x), part(new, y)) else {
        return false;
    };
    // Equal bodies have as many positions of each kind, and at the same places.
    // Only the number of variables is not part of the body.
    let same = a == b
        && x.types.len() == y.types.len()
        && x.names == y.names
        && same_label(old, &label, new, &other)
        && (x.policies.iter().zip(&y.policies))
            .all(|(x, y)| old.policies.get(x) == new.policies.get(y));
    pairs.types.extend(x.types.into_iter().zip(y.types));
    pairs
        .constants
        .extend(x.constants.into_iter().zip(y.constants));
    pairs
        .functions
        .extend(x.functions.into_iter().zip(y.functions));
    same
}

fn constant(
    old: &PlanSchema<'_>,
    x: ConstantId,
    new: &PlanSchema<'_>,
    y: ConstantId,
    pairs: &mut Pairs,
) -> bool {
    let (Some(a), Some(b)) = (
        old.constants.get(x.0 as usize),
        new.constants.get(y.0 as usize),
    ) else {
        return false;
    };
    match (a, b) {
        (Constant::Value { ty: x, value: v }, Constant::Value { ty: y, value: w }) => {
            pairs.types.push((*x, *y));
            v == w
        }
        (Constant::Json { ty: x, shape: v }, Constant::Json { ty: y, shape: w }) => {
            pairs.types.push((*x, *y));
            shape(v, w, &mut pairs.constants)
        }
        _ => a == b,
    }
}

/// Compares two JSON shapes and leaves the shapes inside them to the caller.
fn shape(a: &JsonShape, b: &JsonShape, inside: &mut Vec<(ConstantId, ConstantId)>) -> bool {
    use JsonShape::*;
    let mut all = |x: &[ConstantId], y: &[ConstantId]| {
        inside.extend(x.iter().copied().zip(y.iter().copied()));
        x.len() == y.len()
    };
    match (a, b) {
        (Array { element: x }, Array { element: y })
        | (Optional { value: x }, Optional { value: y })
        | (Nullable { value: x }, Nullable { value: y }) => all(&[*x], &[*y]),
        (Record { fields: x }, Record { fields: y }) => {
            let shapes = |fields: &[JsonField]| fields.iter().map(|f| f.shape).collect::<Vec<_>>();
            let names = |fields: &'_ [JsonField]| {
                let names = fields.iter().map(|f| f.name.clone());
                names.collect::<Vec<_>>()
            };
            all(&shapes(x), &shapes(y)) && names(x) == names(y)
        }
        (Tuple { elements: x }, Tuple { elements: y })
        | (Union { cases: x }, Union { cases: y }) => all(x, y),
        (Tagged { tag: t, cases: x }, Tagged { tag: u, cases: y }) => all(x, y) && t == u,
        (Scalar | Literals { .. }, _) => a == b,
        _ => false,
    }
}

// A function sees a row or a record through the fields that it reads, sets or
// writes as JSON. Each of these names its field and has a type of its own, so
// other fields can be added or change.
fn ty(old: &PlanSchema<'_>, x: TypeId, new: &PlanSchema<'_>, y: TypeId, pairs: &mut Pairs) -> bool {
    use TypeDef::*;
    let (Some(a), Some(b)) = (old.types.get(x.0 as usize), new.types.get(y.0 as usize)) else {
        return false;
    };
    match (a, b) {
        (Row { .. }, Row { .. }) | (Record { .. }, Record { .. }) => true,
        (
            Reference {
                kind: RefKind::RowRef { .. },
            },
            Reference {
                kind: RefKind::RowRef { .. },
            },
        ) => true,
        (Array { element: x }, Array { element: y })
        | (Set { element: x }, Set { element: y })
        | (Optional { value: x }, Optional { value: y })
        | (Available { value: x }, Available { value: y }) => {
            pairs.types.push((*x, *y));
            true
        }
        (Map { key: k, value: x }, Map { key: l, value: y }) => {
            pairs.types.extend([(*k, *l), (*x, *y)]);
            true
        }
        (Union { cases: v }, Union { cases: w }) => {
            // A case has no name but the fields of its record.
            let names = |plan: &PlanSchema<'_>, id| plan.interface.record_names.get(id).cloned();
            pairs
                .types
                .extend(v.values().copied().zip(w.values().copied()));
            v.keys().eq(w.keys())
                && v.values()
                    .zip(w.values())
                    .all(|(x, y)| names(old, x) == names(new, y))
        }
        (Vector { .. }, Vector { .. }) => a == b,
        _ => old.accepts_export(x, new, y) && new.accepts_export(y, old, x),
    }
}

/// Compares how the elements of two queries get their identity. The nodes are
/// positions within the query.
pub(super) fn same_identity(
    old: &PlanSchema<'_>,
    a: &ElementIdentity,
    new: &PlanSchema<'_>,
    b: &ElementIdentity,
) -> bool {
    use ElementIdentity::*;
    let same_key = |x: &FunctionId, y: &FunctionId| same_function(old, *x, new, *y);
    match (a, b) {
        (Group { key: x, site: s }, Group { key: y, site: t })
        | (Distinct { key: x, site: s }, Distinct { key: y, site: t }) => s == t && same_key(x, y),
        (
            SubKey {
                from: v,
                key: x,
                site: s,
            },
            SubKey {
                from: w,
                key: y,
                site: t,
            },
        ) => v == w && s == t && same_key(x, y),
        _ => a == b,
    }
}
