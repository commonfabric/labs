//! Sender admission, delivery and commit checks under the current space policy.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use commonfabric_core_ir::plan::{ExecutablePlan, FieldUse, HandlerId, RefKind, Scope, TypeDef};
use commonfabric_core_kernel::{Atom, Clearance, FactoredLabel};
use commonfabric_core_store::schema::outcome::ReasonClass;

use super::{PrincipalId, Role, SpaceInstance};

/// Returns the role declared by the author for the handler.
pub fn declared_role(plan: &ExecutablePlan, handler: HandlerId) -> Option<Role> {
    if plan.interface.owner_handlers.contains(&handler) {
        Some(Role::Owner)
    } else if plan.interface.sender_handlers.contains(&handler) {
        Some(Role::Sender)
    } else {
        None
    }
}

/// Returns the role needed to store one write. A handler's declaration
/// authorizes its writes in place of the default for their scope (SHARE-22).
pub fn needed_role(scope: Scope, declared: Option<Role>) -> Option<Role> {
    match scope {
        Scope::PerSession => None,
        Scope::PerUser => Some(declared.unwrap_or(Role::Reader)),
        Scope::PerSpace => Some(declared.unwrap_or(Role::Writer)),
    }
}

fn field_scope(plan: &ExecutablePlan, column: &FieldUse) -> Scope {
    plan.interface
        .field_scopes
        .get(column)
        .copied()
        .unwrap_or(plan.relations[&column.relation].scope)
}

/// Returns the role for all possible writes of a response. The service must
/// receive the request before the handler can choose which writes to make.
pub fn response_role(plan: &ExecutablePlan, receiver: HandlerId) -> Role {
    let declared = declared_role(plan, receiver);
    let handler = &plan.handlers[&receiver];
    let effects = &handler.effects;
    let mut required = declared.unwrap_or(Role::Reader);
    let mut include = |scope| {
        if let Some(role) = needed_role(scope, declared) {
            required = required.max(role);
        }
    };
    for field in &effects.writes {
        include(field_scope(plan, field));
    }
    for id in effects.creates.iter().chain(&effects.removes) {
        include(plan.relations[id].scope);
    }
    if !effects.creates_instances.is_empty() {
        include(Scope::PerSpace);
    }
    // A reference can point to any relation with its row type. The answer
    // has not arrived yet, so the handler has not chosen a row.
    for (parameter, fields) in &effects.writes_through_parameters {
        let input = handler
            .state
            .get(parameter)
            .and_then(|id| plan.inputs.get(id));
        let ty = input.map(|input| &plan.types[input.ty.0 as usize]);
        let Some(TypeDef::Reference {
            kind:
                RefKind::RowRef { row_type }
                | RefKind::FieldRef { row_type, .. }
                | RefKind::Writable { row_type, .. },
        }) = ty
        else {
            include(Scope::PerSpace);
            continue;
        };
        let mut found = false;
        for (&relation, def) in &plan.relations {
            if def.row_type == *row_type {
                found = true;
                for &field in fields {
                    include(field_scope(plan, &FieldUse { relation, field }));
                }
            }
        }
        if !found {
            include(Scope::PerSpace);
        }
    }
    required
}

/// Returns the scope of a write, including an override on a shared row.
pub fn write_scope(plan: &ExecutablePlan, change: &crate::runtime::Change) -> Option<Scope> {
    use crate::runtime::Change;
    match change {
        Change::Set(key, field, _) => {
            let column = FieldUse {
                relation: key.relation,
                field: *field,
            };
            Some(field_scope(plan, &column))
        }
        Change::Create(key, _) | Change::Remove(key) | Change::MoveAfter(key, _) => {
            Some(plan.relations[&key.relation].scope)
        }
        Change::CreateInstance { .. } | Change::Collection(_) => Some(Scope::PerSpace),
        Change::Space(..)
        | Change::Send(..)
        | Change::SendMember(..)
        | Change::SendVerb(..)
        | Change::Enqueue(..) => None,
    }
}

/// Filters both the described interface and the verbs admitted for execution.
pub fn admit_sender_verb(role: Role, verb_declared_role: Option<Role>) -> bool {
    role >= verb_declared_role.unwrap_or(Role::Reader)
}

