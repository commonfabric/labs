//! Decides which stored handlers a browser can replay from the rows on a page.

use commonfabric_core_ir::plan::*;

use crate::BootstrapLibraryOp;

/// Checks the handler and every function it can call. The verifier charges the
/// walk to the plan. The compiler uses the same decision when it binds a control.
pub fn predictable(
    plan: &ExecutablePlan,
    id: HandlerId,
    mut charge: impl FnMut(usize) -> bool,
) -> bool {
    let Some(handler) = plan.handlers.get(&id) else {
        return false;
    };
    let effects = &handler.effects;
    if !charge(1 + handler.state.len())
        || plan.interface.reviewed_writers.contains(&id)
        || plan.interface.trusted_actions.contains_key(&id)
        || plan.interface.owner_handlers.contains(&id)
        || plan.interface.event_floors.contains_key(&id)
        || plan.interface.member_requirements.contains_key(&id)
        || handler.state.values().any(|input| {
            plan.inputs
                .get(input)
                .is_none_or(|def| def.wish.is_some() || def.requires_integrity.is_some())
        })
        || !effects.effects.is_empty()
        || !effects.sends.is_empty()
        || !effects.creates_instances.is_empty()
        || !effects.reads.queries.is_empty()
        || effects
            .context
            .iter()
            .any(|context| !matches!(context, ContextValue::Principal | ContextValue::Time))
    {
        return false;
    }
    // The browser knows who may read a value, so it can check a rule about
    // readers. It has no evidence of who wrote a value or how.
    let readers_only = |id: PolicyId| {
        plan.policies.get(&id).is_some_and(|rule| {
            rule.integrity == IntegrityExpr::None
                && rule.authorship.is_none()
                && rule.represented_principal.is_none()
                && rule.authorized_writers.is_none()
        })
    };
    // A writable input names its column by row type. Several relations
    // can share the type, so all possible destinations must be ordinary.
    let ordinary = |relation: &RelationDef, field| {
        relation.policies.authorized_writers.is_none()
            && relation.fields.get(&field).is_some_and(|column| {
                // The write also records who wrote the value if a floor asks for
                // it, even where another policy decides about the write.
                let rules = [
                    relation.policies.declared_floor,
                    column.floor,
                    column.write_policy(&relation.policies),
                    column.ty.requires_integrity,
                ];
                rules.into_iter().flatten().all(readers_only)
            })
    };
    for write in &effects.writes {
        if !charge(1)
            || !plan
                .relations
                .get(&write.relation)
                .is_some_and(|r| ordinary(r, write.field))
        {
            return false;
        }
    }
    for (&parameter, fields) in &effects.writes_through_parameters {
        let Some(input) = handler
            .state
            .get(&parameter)
            .and_then(|id| plan.inputs.get(id))
        else {
            return false;
        };
        let Some(TypeDef::Reference { kind }) = plan.types.get(input.ty.0 as usize) else {
            return false;
        };
        let (row, column) = match *kind {
            RefKind::Writable { row_type, field } | RefKind::FieldRef { row_type, field } => {
                (row_type, Some(field))
            }
            RefKind::RowRef { row_type } => (row_type, None),
            _ => return false,
        };
        if !charge(plan.relations.len()) {
            return false;
        }
        for relation in plan.relations.values().filter(|r| r.row_type == row) {
            if !charge(1 + fields.len())
                || column.is_some_and(|field| !ordinary(relation, field))
                || fields.iter().any(|&field| !ordinary(relation, field))
            {
                return false;
            }
        }
    }
    for id in effects.creates.iter().chain(&effects.removes) {
        let Some(relation) = plan.relations.get(id) else {
            return false;
        };
        if !charge(1 + relation.fields.len())
            || relation.policies.authorized_writers.is_some()
            || effects.creates.contains(id)
                && relation
                    .fields
                    .keys()
                    .any(|&field| !ordinary(relation, field))
        {
            return false;
        }
    }
    let mut pending = vec![handler.function];
    let mut seen = PlanKeys::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(function) = plan.functions.get(id.0 as usize) else {
            return false;
        };
        if !charge(1 + function.calls.len()) {
            return false;
        }
        pending.extend(&function.calls);
        let mut needs = Needs::default();
        let mut available = true;
        function.body.operations(&mut |op| {
            // A page can hold a shared list, or the list of its own person
            // (CLIENT-49). A stored write from a tab list needs the server to
            // check which rows the event could state (CLIENT-53).
            match op {
                Operation::RowScan { relation } | Operation::RowSeek { relation, .. }
                    if plan.relations.get(relation).is_some_and(|def| {
                        def.scope != Scope::PerSession && def.source == RelationSource::Stored
                    }) => {}
                _ => needs.add(plan, op),
            }
            available &= charge(1)
                && !matches!(
                    op,
                    Operation::Embedding { .. }
                        | Operation::Request { .. }
                        | Operation::Issue { .. }
                        | Operation::MyRole { .. }
                );
        });
        if !available
            || needs.server
            || needs.elsewhere
            || needs.members
            || needs.lookup
            || needs.whole_list
        {
            return false;
        }
    }
    true
}

