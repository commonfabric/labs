//! Structured single-assignment bodies and their declared observations.

use super::*;

identifiers!(u32;
    /// A block-local slot. Parameters precede instruction results.
    ValueId,
    /// A function-local mutable slot.
    LocalId,
    /// An operation in the execution profile's library table.
    LibraryOpId,
);

/// The most parameters that a function can have. The verifier keeps the
/// parameters a value comes from as the bits of one number.
pub const MAX_PARAMETERS: usize = 64;

record! {
    Function {
        signature: TypeId,
        kind: FunctionKind,
        locals: Vec<TypeId>,
        body: Block,
        effects: EffectSummary,
        calls: PlanKeys<FunctionId>,
        result_label: LabelExpr,
    }
}

tagged! {
    FunctionKind {
        0 => Pure,
        1 => Handler,
    }
}

record! {
    Block {
        parameters: Vec<TypeId>,
        result: Option<TypeId>,
        instructions: Vec<Instruction>,
        exit: Exit,
    }
}

/// The language encodes string literal unions in lexical order.
pub fn viewer_role_type() -> TypeDef {
    TypeDef::Enum {
        cases: ["owner", "reader", "sender", "writer"]
            .into_iter()
            .enumerate()
            .map(|(id, name)| (id as u32, Text::from(name)))
            .collect(),
    }
}

/// Who sent the event a handler runs for. Only a session's own event states
/// something new in its principal's name (LABEL-108).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EventOrigin {
    /// No session sent it (LABEL-99). A rule's firing, a connector's response
    /// and a model's tool call run as a principal who did not write their data.
    #[default]
    Engine,
    /// The principal's own session sent it, or the host replays one it sent.
    Session,
    /// A session that acts for the principal sent it (IDENT-13). It represents
    /// the principal, who did not write its data.
    Delegate,
}

/// Defines a visitor of operands, for a shared or for an exclusive operation.
macro_rules! each_operand {
    ($name:ident, ($($borrow:tt)+), $iter:ident, $values:ident, $deref:ident) => {
        /// Visits the values an operation takes from its own block. These include
        /// the arguments of nested blocks, but not what those blocks use.
        pub fn $name($($borrow)+ self, mut visit: impl FnMut($($borrow)+ ValueId)) {
            use Operation::*;
            match self {
                RowSeek { values, .. } => values.$iter().for_each(visit),
                Constant { .. } | RowScan { .. } | OptionalNone | LocalGet { .. } => {}
                Block { arm } => arm.arguments.$iter().for_each(visit),
                If { condition, yes, no } => {
                    visit(condition);
                    yes.arguments
                        .$iter()
                        .chain(no.arguments.$iter())
                        .for_each(visit)
                }
                Switch {
                    value,
                    arms,
                    default,
                } => {
                    visit(value);
                    for a in arms.$values().chain(default.$deref()) {
                        a.arguments.$iter().for_each(&mut visit)
                    }
                }
                Loop { initial, .. } => initial.$iter().for_each(visit),
                RequireIntegrity {
                    value: left,
                    meets: right,
                }
                | NumberArithmetic { left, right, .. }
                | NumberCompare { left, right, .. }
                | IntCompare { left, right, .. }
                | IntArithmetic { left, right, .. }
                | EnumEq { left, right }
                | BoolEq { left, right }
                | BlobEq { left, right }
                | RefEq { left, right }
                | ArrayPush {
                    array: left,
                    value: right,
                }
                | ArrayGet {
                    array: left,
                    index: right,
                    ..
                }
                | MapGet {
                    map: left,
                    key: right,
                }
                | MapHas {
                    map: left,
                    key: right,
                }
                | MapDelete {
                    map: left,
                    key: right,
                }
                | SetDelete {
                    set: left,
                    value: right,
                }
                | SetHas {
                    set: left,
                    value: right,
                }
                | SetAdd {
                    set: left,
                    value: right,
                }
                | SearchRanks {
                    keys: left,
                    target: right,
                    ..
                } => {
                    visit(left);
                    visit(right)
                }
                LabelMeets { value, .. }
                | FieldGet { reference: value }
                | ToVector { numbers: value }
                | ContextNumber { value }
                | ReasonIs { value, .. }
                | OptionalIsSome { value }
                | OptionalSome { value }
                | OptionalGet { value }
                | Not { value }
                | BlobType { value }
                | BlobSize { value }
                | NumberNegate { value }
                | ArrayLen { array: value }
                | Convert { value, .. }
                | RowProbe { row: value, .. }
                | RowResolve { row: value, .. }
                | RowGet { row: value, .. }
                | RecordGet { record: value, .. }
                | SetValues { set: value }
                | MapEntries { map: value }
                | SetSize { set: value }
                | SetClear { set: value }
                | MapClear { map: value }
                | ArrayPop { array: value }
                | ArrayShift { array: value }
                | Embedding { text: value, .. }
                | LocalSet { value, .. }
                | UnionGet { union: value, .. }
                | UnionNew { value, .. }
                | ArrayReverse { array: value } => visit(value),
                Request {
                    arguments, owner, ..
                } => {
                    arguments.$iter().for_each(&mut visit);
                    if let Some(owner) = owner {
                        visit(owner);
                    }
                }
                Issue {
                    event, key, owner, ..
                } => {
                    visit(event);
                    visit(key);
                    if let Some(owner) = owner {
                        visit(owner);
                    }
                }
                Space { subject, .. } => subject.$iter().for_each(visit),
                MyRole { viewer, reference } => {
                    visit(viewer);
                    if let Some(reference) = reference {
                        visit(reference);
                    }
                }
                PrincipalOf {
                    values: elements, ..
                }
                | ArrayNew { elements }
                | ArrayConcat { arrays: elements }
                | Library {
                    arguments: elements,
                    ..
                }
                | Query {
                    arguments: elements,
                    ..
                }
                | Call {
                    arguments: elements,
                    ..
                }
                | SetNew { values: elements } => elements.$iter().for_each(visit),
                RecordNew { fields } => fields.$iter().for_each(|field| visit($($borrow)+ field.value)),
                ArraySort {
                    array, captures, ..
                } => {
                    visit(array);
                    captures.$iter().for_each(visit)
                }
                ArraySet {
                    array,
                    index,
                    value,
                } => {
                    visit(array);
                    visit(index);
                    visit(value)
                }
                ArraySplice {
                    array,
                    start,
                    delete,
                    insert,
                } => {
                    visit(array);
                    visit(start);
                    visit(delete);
                    insert.$iter().for_each(visit)
                }
                ArrayFill {
                    array,
                    value,
                    start,
                    end,
                } => {
                    visit(array);
                    visit(value);
                    visit(start);
                    end.$iter().for_each(visit)
                }
                ArraySlice { array, start, end } => {
                    visit(array);
                    visit(start);
                    end.$iter().for_each(visit)
                }
                MapNew { entries } => {
                    for MapEntry { key, value } in entries {
                        visit(key);
                        visit(value)
                    }
                }
                MapSet { map, key, value } => {
                    visit(map);
                    visit(key);
                    visit(value)
                }
                Context { .. } | PatternRef { .. } => {}
                RowCreate { record: value, .. }
                | RowRemove { row: value }
                | Enqueue { request: value, .. }
                | Send { event: value, .. }
                | Copy { value } => visit(value),
                FieldSet {
                    reference: left,
                    value: right,
                }
                | RowSet {
                    row: left,
                    value: right,
                    ..
                }
                | RowMoveAfter {
                    row: left,
                    previous: right,
                }
                | SendVerb {
                    reference: left,
                    event: right,
                }
                | SendMember {
                    member: left,
                    event: right,
                    ..
                }
                | Distance { left, right, .. } => {
                    visit(left);
                    visit(right)
                }
                InstanceCreate { bindings, .. } => bindings.$values().for_each(visit),
                InstanceCreateRef {
                    reference,
                    bindings,
                    ..
                }
                | PatternBind {
                    reference,
                    bindings,
                } => {
                    visit(reference);
                    bindings.$values().for_each(visit)
                }
                ReasonOf { .. } => {}
                Null => {}
                IntNegate { value }
                | DecimalNegate { value }
                | UnionTag { value }
                | MapSize { map: value }
                | RowExists { row: value }
                | CollectionRead { collection: value }
                | OutputRead { output: value, .. } => visit(value),
                DecimalArithmetic { left, right, .. }
                | DecimalCompare { left, right, .. }
                | CollectionAppend {
                    collection: left,
                    value: right,
                }
                | CollectionRemove {
                    collection: left,
                    occurrence: right,
                }
                | CollectionPointRead {
                    collection: left,
                    reference: right,
                } => {
                    visit(left);
                    visit(right)
                }
                RecordWith { record, fields } => {
                    visit(record);
                    fields.$iter().for_each(|field| visit($($borrow)+ field.value))
                }
                CollectionInsert {
                    collection,
                    value,
                    before,
                } => {
                    visit(collection);
                    visit(value);
                    visit(before)
                }
                CollectionMove {
                    collection,
                    occurrence,
                    before,
                } => {
                    visit(collection);
                    visit(occurrence);
                    before.$iter().for_each(visit)
                }
                TextSearch { arguments, .. } | Nearest { arguments, .. } => {
                    arguments.$iter().for_each(visit)
                }
                QueryRef {
                    reference,
                    arguments,
                    ..
                } => {
                    visit(reference);
                    arguments.$iter().for_each(visit)
                }
            }
        }
    };
}

