//! Sender admission, delivery and commit checks under the current space policy.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use commonfabric_core_ir::plan::{ExecutablePlan, FieldUse, HandlerId, Scope};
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

/// Returns the scope of a write, including an override on a shared row.
pub fn write_scope(plan: &ExecutablePlan, change: &crate::runtime::Change) -> Option<Scope> {
    use crate::runtime::Change;
    match change {
        Change::Set(key, field, _) => {
            let column = FieldUse {
                relation: key.relation,
                field: *field,
            };
            Some(
                plan.interface
                    .field_scopes
                    .get(&column)
                    .copied()
                    .unwrap_or(plan.relations[&key.relation].scope),
            )
        }
        Change::Create(key, _) | Change::Remove(key) | Change::MoveAfter(key, _) => {
            Some(plan.relations[&key.relation].scope)
        }
        Change::CreateInstance { .. } | Change::Collection(_) => Some(Scope::PerSpace),
        Change::Send(..) | Change::SendMember(..) | Change::SendVerb(..) | Change::Enqueue(..) => {
            None
        }
    }
}

/// Filters both the described interface and the verbs admitted for execution.
pub fn admit_sender_verb(
    role: Role,
    verb_declared_role: Option<Role>,
    sender_role_enabled: bool,
) -> bool {
    // RULING-PENDING(SHARE-14)
    (role != Role::Sender || sender_role_enabled)
        && role >= verb_declared_role.unwrap_or(Role::Reader)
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

/// Requires a current owner with clearance for the complete proposed label.
pub fn check_sender_write_owner_readable(
    role: Role,
    write_label: &FactoredLabel,
    space_owners: impl IntoIterator<Item = PrincipalId>,
    mut evaluator: impl FnMut(PrincipalId, &FactoredLabel) -> bool,
) -> Result<(), ReasonClass> {
    // RULING-PENDING(SHARE-16)
    if role == Role::Sender
        && !space_owners
            .into_iter()
            .any(|owner| evaluator(owner, write_label))
    {
        return Err(ReasonClass::Policy);
    }
    Ok(())
}

impl SpaceInstance {
    /// Checks admission against the actor's effective role at this position.
    pub fn admits_verb(&self, actor: PrincipalId, declared: Option<Role>) -> bool {
        self.role(actor)
            .is_some_and(|role| admit_sender_verb(role, declared, self.sender_role_enabled))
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

    /// Rechecks the verb and every write against the live relation at commit.
    pub fn check_sender_commit<'a>(
        &self,
        actor: PrincipalId,
        declared: Option<Role>,
        writes: impl IntoIterator<Item = &'a FactoredLabel>,
        mut evaluator: impl FnMut(PrincipalId, &FactoredLabel) -> bool,
    ) -> Result<(), ReasonClass> {
        let role = self.require_role(actor)?;
        if !admit_sender_verb(role, declared, self.sender_role_enabled) {
            let required = declared.unwrap_or(Role::Reader);
            return Err(ReasonClass::missing_role(Some(role), required));
        }
        for label in writes {
            check_sender_write_owner_readable(role, label, self.owners(), &mut evaluator)?;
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
