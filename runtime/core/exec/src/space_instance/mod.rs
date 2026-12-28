//! The reserved space instance. The directory opens it under the space
//! writer lock before routing any messages or evaluating stored plans.

pub mod admin;
mod collections;
pub use collections::{collection_defaults, initial_occurrence};
mod evidence;
pub mod following;
mod invitations;
mod projection;
mod published;
mod recompile;
pub use published::PublishedRoles;
pub mod requests;
mod sender;
mod transaction;
mod verbs;
mod views;

use std::{collections::BTreeMap, sync::OnceLock};

use commonfabric_core_ir::plan::{LineageId, PlanHash};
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
pub use recompile::*;
pub use sender::*;
pub use transaction::Call;
pub use verbs::*;
pub use views::*;

/// Reserved entity selected before any plan lookup (SPACE-16, SPACE-21).
pub const SPACE_INSTANCE: &str = "~space";

/// Owner statements visible to every reader of the space (LIFE-91).
pub const RUNTIME_UPDATE_STATEMENTS: (u32, &str) = (19, "runtimeUpdateStatements");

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

pub use commonfabric_core_store::schema::admin::SPACE_VERBS;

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
    changes: OnceLock<Vec<MembershipChange>>,
    /// For each plan that a followed release brought, the plan of the last such
    /// release.
    releases: OnceLock<BTreeMap<PlanHash, PlanHash>>,
    last_change: Option<MembershipChange>,
    call: Option<Call>,
    signer: Option<Box<commonfabric_core_store::signers::SignedBy>>,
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
        let head = store.read(|s| s.image_positions())?;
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
            last_change: None,
            changes: OnceLock::new(),
            releases: OnceLock::new(),
            call: None,
            signer: None,
            fenced: false,
        };
        space.refresh_members()?;
        space.open_admin()?;
        Ok(space)
    }

    /// The space as it is now, for a read on `store`, which is a copy of this
    /// space's store. What the space computes on demand is empty in it, because
    /// a value from an earlier position must not reach the space.
    pub fn reading_copy(&self, store: Store) -> Self {
        Self {
            store,
            metadata: self.metadata,
            founder: self.founder,
            journal: None,
            sender_role_enabled: self.sender_role_enabled,
            position: self.position,
            admin: self.admin.reading_copy(),
            settings: self.settings,
            changes: OnceLock::new(),
            releases: OnceLock::new(),
            last_change: self.last_change,
            call: None,
            signer: None,
            fenced: self.fenced,
        }
    }

    /// The saved plans of the space, to compare with those of a later moment.
    pub fn code(&self) -> Code {
        Code(self.admin.versions.clone())
    }

    /// Returns the store for reads made under the directory's writer turn.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Advances derived text storage under the directory's writer lock.
    pub fn maintain_text_indexes(&mut self) -> Result<()> {
        if self.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        self.store.maintain_text_indexes()
    }

    fn refresh_members(&mut self) -> Result<()> {
        let change = self
            .store
            .last_member_change()?
            .ok_or(Error::Format("Missing founder"))?;
        self.position = change.position;
        self.last_change = Some(change.into());
        self.changes.take();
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

    /// Adds label classes that the host needs to read an installed plan. It
    /// writes nothing if the store holds them all.
    pub fn reserve_classes(
        &mut self,
        labels: &[commonfabric_core_kernel::Label],
    ) -> commonfabric_core_store::labels::Result<()> {
        if self.fenced {
            return Err(Error::CommitOutcomeIndeterminate.into());
        }
        let stored = commonfabric_core_store::labels::LabelStore::open(&self.store)?
            .intern_labels(&mut self.store, labels);
        self.fenced = matches!(
            stored,
            Err(commonfabric_core_store::labels::Error::Binding(
                Error::CommitOutcomeIndeterminate
            ))
        );
        stored.map(|_| ())
    }

    /// Lends the writer for row work that leaves membership, administration
    /// and installations unchanged. Only the same open store can resume it.
    pub fn pause_rows(self) -> Result<(Store, impl FnOnce(Store) -> Result<Self>)> {
        if self.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        let same = self.store.same_writer();
        let store = self.store;
        Ok((store, move |store| {
            if !same(&store) {
                return Err(Error::Format("Space writer changed during row execution"));
            }
            Ok(Self { store, ..self })
        }))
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

    /// The role of `principal`, if it is `needed` or a higher one.
    fn require(
        &self,
        principal: PrincipalId,
        needed: Role,
    ) -> std::result::Result<Role, ReasonClass> {
        let role = self.require_role(principal)?;
        if role < needed {
            return Err(ReasonClass::missing_role(Some(role), needed));
        }
        Ok(role)
    }
}

impl From<commonfabric_core_store::members::Change> for MembershipChange {
    fn from(c: commonfabric_core_store::members::Change) -> Self {
        use commonfabric_core_store::members::Cause;
        Self {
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
        }
    }
}