impl Operation {
    /// A structured exit can choose a value from different control paths.
    pub fn merges_values(&self) -> bool {
        matches!(
            self,
            Self::If { .. } | Self::Switch { .. } | Self::Loop { .. } | Self::Block { .. }
        )
    }

    /// Reports whether the result follows from the operands and the function's
    /// variables alone. Control flow and calls depend on what they run, so
    /// they do not count.
    pub fn uses_operands_only(&self) -> bool {
        use Operation::*;
        match self {
            // The host answers the operations with the highest numbers.
            Library { op, .. } => {
                op.0 < 0xf000_0000
                    || matches!(*op, LibraryOpId::JSON_PARSE | LibraryOpId::JSON_STRINGIFY)
            }
            Constant { .. }
            | Null
            | Not { .. }
            | BoolEq { .. }
            | EnumEq { .. }
            | RefEq { .. }
            | Convert { .. }
            | ContextNumber { .. }
            | NumberArithmetic { .. }
            | NumberCompare { .. }
            | NumberNegate { .. }
            | IntArithmetic { .. }
            | IntCompare { .. }
            | IntNegate { .. }
            | DecimalArithmetic { .. }
            | DecimalCompare { .. }
            | DecimalNegate { .. }
            | RecordNew { .. }
            | RecordGet { .. }
            | RecordWith { .. }
            | OptionalNone
            | OptionalSome { .. }
            | OptionalIsSome { .. }
            | OptionalGet { .. }
            | UnionNew { .. }
            | UnionTag { .. }
            | UnionGet { .. }
            | ArrayNew { .. }
            | ArrayLen { .. }
            | ArrayGet { .. }
            | ArrayPush { .. }
            | ArrayPop { .. }
            | ArrayShift { .. }
            | ArraySet { .. }
            | ArraySlice { .. }
            | ArraySplice { .. }
            | ArrayConcat { .. }
            | ArrayReverse { .. }
            | ArrayFill { .. }
            | MapNew { .. }
            | MapGet { .. }
            | MapSet { .. }
            | MapHas { .. }
            | MapDelete { .. }
            | MapSize { .. }
            | MapEntries { .. }
            | MapClear { .. }
            | SetNew { .. }
            | SetAdd { .. }
            | SetHas { .. }
            | SetDelete { .. }
            | SetSize { .. }
            | SetValues { .. }
            | SetClear { .. }
            | ToVector { .. }
            | Distance { .. }
            | Copy { .. }
            | LocalGet { .. }
            | LocalSet { .. } => true,
            _ => false,
        }
    }

