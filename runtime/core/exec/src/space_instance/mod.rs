//! The reserved space instance. The directory opens it under the space
//! writer lock before routing any messages or evaluating stored plans.

pub mod admin;
mod evidence;
mod invitations;
mod journal;
mod sender;
mod verbs;
mod views;

use std::collections::{HashMap, HashSet};

use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_store::{
    binding::{Error, Result, Store},
    schema::outcome::{Outcome, ReasonClass},
};

pub use admin::*;
pub use commonfabric_core_store::{
    events::PrincipalId,
    members::{Member, Members, Role, Subject},
};
pub use evidence::*;
pub use invitations::*;
pub use journal::journal_path;
use journal::{Journal, Record};
pub use sender::*;
pub use verbs::*;
pub use views::*;

/// Reserved entity selected before any plan lookup (SPACE-16, SPACE-21).
pub const SPACE_INSTANCE: &str = "~space";

/// Fixed views exposed by the reserved entity.
pub const SPACE_VIEWS: [&str; 11] = [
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
];

/// Built-in verb names and permanent wire identifiers for description.
pub const SPACE_VERBS: [(&str, SpaceVerbId); 16] = [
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

/// Exclusive administration of one space. The journal indexes subjects
/// for enumeration. Authority always comes from the store's live relation.
pub struct SpaceInstance {
    store: Store,
    journal: Journal,
    metadata: Space,
    sender_role_enabled: bool,
    position: u64,
    admin: admin::Administration,
    sharing: invitations::Sharing,
    changes: Vec<MembershipChange>,
    subjects: HashSet<Subject>,
    receipts: HashMap<(PrincipalId, SpaceVerbId, Vec<u8>), Outcome>,
    nonces: HashMap<[u8; 32], Issued>,
    fenced: bool,
}

impl SpaceInstance {
    /// Installs the first owner and genesis record before directory publication.
    pub fn create(store: Store, genesis: Genesis, sender_role_enabled: bool) -> Result<Self> {
        // Enumeration starts at genesis, so every entry must originate
        // in this journal, including the first owner's entry.
        if store.members().entries(genesis.first_owner)?.is_some() {
            return Err(Error::Format("Space already has members"));
        }
        let journal = Journal::create(&store, genesis)?;
        Self::load(store, journal, genesis, sender_role_enabled)
    }

    /// Replays the monotone journal and finishes an interrupted member write.
    pub fn open(store: Store, sender_role_enabled: bool) -> Result<Self> {
        let (journal, genesis) = Journal::open(&store)?;
        Self::load(store, journal, genesis, sender_role_enabled)
    }

    fn load(
        store: Store,
        journal: Journal,
        genesis: Genesis,
        sender_role_enabled: bool,
    ) -> Result<Self> {
        let generation = store
            .reader()?
            .read(|snapshot| Ok(snapshot.image_positions()?.generation))?;
        let founder = Subject::Principal(genesis.first_owner);
        let mut space = Self {
            store,
            journal,
            metadata: Space {
                space_id: genesis.space_id,
                root_lineage: genesis.root_lineage,
                created_at_ms: genesis.created_at_ms,
                generation,
                is_home: genesis.space_id == genesis.first_owner.0,
                deleted: false,
            },
            sender_role_enabled,
            position: 1,
            admin: Default::default(),
            sharing: Default::default(),
            subjects: HashSet::from([founder]),
            changes: vec![MembershipChange {
                at: 1,
                by: genesis.first_owner,
                subject: founder,
                before: None,
                after: Some(Role::Owner),
                cause: ChangeCause::Genesis,
                evidence_digest: None,
                surface: None,
            }],
            receipts: HashMap::new(),
            nonces: HashMap::new(),
            fenced: false,
        };
        while let Some(record) = space.journal.read()? {
            space.index(record)?;
        }
        space.recover_invitation()?;
        // The store restores its own journal first. Only the final projection
        // can still be missing when a process stops between the two syncs.
        let last = space.changes.last().unwrap();
        let current = space.store.members().get(last.subject);
        if current.map(|m| m.role) != last.after {
            if matches!(last.cause, ChangeCause::Redemption(_))
                || current.map(|m| m.role) != last.before
            {
                return Err(Error::Format("Inconsistent member projection"));
            }
            space.store.set_member(last.subject, last.after)?;
        }
        let mut seen = HashSet::new();
        for change in space.changes.iter().rev() {
            if seen.insert(change.subject)
                && space.store.members().get(change.subject)
                    != change.after.map(|role| Member {
                        subject: change.subject,
                        role,
                        changed_at: change.at,
                    })
            {
                return Err(Error::Format("Inconsistent member position"));
            }
        }
        space.check_invitation_projection()?;
        space.open_admin()?;
        Ok(space)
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

    fn commit(&mut self, record: Record) -> Result<()> {
        if self.fenced {
            return Err(Error::CommitOutcomeIndeterminate);
        }
        self.fenced = true;
        self.journal.append(&record)?;
        let previous = self.changes.len();
        self.index(record)?;
        if let Some(change) = self.changes.get(previous)
            && !matches!(change.cause, ChangeCause::Redemption(_))
        {
            self.store.set_member(change.subject, change.after)?;
        }
        self.fenced = false;
        Ok(())
    }

    fn index(&mut self, record: Record) -> Result<()> {
        if self.metadata.deleted {
            return Err(Error::Format("Unexpected record after space deletion"));
        }
        match record {
            Record::Admin(entry) => self.index_admin(entry)?,
            Record::Prepare(pending) => self.sharing.prepare(pending)?,
            Record::Resolve(resolution) => self.resolve_invitation(resolution)?,
            Record::Issue(nonce, issued) => {
                if self.nonces.insert(nonce, issued).is_some() {
                    return Err(Error::Format("Duplicate review nonce"));
                }
            }
            Record::Consume(nonce) => self.consume(nonce)?,
            Record::Settlement {
                actor,
                verb,
                receipt,
                proof,
                change,
            } => {
                if let Some(proof) = proof {
                    self.consume(proof.nonce)?;
                }
                if let Some(change) = change {
                    self.index_change(change)?;
                }
                if verb == SpaceVerbId::Delete && proof.is_some() {
                    self.metadata.deleted = true;
                }
                let event = receipt
                    .event
                    .clone()
                    .ok_or(Error::Format("Missing event identifier"))?;
                if self
                    .receipts
                    .insert((actor, verb, event), *receipt)
                    .is_some()
                {
                    return Err(Error::Format("Duplicate space event"));
                }
            }
        }
        Ok(())
    }

    fn index_change(&mut self, change: MembershipChange) -> Result<()> {
        if change.at != self.position + 1 {
            return Err(Error::Format("Missing space change"));
        }
        if change.after.is_some() {
            self.subjects.insert(change.subject);
        } else {
            self.subjects.remove(&change.subject);
        }
        self.position = change.at;
        self.changes.push(change);
        Ok(())
    }

    fn consume(&mut self, nonce: [u8; 32]) -> Result<()> {
        self.nonces
            .remove(&nonce)
            .ok_or(Error::Format("Missing review nonce"))?;
        Ok(())
    }
}
