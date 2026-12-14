//! The reserved space instance. The directory opens it under the space
//! writer lock before routing any messages or evaluating stored plans.

pub mod admin;
mod evidence;
pub mod following;
mod invitations;
mod projection;
mod sender;
mod transaction;
mod verbs;
mod views;

use std::collections::HashSet;

use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_store::{
    binding::{Error, Result, Store},
    schema::outcome::ReasonClass,
};

pub use admin::*;
pub use commonfabric_core_store::{
    events::PrincipalId,
    members::{Member, Members, Role, Subject},
};
pub use evidence::*;
pub use invitations::*;
pub use sender::*;
pub use transaction::Call;
pub use verbs::*;
pub use views::*;

/// Reserved entity selected before any plan lookup (SPACE-16, SPACE-21).
pub const SPACE_INSTANCE: &str = "~space";

/// Fixed views exposed by the reserved entity.
pub const SPACE_VIEWS: [&str; 14] = [
    "me",
    "space",
    "members",
    "changes",
    "invitation",
    "invitations",
    "redemptions",
    "lineages",
    "instances",
    "history",
    "branches",
    "names",
    "row",
    "delegations",
];

/// Built-in verb names and permanent wire identifiers for description.
pub const SPACE_VERBS: [(&str, SpaceVerbId); 20] = [
    ("grant", SpaceVerbId::Grant),
    ("revoke", SpaceVerbId::Revoke),
    ("leave", SpaceVerbId::Leave),
    ("delete", SpaceVerbId::Delete),
    ("invite", SpaceVerbId::Invite),
    ("withdraw", SpaceVerbId::Withdraw),
    ("redeem", SpaceVerbId::Redeem),
    ("instantiate", SpaceVerbId::Instantiate),
    ("bind", SpaceVerbId::Bind),
    ("remove", SpaceVerbId::Remove),
    ("forget", SpaceVerbId::Forget),
    ("branch", SpaceVerbId::Branch),
    ("merge", SpaceVerbId::Merge),
    ("discard", SpaceVerbId::Discard),
    ("undo", SpaceVerbId::Undo),
    ("recover", SpaceVerbId::Recover),
    ("name", SpaceVerbId::Name),
    ("unname", SpaceVerbId::Unname),
    ("record-delegation", SpaceVerbId::RecordDelegation),
    ("revoke-delegation", SpaceVerbId::RevokeDelegation),
];

/// Immutable fields from the genesis admitted by the directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Genesis {
    pub space_id: [u8; 32],
    pub first_owner: PrincipalId,
    pub root_lineage: Option<LineageId>,
    pub created_at_ms: i64,
}

/// Session facts supplied by the authenticated host, independent of the event.
#[derive(Clone, Copy, Debug)]
pub struct Session {
    pub principal: PrincipalId,
    pub session_signing_key: [u8; 32],
    pub acts_for: bool,
}

/// Exclusive writer and projections derived from the committed space.
pub struct SpaceInstance {
    store: Store,
    metadata: Space,
    founder: PrincipalId,
    journal: Option<transaction::IngressJournal>,
    sender_role_enabled: bool,
    position: u64,
    admin: admin::Administration,
    settings: InvitationSettings,
    changes: Vec<MembershipChange>,
    subjects: HashSet<Subject>,
    call: Option<Call>,
    fenced: bool,
}

impl SpaceInstance {
    /// Creates the space and its first owner in the same database transaction.
    pub fn create(mut store: Store, genesis: Genesis, sender_role_enabled: bool) -> Result<Self> {
        if store.space_genesis()?.is_some() {
            return Err(Error::Format("Existing space"));
        }
        store.initialize_space(commonfabric_core_store::space::Genesis {
            space_id: genesis.space_id,
            first_owner: genesis.first_owner,
            root_lineage: genesis.root_lineage.map(|l| l.0),
            created_at_ms: genesis.created_at_ms,
        })?;
        Self::open(store, sender_role_enabled)
    }

    /// Rebuilds only derived indexes on wake. SQLite owns all retry decisions.
    pub fn open(store: Store, sender_role_enabled: bool) -> Result<Self> {
        let genesis = store
            .space_genesis()?
            .ok_or(Error::Format("Missing space genesis"))?;
        let head = store.reader()?.read(|s| s.image_positions())?;
        let mut space = Self {
            founder: genesis.first_owner,
            journal: None,
            metadata: Space {
                space_id: genesis.space_id,
                root_lineage: genesis.root_lineage.map(LineageId),
                created_at_ms: genesis.created_at_ms,
                generation: head.generation,
                is_home: genesis.space_id == genesis.first_owner.0,
                deleted: false,
            },
            store,
            sender_role_enabled,
            position: 0,
            admin: Default::default(),
            settings: Default::default(),
            subjects: Default::default(),
            changes: vec![],
            call: None,
            fenced: false,
        };
        space.refresh_members()?;
        space.open_admin()?;
        Ok(space)
    }

    /// Returns the store for reads made under the directory's writer turn.
    pub fn store(&self) -> &Store {
        &self.store
    }

    fn refresh_members(&mut self) -> Result<()> {
        use commonfabric_core_store::members::Cause;
        for c in self
            .store
            .member_changes()?
            .into_iter()
            .skip(self.changes.len())
        {
            if c.after.is_some() {
                self.subjects.insert(c.subject);
            } else {
                self.subjects.remove(&c.subject);
            }
            self.position = c.position;
            self.changes.push(MembershipChange {
                at: c.position,
                by: c.actor,
                subject: c.subject,
                before: c.before,
                after: c.after,
                cause: match c.cause {
                    Cause::Genesis => ChangeCause::Genesis,
                    Cause::Grant => ChangeCause::Grant,
                    Cause::Revoke => ChangeCause::Revoke,
                    Cause::Leave => ChangeCause::Leave,
                    Cause::Redemption(id) => ChangeCause::Redemption(id),
                    Cause::Projection => ChangeCause::Projection,
                },
                surface: c.evidence.map(|e| e.surface),
                evidence_digest: c.evidence.map(|e| e.digest),
            });
        }
        if self.changes.is_empty() {
            return Err(Error::Format("Missing founder"));
        }
        Ok(())
    }
    /// Returns the identifier for directory validation, including on restart.
    pub fn space_id(&self) -> [u8; 32] {
        self.metadata.space_id
    }

    /// Tells the directory to retain a tombstone before serving requests.
    pub fn deleted(&self) -> bool {
        self.metadata.deleted
    }

    /// Releases the writer for parking or other exclusive host operations.
    /// Membership writes must go through the space instance for its lifetime.
    pub fn into_store(self) -> Result<Store> {
        if self.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        Ok(self.store)
    }

    /// Resolves each use, including commit, against the current relation.
    pub fn role(&self, principal: PrincipalId) -> Option<Role> {
        // RULING-PENDING(SPACE-23). A tombstone hides even the former owner.
        if self.metadata.deleted || self.fenced {
            return None;
        }
        role(self.store.members(), principal, self.sender_role_enabled)
    }

    fn require_role(&self, principal: PrincipalId) -> std::result::Result<Role, ReasonClass> {
        self.role(principal).ok_or(ReasonClass::NotFound)
    }
}