    /// Reports whether reaching the next instruction depends on avoiding a
    /// function exit. A yield or a local branch stays inside the function.
    pub fn may_exit_function(&self) -> bool {
        let mut pending = Vec::new();
        self.push_blocks(&mut pending);
        while let Some(block) = pending.pop() {
            if matches!(
                block.exit,
                Exit::Return { .. } | Exit::Fault { .. } | Exit::InvalidValue
            ) {
                return true;
            }
            for instruction in &block.instructions {
                instruction.operation.push_blocks(&mut pending);
            }
        }
        false
    }

    each_operand!(operands, (&), iter, values, as_deref);
    each_operand!(visit_operands, (&mut), iter_mut, values_mut, as_deref_mut);

    /// Reports whether a block of this instruction can end one that encloses
    /// it, so that the instruction after this one is not reached.
    pub fn may_leave_block(&self) -> bool {
        let mut pending = Vec::new();
        self.push_blocks(&mut pending);
        let mut depth = 1;
        while !pending.is_empty() {
            let mut inner = Vec::new();
            for block in pending {
                let leaves = |branch: &Branch| branch.depth >= depth;
                if match &block.exit {
                    Exit::Return { .. } => true,
                    Exit::Branch { target } => leaves(target),
                    Exit::BranchIf { yes, no, .. } => leaves(yes) || leaves(no),
                    Exit::Yield { .. } | Exit::Fault { .. } | Exit::InvalidValue => false,
                } {
                    return true;
                }
                for instruction in &block.instructions {
                    instruction.operation.push_blocks(&mut inner);
                }
            }
            pending = inner;
            depth += 1;
        }
        false
    }

    /// Reports whether a block of this instruction ends with a `throw`.
    pub fn may_throw(&self) -> bool {
        let mut pending = Vec::new();
        self.push_blocks(&mut pending);
        while let Some(block) = pending.pop() {
            if matches!(block.exit, Exit::Fault { .. }) {
                return true;
            }
            for instruction in &block.instructions {
                instruction.operation.push_blocks(&mut pending);
            }
        }
        false
    }

    /// The variables that a block of this instruction can assign.
    pub fn assigned_locals(&self) -> Vec<LocalId> {
        let mut pending = Vec::new();
        self.push_blocks(&mut pending);
        let mut locals = Vec::new();
        while let Some(block) = pending.pop() {
            for instruction in &block.instructions {
                if let Self::LocalSet { local, .. } = instruction.operation {
                    locals.push(local);
                }
                instruction.operation.push_blocks(&mut pending);
            }
        }
        locals
    }

    /// Adds the blocks directly inside this operation.
    pub fn push_blocks<'a>(&'a self, pending: &mut Vec<&'a Block>) {
        match self {
            Self::Block { arm } => pending.push(&arm.body),
            Self::If { yes, no, .. } => pending.extend([&yes.body, &no.body]),
            Self::Loop { body, .. } => pending.push(body),
            Self::Switch { arms, default, .. } => {
                pending.extend(
                    arms.values()
                        .chain(default.iter().map(Box::as_ref))
                        .map(|a| &a.body),
                );
            }
            _ => {}
        }
    }
}

impl Block {
    /// The type of a value of this block. The parameters have the first numbers,
    /// followed by the instructions that have a result.
    pub fn value_type(&self, value: ValueId) -> Option<TypeId> {
        let results = self.instructions.iter().filter_map(|i| i.result);
        let mut types = self.parameters.iter().copied().chain(results);
        types.nth(value.0 as usize)
    }

    /// Visits each instruction, also those of nested blocks.
    pub fn operations(&self, visit: &mut impl FnMut(&Operation)) {
        for instruction in &self.instructions {
            visit(&instruction.operation);
            match &instruction.operation {
                Operation::Block { arm } => arm.body.operations(visit),
                Operation::If { yes, no, .. } => {
                    yes.body.operations(visit);
                    no.body.operations(visit);
                }
                Operation::Switch { arms, default, .. } => {
                    for arm in arms.values().chain(default.as_deref()) {
                        arm.body.operations(visit);
                    }
                }
                Operation::Loop { body, .. } => body.operations(visit),
                _ => {}
            }
        }
    }

    /// Whether a viewer's membership is read anywhere in this structured body.
    pub fn reads_viewer_role(&self) -> bool {
        self.reads_membership(true)
    }

    /// Visits nested arms as well as the outer function.
    pub fn reads_space_members(&self) -> bool {
        self.reads_membership(false)
    }

    fn reads_membership(&self, role: bool) -> bool {
        self.contains_op(|op| {
            matches!(op, Operation::MyRole { .. }) && role
                || matches!(
                    op,
                    Operation::Library {
                        op: LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS,
                        ..
                    }
                ) && !role
        })
    }