/// Authenticated user name and current kernel clearance for a delivery.
pub struct RowViewer<'a> {
    pub user: &'a str,
    pub clearance: &'a Clearance,
}

/// Requires a named sender in the row's confidentiality clauses in addition
/// to the ordinary kernel decision. Authorship alone grants no visibility.
pub fn sender_may_read_row(role: Role, actor: RowViewer<'_>, row_label: &FactoredLabel) -> bool {
    actor.clearance.allows(row_label)
        && (role != Role::Sender
            || row_label
                .confidentiality()
                .iter()
                .flatten()
                .any(|atom| matches!(atom, Atom::User(name) if name == actor.user)))
}

/// Filters outcome delivery by authenticated recipient before revealing any fields.
pub fn may_read_outcome(actor: PrincipalId, origin: PrincipalId) -> bool {
    actor == origin
}

impl SpaceInstance {
    /// Checks admission against the actor's effective role at this position.
    pub fn admits_verb(&self, actor: PrincipalId, declared: Option<Role>) -> bool {
        self.role(actor)
            .is_some_and(|role| admit_sender_verb(role, declared))
    }

    /// Applies the same unreadable-row refusal to a missing row, an unnamed
    /// sender, and a failed kernel decision on a read or subscription.
    pub fn check_row_read(
        &self,
        actor: PrincipalId,
        viewer: RowViewer<'_>,
        row: Option<&FactoredLabel>,
    ) -> Result<(), ReasonClass> {
        let role = self.require_role(actor)?;
        if row.is_some_and(|label| sender_may_read_row(role, viewer, label)) {
            Ok(())
        } else {
            Err(ReasonClass::NotFound)
        }
    }

    /// Rechecks the verb against the current membership at commit.
    pub fn check_sender_commit(
        &self,
        actor: PrincipalId,
        declared: Option<Role>,
    ) -> Result<(), ReasonClass> {
        let role = self.require_role(actor)?;
        if !admit_sender_verb(role, declared) {
            let required = declared.unwrap_or(Role::Reader);
            return Err(ReasonClass::missing_role(Some(role), required));
        }
        Ok(())
    }
}

/// Independent bounds for one share of a space's event queue.
#[derive(Clone, Copy)]
pub struct QueueLimits {
    pub slots: usize,
    pub per_principal_per_second: u32,
}

/// Transient refusal before admission. The event identifier remains unused.
#[derive(Debug, Eq, PartialEq)]
pub struct Busy;

/// Holds one slot until the event leaves the queue.
#[must_use]
#[derive(Debug)]
pub struct QueueSlot(Arc<AtomicUsize>);

impl Drop for QueueSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Share {
    limits: QueueLimits,
    used: Arc<AtomicUsize>,
    second: u64,
    counts: HashMap<PrincipalId, u32>,
}

impl Share {
    fn new(limits: QueueLimits) -> Self {
        Self {
            limits,
            used: Arc::default(),
            second: 0,
            counts: HashMap::new(),
        }
    }
}

/// Accounts for senders and members independently within one space.
pub struct SenderQueueQuota {
    senders: Share,
    members: Share,
}

impl SenderQueueQuota {
    /// Creates separate capacity and rate budgets for the two shares.
    pub fn new(senders: QueueLimits, members: QueueLimits) -> Self {
        Self {
            senders: Share::new(senders),
            members: Share::new(members),
        }
    }

    /// Charges a successful admission against a fixed one-second window.
    /// The host supplies monotone time and retains the returned slot while queued.
    pub fn admit(
        &mut self,
        role: Role,
        actor: PrincipalId,
        now_ms: u64,
    ) -> Result<QueueSlot, Busy> {
        let share = if role == Role::Sender {
            &mut self.senders
        } else {
            &mut self.members
        };
        if share.used.load(Ordering::Relaxed) >= share.limits.slots
            || share.limits.per_principal_per_second == 0
        {
            return Err(Busy);
        }
        let second = now_ms / 1000;
        if second > share.second {
            share.second = second;
            share.counts.clear();
        }
        let count = share.counts.entry(actor).or_default();
        if *count >= share.limits.per_principal_per_second {
            return Err(Busy);
        }
        *count += 1;
        share.used.fetch_add(1, Ordering::Relaxed);
        Ok(QueueSlot(Arc::clone(&share.used)))
    }
}