/// The field of another instance that `op` reads, if it reads its value or
/// whether the person may read it.
pub fn member_field(
    plan: &ExecutablePlan,
    op: LibraryOpId,
) -> Option<(InterfaceId, ExportFieldId)> {
    let (kind, receiver, field) = op.member_parts()?;
    let TypeDef::Reference {
        kind: RefKind::Instance { interface },
    } = *plan.types.get(receiver.0 as usize)?
    else {
        return None;
    };
    matches!(
        kind,
        LibraryOpId::MEMBER_VALUE | LibraryOpId::MEMBER_UNAVAILABLE | LibraryOpId::MEMBER_SYNCING
    )
    .then_some((interface, field))
}

/// The fields of other instances that `functions`, and the functions that they
/// call, read.
pub fn member_fields(
    plan: &ExecutablePlan,
    functions: impl IntoIterator<Item = FunctionId>,
) -> PlanKeys<(InterfaceId, ExportFieldId)> {
    let mut found = PlanKeys::new();
    let mut pending: Vec<_> = functions.into_iter().collect();
    let mut seen = PlanKeys::new();
    while let Some(id) = pending.pop() {
        let Some(function) = plan.functions.get(id.0 as usize) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        pending.extend(&function.calls);
        function.body.operations(&mut |operation| {
            if let Operation::Library { op, .. } = operation
                && let Some(field) = member_field(plan, *op)
            {
                found.insert(field);
            }
        });
    }
    found
}

/// What at least one of some functions does.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Needs {
    /// It reads a role, the members, a view, a query or an editable text of an
    /// instance or a space that a reference names.
    pub elsewhere: bool,
    /// It reads a field of an instance that a reference names, or whether the
    /// person may read that field.
    pub members: bool,
    /// It calls an operation that only the server has.
    pub server: bool,
    /// It finds rows by the value of a field.
    pub lookup: bool,
    /// It reads a whole list in another way.
    pub whole_list: bool,
    /// It reads, adds, moves or removes a row that it is given.
    pub row: bool,
}

impl Needs {
    /// Adds what a single instruction needs, apart from the types of its operands.
    pub fn add(&mut self, plan: &ExecutablePlan, operation: &Operation) {
        match operation {
            Operation::MyRole { reference, .. } => self.elsewhere |= reference.is_some(),
            Operation::Library { op, arguments, .. } => {
                self.server |= BootstrapLibraryOp::server_only(op.0);
                let member = member_field(plan, *op).is_some();
                self.members |= member;
                self.elsewhere |= match *op {
                    LibraryOpId::SPACE_MEMBERS => !arguments.is_empty(),
                    // The first argument is the viewer.
                    LibraryOpId::VIEWER_MEMBERS => arguments.len() > 1,
                    op => !member && op.member_parts().is_some(),
                };
            }
            Operation::OutputRead { .. } => self.server = true,
            Operation::RowSeek { .. } => self.lookup = true,
            Operation::RowScan { .. }
            | Operation::CollectionRead { .. }
            | Operation::QueryRef { .. }
            | Operation::TextSearch { .. }
            | Operation::Nearest { .. }
            | Operation::SearchRanks { .. } => self.whole_list = true,
            Operation::Query { query, .. } => {
                self.whole_list |= plan.queries.get(query).is_none_or(|q| !q.reads_presence());
            }
            Operation::CollectionPointRead { .. }
            | Operation::RowExists { .. }
            | Operation::RowCreate { .. }
            | Operation::RowSet { .. }
            | Operation::RowProbe { .. }
            | Operation::RowMoveAfter { .. }
            | Operation::RowResolve { .. }
            | Operation::RowRemove { .. }
            | Operation::CollectionAppend { .. }
            | Operation::CollectionInsert { .. }
            | Operation::CollectionMove { .. }
            | Operation::CollectionRemove { .. } => self.row = true,
            _ => {}
        }
    }
}