    /// The values of this block that a computation, a condition or a result
    /// needs. A value that nested blocks only receive is not used. Every value
    /// that a loop passes to its next turn is.
    pub fn used_values(&self) -> PlanKeys<ValueId> {
        let mut used = Vec::new();
        for instruction in &self.instructions {
            let mut nested = |arguments: &[ValueId], body: &Block| {
                let inner = body.used_values();
                used.extend(
                    (0..)
                        .map(ValueId)
                        .zip(arguments)
                        .filter(|(parameter, _)| inner.contains(parameter))
                        .map(|(_, &argument)| argument),
                );
            };
            match &instruction.operation {
                Operation::Block { arm } => nested(&arm.arguments, &arm.body),
                Operation::Loop { initial, body } => nested(initial, body),
                Operation::If { condition, yes, no } => {
                    nested(&yes.arguments, &yes.body);
                    nested(&no.arguments, &no.body);
                    used.push(*condition);
                }
                Operation::Switch {
                    value,
                    arms,
                    default,
                } => {
                    for arm in arms.values().chain(default.as_deref()) {
                        nested(&arm.arguments, &arm.body);
                    }
                    used.push(*value);
                }
                operation => operation.operands(|id| {
                    used.push(*id);
                }),
            }
        }
        match &self.exit {
            Exit::Yield { value } | Exit::Return { value } => used.extend(*value),
            Exit::Fault { reason } => {
                used.push(*reason);
            }
            Exit::Branch { target } => used.extend(target.arguments.iter().copied()),
            Exit::BranchIf { condition, yes, no } => {
                used.push(*condition);
                used.extend(yes.arguments.iter().chain(&no.arguments));
            }
            Exit::InvalidValue => {}
        }
        used.into_iter().collect()
    }

    /// Reads an export of the instance that a handle names, or its availability.
    fn reads_member_export(&self) -> bool {
        self.contains_op(|op| {
            matches!(
                op,
                Operation::Library { op, .. }
                    if matches!(
                        op.member_parts(),
                        Some((
                            LibraryOpId::MEMBER_VALUE
                                | LibraryOpId::MEMBER_UNAVAILABLE
                                | LibraryOpId::MEMBER_SYNCING
                                | LibraryOpId::MEMBER_QUERY
                                | LibraryOpId::MEMBER_WINDOW,
                            _,
                            _,
                        ))
                    )
            )
        })
    }

    /// Reads anything that the instance that a handle names provides. That
    /// includes parts of an export and whether the instance can be drawn.
    fn reads_member(&self) -> bool {
        self.contains_op(
            |op| matches!(op, Operation::Library { op, .. } if op.member_parts().is_some()),
        )
    }

    pub fn contains_op(&self, mut test: impl FnMut(&Operation) -> bool) -> bool {
        let mut pending = vec![self];
        while let Some(block) = pending.pop() {
            for instruction in &block.instructions {
                if test(&instruction.operation) {
                    return true;
                }
                instruction.operation.push_blocks(&mut pending);
            }
        }
        false
    }
}

impl ExecutablePlan {
    /// Whether a function's result follows from its arguments alone.
    pub fn reads_nothing(&self, function: FunctionId) -> bool {
        self.functions
            .get(function.0 as usize)
            .is_some_and(|f| f.effects.reads == ReadSummary::default())
    }

    /// Whether a value of the type is a list, or a list that can be absent. A
    /// view can show the elements of both.
    pub fn is_list(&self, ty: TypeId) -> bool {
        let ty = match self.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        matches!(self.types[ty.0 as usize], TypeDef::Array { .. })
    }

    /// A direct projection of members preserves SPACE-9 entry identity.
    /// Only this exact function returns the unmodified snapshot in source order.
    pub fn member_scan<'a>(&self, operator: &'a Operator) -> Option<&'a [QueryArgument]> {
        let Operator::ApplyWithArguments {
            sources,
            arguments,
            function,
            ..
        } = operator
        else {
            return None;
        };
        let block = &self.functions.get(function.0 as usize)?.body;
        let [
            Instruction {
                operation:
                    Operation::Library {
                        op: LibraryOpId::SPACE_MEMBERS,
                        arguments: args,
                        regex: None,
                    },
                ..
            },
        ] = block.instructions.as_slice()
        else {
            return None;
        };
        (sources.is_empty()
            && args.len() == arguments.len()
            && matches!(args.as_slice(), [] | [ValueId(0)])
            && matches!(block.exit,Exit::Return{value:Some(id)} if id.0 as usize==args.len()))
        .then_some(arguments)
    }

    /// Includes both scalar reads and keyed list scans.
    pub fn reads_space_members(&self) -> bool {
        self.functions.iter().any(|f| f.body.reads_space_members())
    }

    pub fn reads_membership(&self) -> bool {
        self.reads_viewer_role() || self.reads_space_members()
    }

    /// Membership changes can invalidate a view without touching an application row.
    pub fn reads_viewer_role(&self) -> bool {
        self.functions.iter().any(|f| f.body.reads_viewer_role())
    }

    /// A window evaluates after the binding has been projected. Retain the
    /// source only for contracts that call one.
    pub fn reads_window(&self, interface: InterfaceId, field: Option<ExportFieldId>) -> bool {
        self.reads_member_operation(interface, field, |kind| kind == LibraryOpId::MEMBER_WINDOW)
    }

    /// Reports whether a type holds an instance reference at any depth, of
    /// one contract or of any.
    pub fn holds_instance(&self, ty: TypeId, interface: Option<InterfaceId>) -> bool {
        self.holds_reference(ty, |kind| matches!(kind, RefKind::Instance { interface: id } if interface.is_none_or(|i| i == *id)))
    }

    /// Whether a value of this type can refer to a stored row at any depth.
    pub fn holds_row_reference(&self, ty: TypeId) -> bool {
        self.holds_reference(ty, |kind| matches!(kind, RefKind::RowRef { .. }))
    }

    fn holds_reference(&self, ty: TypeId, accepts: impl Fn(&RefKind) -> bool) -> bool {
        let mut seen = super::map::Visited::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.types.get(ty.0 as usize) {
                Some(TypeDef::Reference { kind }) if accepts(kind) => return true,
                Some(TypeDef::Row { fields }) => pending.extend(fields.values().map(|f| f.ty)),
                Some(TypeDef::Record { fields }) => pending.extend(fields.values().map(|f| f.ty)),
                Some(TypeDef::Array { element } | TypeDef::Set { element }) => {
                    pending.push(*element);
                }
                Some(TypeDef::Map { key, value }) => pending.extend([*key, *value]),
                Some(TypeDef::Optional { value } | TypeDef::Available { value }) => {
                    pending.push(*value);
                }
                Some(TypeDef::Union { cases }) => pending.extend(cases.values().copied()),
                _ => {}
            }
        }
        false
    }

    /// Reports whether a mounted child can receive an instance of a contract.
    /// A column is matched by its ID in any row, which can only add a match.
    fn passes_instance(&self, interface: InterfaceId) -> bool {
        let instance = |ty| self.holds_instance(ty, Some(interface));
        let passes = |bindings: &PlanTable<InputId, Binding>| {
            bindings.values().any(|binding| match binding {
                Binding::Input { input } => instance(self.inputs[input].ty),
                Binding::Compute { function } => {
                    let signature = self.functions[function.0 as usize].signature;
                    matches!(self.types[signature.0 as usize],
                        TypeDef::Signature { result, .. } if instance(result))
                }
                Binding::Query { query, .. } => instance(self.queries[query].output.row_type),
                Binding::Collection { relation } => self.relations[relation]
                    .fields
                    .values()
                    .any(|f| instance(f.ty.ty)),
                Binding::Column { field } | Binding::FieldRef { field, .. } => {
                    self.types.iter().any(|ty| {
                        matches!(ty, TypeDef::Row { fields }
                            if fields.get(field).is_some_and(|f| instance(f.ty)))
                    })
                }
                _ => false,
            })
        };
        // A child mounted for each row keeps its bindings on the use.
        if self.sub_plans.values().any(|sub| passes(&sub.bindings)) {
            return true;
        }
        let mut pending: Vec<_> = self.templates.values().map(|t| &t.root).collect();
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => pending.extend(children),
                TemplateNode::Application { bindings, .. } if passes(bindings) => return true,
                _ => {}
            }
        }
        false
    }

    /// A window can replace a full transfer only if no other use needs it.
    /// Older direct reads and handlers can use synthetic scalar inputs. Keep
    /// those whenever a parameter uses the same type.
    pub fn window_only(&self, interface: InterfaceId, field: ExportFieldId) -> bool {
        if !self.reads_window(interface, Some(field))
            || self.passes_instance(interface)
            || self.reads_member_operation(interface, Some(field), |kind| {
                matches!(
                    kind,
                    LibraryOpId::MEMBER_VALUE
                        | LibraryOpId::MEMBER_UNAVAILABLE
                        | LibraryOpId::MEMBER_SYNCING
                )
            })
        {
            return false;
        }
        let ty = self.interface.requires[&interface].outputs[&field].ty.ty;
        !self.queries.values().any(|q| {
            q.nodes.iter().any(|node| {
                matches!(node.operator, Operator::Input { input, .. } if self.inputs[&input].ty == ty)
            }) || q.parameters
                .iter()
                .any(|p| p.ty == ty && matches!(p.source, ParameterSource::Input { .. }))
        }) && !self
            .handlers
            .values()
            .any(|h| h.state.values().any(|input| self.inputs[input].ty == ty))
    }

    fn reads_member_operation(
        &self,
        interface: InterfaceId,
        field: Option<ExportFieldId>,
        accepts: impl Fn(u8) -> bool,
    ) -> bool {
        self.functions.iter().any(|f| {
            f.body.contains_op(|op| {
                let Operation::Library { op, .. } = op else {
                    return false;
                };
                let Some((kind, receiver, export)) = op.member_parts() else {
                    return false;
                };
                accepts(kind)
                    && field.is_none_or(|f| f == export)
                    && matches!(self.types.get(receiver.0 as usize),
                Some(TypeDef::Reference {kind:RefKind::Instance {interface: id}}) if *id==interface)
            })
        })
    }

    /// Reads an export or availability flag through a row-embedded instance handle.
    pub fn reads_member_exports(&self) -> bool {
        self.interface
            .requires
            .values()
            .any(|contract| !contract.outputs.is_empty() || contract.has_member_queries())
            && self.functions.iter().any(|f| f.body.reads_member_export())
    }

    /// Whether one of `views`, or a view that it reads, reads an export of an
    /// instance that a row names or an input holds, or whether that export is
    /// available.
    pub fn shows_member_exports(&self, views: impl IntoIterator<Item = ViewId>) -> bool {
        (!self.interface.member_inputs.is_empty() || self.reads_member_exports())
            && self.reaches_member(
                views,
                |input| self.interface.member_inputs.contains_key(input),
                Block::reads_member_export,
            )
    }

    /// Whether one of `views`, or a view that it reads, reads anything that an
    /// instance provides that a row names or an input holds. The viewer's role
    /// in that instance does not count. `passed` tells the inputs that hold
    /// such an export. Only the lock of a plan names all of them.
    pub fn reads_through_references(
        &self,
        views: impl IntoIterator<Item = ViewId>,
        passed: impl Fn(&InputId) -> bool,
    ) -> bool {
        self.reaches_member(views, passed, Block::reads_member)
    }

    /// Whether `views` read an input that `passed` accepts, or reach a function
    /// that `reads` accepts.
    fn reaches_member(
        &self,
        views: impl IntoIterator<Item = ViewId>,
        passed: impl Fn(&InputId) -> bool,
        reads: impl Fn(&Block) -> bool,
    ) -> bool {
        let mut shown = false;
        let mut pending = Vec::from_iter(views);
        let mut seen = PlanKeys::new();
        let mut functions = PlanKeys::new();
        while let Some(id) = pending.pop() {
            if let Some(view) = self.views.get(&id)
                && seen.insert(id)
                && let Some(query) = self.queries.get(&view.query)
            {
                let mut read = |inputs: &PlanKeys<ViewInput>| {
                    for input in inputs.iter() {
                        match input {
                            ViewInput::View { view } => pending.push(*view),
                            ViewInput::Binding { input } => shown |= passed(input),
                            _ => {}
                        }
                    }
                };
                read(&view.inputs);
                let walk = query.walk_dependencies(self, |query, _| read(&query.inputs));
                functions.extend(walk.functions);
            }
        }
        shown
            || self.reachable(functions).is_some_and(|functions| {
                let mut functions = functions.iter();
                functions.any(|id| reads(&self.functions[id.0 as usize].body))
            })
    }

    /// `functions` with every function that they call, also through a query.
    pub fn reachable(
        &self,
        functions: impl IntoIterator<Item = FunctionId>,
    ) -> Option<PlanKeys<FunctionId>> {
        let mut pending = Vec::from_iter(functions);
        let mut seen = PlanKeys::new();
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                let function = self.functions.get(id.0 as usize)?;
                pending.extend(&function.calls);
                for query in &function.effects.reads.queries {
                    pending.extend(self.queries.get(query)?.dependencies(self).functions);
                }
            }
        }
        Some(seen)
    }
}

record! {
    Instruction {
        result: Option<TypeId>,
        operation: Operation,
    }
}

record! {
    Arm {
        arguments: Vec<ValueId>,
        body: Block,
    }
}

record! {
    /// A structured branch. Depth zero targets the innermost block or loop.
    Branch {
        depth: u32,
        kind: BranchKind,
        arguments: Vec<ValueId>,
    }
}

tagged! {
    BranchKind {
        0 => Leave,
        1 => Continue,
    }
}

tagged! {
    Exit {
        0 => Yield { value: Option<ValueId> },
        1 => Branch { target: Branch },
        2 => BranchIf { condition: ValueId, yes: Branch, no: Branch },
        3 => Return { value: Option<ValueId> },
        4 => Fault { reason: ValueId },
        5 => InvalidValue,
    }
}

tagged! {
    Operation {
        0 => Constant { [constant: ConstantId] },
        1 => Not { [value: ValueId] },
        2 => BoolEq { [left: ValueId, right: ValueId] },
        3 => NumberArithmetic { op: Arithmetic, left: ValueId, right: ValueId },
        4 => IntArithmetic { op: Arithmetic, left: ValueId, right: ValueId },
        5 => DecimalArithmetic { op: Arithmetic, left: ValueId, right: ValueId,
                                 scale: u32, rounding: Option<Rounding> },
        6 => NumberCompare { op: Comparison, left: ValueId, right: ValueId },
        7 => IntCompare { op: Comparison, left: ValueId, right: ValueId },
        8 => DecimalCompare { op: Comparison, left: ValueId, right: ValueId },
        9 => NumberNegate { [value: ValueId] },
        10 => IntNegate { [value: ValueId] },
        11 => DecimalNegate { [value: ValueId] },
        12 => Convert { from: NumericType, to: NumericType, value: ValueId, loss: ConversionLoss },
        // `regex` names the constant operand: a regular expression, or a JSON shape.
        13 => Library { [op: LibraryOpId] arguments: Vec<ValueId>, regex: Option<ConstantId> },
        14 => RecordNew { fields: Vec<RecordEntry> },
        15 => RecordGet { [record: ValueId, field: u32] },
        16 => RecordWith { [record: ValueId] fields: Vec<RecordEntry> },
        17 => OptionalNone,
        18 => OptionalSome { [value: ValueId] },
        19 => OptionalIsSome { [value: ValueId] },
        20 => OptionalGet { [value: ValueId] },
        21 => UnionNew { [tag: u32, value: ValueId] },
        22 => UnionTag { [value: ValueId] },
        23 => UnionGet { [union: ValueId, tag: u32] },
        24 => EnumEq { [left: ValueId, right: ValueId] },
        25 => ArrayNew { elements: Vec<ValueId> },
        26 => ArrayLen { [array: ValueId] },
        27 => ArrayGet { [array: ValueId, index: ValueId] out_of_range: OutOfRange },
        28 => ArrayPush { [array: ValueId, value: ValueId] },
        29 => ArraySet { [array: ValueId, index: ValueId, value: ValueId] },
        30 => ArraySlice { [array: ValueId, start: ValueId] end: Option<ValueId> },
        31 => ArrayConcat { arrays: Vec<ValueId> },
        32 => MapNew { entries: Vec<MapEntry> },
        33 => MapGet { [map: ValueId, key: ValueId] },
        34 => MapSet { [map: ValueId, key: ValueId, value: ValueId] },
        35 => MapHas { [map: ValueId, key: ValueId] },
        36 => MapDelete { [map: ValueId, key: ValueId] },
        37 => MapSize { [map: ValueId] },
        38 => MapEntries { [map: ValueId] },
        39 => SetNew { values: Vec<ValueId> },
        40 => SetAdd { [set: ValueId, value: ValueId] },
        41 => SetHas { [set: ValueId, value: ValueId] },
        42 => SetDelete { [set: ValueId, value: ValueId] },
        43 => SetSize { [set: ValueId] },
        44 => SetValues { [set: ValueId] },
        45 => RefEq { [left: ValueId, right: ValueId] },
        46 => RowGet { [row: ValueId, field: FieldId] },
        47 => RowExists { [row: ValueId] },
        48 => FieldGet { [reference: ValueId] },
        49 => Query { [query: QueryId] arguments: Vec<ValueId>, cardinality: Cardinality },
        50 => RowCreate { [relation: RelationId] site: SiteId, record: ValueId },
        51 => RowSet { [row: ValueId, field: FieldId, value: ValueId] },
        52 => RowRemove { [row: ValueId] },
        53 => FieldSet { [reference: ValueId, value: ValueId] },
        54 => CollectionAppend { [collection: ValueId, value: ValueId] },
        55 => CollectionInsert { [collection: ValueId, value: ValueId, before: ValueId] },
        56 => CollectionMove { [collection: ValueId, occurrence: ValueId] before: Option<ValueId> },
        57 => CollectionRemove { [collection: ValueId, occurrence: ValueId] },
        58 => InstanceCreate { [sub_plan: SubPlanUseId] bindings: PlanTable<InputId, ValueId> },
        59 => PatternRef { [sub_plan: SubPlanUseId] },
        60 => PatternBind { [reference: ValueId] bindings: PlanTable<InputId, ValueId> },
        61 => InstanceCreateRef { [sub_plan: SubPlanUseId, reference: ValueId]
                                  bindings: PlanTable<InputId, ValueId> },
        62 => LabelMeets { [value: ValueId, requirement: PolicyId] },
        63 => ReasonOf { [input: ParameterId] },
        64 => Send { [handler: HandlerId, event: ValueId] },
        65 => Enqueue { [effect: EffectId, request: ValueId] },
        66 => SendMember { [member: ValueId, interface: InterfaceId, verb: VerbId, event: ValueId] },
        67 => SendVerb { [reference: ValueId, event: ValueId] },
        68 => Context { value: ContextValue },
        69 => LocalGet { [local: LocalId] },
        70 => LocalSet { [local: LocalId, value: ValueId] },
        71 => Block { arm: Box<Arm> },
        72 => If { [condition: ValueId] yes: Box<Arm>, no: Box<Arm> },
        73 => Switch { [value: ValueId] arms: PlanTable<u32, Arm>, default: Option<Box<Arm>> },
        74 => Loop { initial: Vec<ValueId>, body: Box<Block> },
        75 => Call { [function: FunctionId] arguments: Vec<ValueId> },
        76 => ToVector { [numbers: ValueId] },
        77 => Distance { [left: ValueId, right: ValueId] metric: Metric },
        78 => TextSearch { [query: QueryId] arguments: Vec<ValueId> },
        79 => Nearest { [query: QueryId] arguments: Vec<ValueId> },
        80 => Copy { [value: ValueId] },
        81 => QueryRef { [reference: ValueId] arguments: Vec<ValueId>, cardinality: Cardinality },
        82 => ArrayPop { [array: ValueId] },
        83 => ArrayShift { [array: ValueId] },
        84 => ArraySplice { [array: ValueId, start: ValueId, delete: ValueId] insert: Vec<ValueId> },
        85 => ArrayReverse { [array: ValueId] },
        86 => ArrayFill { [array: ValueId, value: ValueId, start: ValueId] end: Option<ValueId> },
        // `compare` takes two elements, and then the captures.
        87 => ArraySort { [array: ValueId, compare: FunctionId] captures: Vec<ValueId> },
        88 => MapClear { [map: ValueId] },
        89 => SetClear { [set: ValueId] },
        90 => CollectionRead { [collection: ValueId] },
        91 => OutputRead { [output: ValueId] cardinality: Cardinality },
        92 => ReasonIs { [value: ValueId] reason: UnavailableReason },
        93 => CollectionPointRead { [collection: ValueId, reference: ValueId] },
        94 => Null,
        95 => ContextNumber { [value: ValueId] },
        96 => RequireIntegrity { [value: ValueId, meets: ValueId] },
        97 => SearchRanks { [keys: ValueId, target: ValueId] spec: SearchSpec },
        98 => RowScan { [relation: RelationId] },
        99 => RowResolve { [relation: RelationId, row: ValueId] },
        100 => RowMoveAfter { [row: ValueId, previous: ValueId] },
        // Snapshot response to a derived embedding request, in error, pending, result order.
        101 => Embedding { sink: String, text: ValueId },
        102 => BlobType { [value: ValueId] },
        103 => BlobSize { [value: ValueId] },
        104 => BlobEq { [left: ValueId, right: ValueId] },
        105 => PrincipalOf { [kind: u32] values: Vec<ValueId> },
        106 => RowProbe { [relation: RelationId, row: ValueId, field: FieldId] reason: Option<UnavailableReason> },
        107 => MyRole { [viewer: ValueId] reference: Option<ValueId> },
        108 => RowSeek { [relation: RelationId, index: SearchIndexId] values: Vec<ValueId>, first: bool },
        109 => Issue { [rule: RuleId, event: ValueId, key: ValueId] owner: Option<ValueId> },
        // The stored response to the request a demand rule's query computes for these rows.
        110 => Request { [rule: RuleId] arguments: Vec<ValueId>, owner: Option<ValueId> },
        111 => Space { action: SpaceAction, subject: Option<ValueId> },
    } operands([0u32; 4])
}

record! {
    RecordEntry {
        field: u32,
        value: ValueId,
    }
}

record! {
    MapEntry {
        key: ValueId,
        value: ValueId,
    }
}

tagged! {
    OutOfRange {
        0 => Fault,
        1 => Absent,
    }
}

tagged! {
    Cardinality {
        0 => Many,
        1 => OptionalRow,
    }
}

tagged! {
    Arithmetic {
        0 => Add,
        1 => Subtract,
        2 => Multiply,
        3 => Divide,
        4 => Remainder,
        5 => Power,
    }
}

tagged! {
    Comparison {
        0 => Equal,
        1 => NotEqual,
        2 => Less,
        3 => LessEqual,
        4 => Greater,
        5 => GreaterEqual,
    }
}

tagged! {
    NumericType {
        0 => Number,
        1 => Int,
        2 => Decimal { scale: u32 },
    }
}

tagged! {
    Rounding {
        0 => TowardZero,
        1 => Floor,
        2 => Ceiling,
        3 => HalfEven,
        4 => HalfAwayFromZero,
    }
}

tagged! {
    ConversionLoss {
        0 => Fault,
        1 => Round { rounding: Rounding },
        2 => Saturate,
    }
}

record! {
    #[derive(Default)]
    ReadSummary {
        relations: PlanKeys<RelationId>,
        fields: PlanKeys<FieldUse>,
        through_parameters: PlanTable<ParameterId, PlanKeys<FieldId>>,
        queries: PlanKeys<QueryId>,
        inputs: PlanKeys<InputId>,
    }
}

record! {
    #[derive(Default)]
    EffectSummary {
        reads: ReadSummary,
        writes: PlanKeys<FieldUse>,
        writes_through_parameters: PlanTable<ParameterId, PlanKeys<FieldId>>,
        creates: PlanKeys<RelationId>,
        creates_instances: PlanKeys<SubPlanUseId>,
        removes: PlanKeys<RelationId>,
        sends: PlanKeys<EventTarget>,
        effects: PlanKeys<EffectId>,
        context: PlanKeys<ContextValue>,
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    FieldUse {
        relation: RelationId,
        field: FieldId,
    }
}

tagged! {
    #[derive(Copy, Ord, PartialOrd)]
    SpaceAction {
        0 => GiveReader,
        1 => GiveWriter,
        2 => GiveOwner,
        3 => Take,
        4 => Leave,
        5 => Delete,
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    EventTarget {
        0 => Handler { handler: HandlerId },
        1 => Member { interface: InterfaceId, verb: VerbId },
        2 => VerbParameter { parameter: ParameterId },
        3 => Space { action: SpaceAction },
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    ContextValue {
        0 => Principal,
        1 => Time,
        2 => Random,
        3 => Owner,
        4 => SessionKey,
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    InstructionSite {
        function: FunctionId,
        block_path: Vec<u32>,
        instruction: u32,
    }
}

tagged! {
    SearchSpec {
        0 => Text { weights: Option<Vec<Number>>, any: bool, prefix: bool },
        1 => Vector { metric: Metric },
    }
}

/// LANG-94 intrinsics take an authenticated field reference. Reads return
/// ordinary plan values. Apply returns the replacement for a checked FieldSet.
impl LibraryOpId {
    pub const MEMBER_VALUE: u8 = 0xf0;
    pub const MEMBER_VERSION: u8 = 0xf1;
    pub const MEMBER_RANGE: u8 = 0xf2;
    pub const MEMBER_VIEW: u8 = 0xf3;
    pub const MEMBER_UNAVAILABLE: u8 = 0xf4;
    pub const VIEW_UNAVAILABLE: u8 = 0xf5;
    pub const MEMBER_QUERY: u8 = 0xf6;
    pub const MEMBER_WINDOW: u8 = 0xf7;
    /// Whether a member's source is still loading or cannot be reached.
    pub const MEMBER_SYNCING: u8 = 0xf8;
    pub const SPACE_MEMBERS: Self = Self(0xffff_0106);
    pub const VIEWER_MEMBERS: Self = Self(0xffff_0107);
    pub const UNAVAILABLE: Self = Self(0xffff_0105);

    /// Reads a string as JSON of the type that its constant operand describes.
    pub const JSON_PARSE: Self = Self(0xffff_0108);
    /// Writes a value of the type that its constant operand describes.
    pub const JSON_STRINGIFY: Self = Self(0xffff_0109);
    /// Reads a value of type `unknown` as the type that its constant operand
    /// describes. The result holds the value, or the reason that it does not fit.
    pub const JSON_DECODE: Self = Self(0xffff_010a);

    /// Reports whether the constant operand is the shape of a type.
    pub fn is_json(self) -> bool {
        matches!(
            self,
            Self::JSON_PARSE | Self::JSON_STRINGIFY | Self::JSON_DECODE
        )
    }

    /// Read a named export through the authenticated member snapshot. The
    /// high byte selects the operation. The remaining bits identify the
    /// contract and field, so a handle cannot select its own contract.
    pub fn member(kind: u8, interface: TypeId, field: ExportFieldId) -> Option<Self> {
        ((Self::MEMBER_VALUE..=Self::MEMBER_SYNCING).contains(&kind)
            && interface.0 < 4096
            && field.0 < 4096)
            .then_some(Self(((kind as u32) << 24) | (interface.0 << 12) | field.0))
    }
    pub fn member_parts(self) -> Option<(u8, TypeId, ExportFieldId)> {
        let kind = (self.0 >> 24) as u8;
        (Self::MEMBER_VALUE..=Self::MEMBER_SYNCING)
            .contains(&kind)
            .then_some((
                kind,
                TypeId((self.0 >> 12) & 4095),
                ExportFieldId(self.0 & 4095),
            ))
    }

    pub const TEXT_VERSION: Self = Self(0xffff_0100);
    pub const TEXT_ANCHORS: Self = Self(0xffff_0101);
    pub const TEXT_ANCHOR: Self = Self(0xffff_0102);
    pub const TEXT_RANGE: Self = Self(0xffff_0103);
    pub const TEXT_APPLY: Self = Self(0xffff_0104);

    pub fn is_text_field(self) -> bool {
        matches!(
            self,
            Self::TEXT_VERSION
                | Self::TEXT_ANCHORS
                | Self::TEXT_ANCHOR
                | Self::TEXT_RANGE
                | Self::TEXT_APPLY
        )
    }
}
