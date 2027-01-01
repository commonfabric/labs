//! Data shared by the reserved instance, its durable records and CRAB.

use commonfabric_core_ir::bundle::content_hash;
#[cfg(feature = "server")]
use serde::{Deserialize, Serialize};

/// The acting principal assigned by the server from the client's session.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct PrincipalId(pub [u8; 32]);

/// The invocation site, including the owner of a sub-pattern's state.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct EventTarget {
    pub instance: [u8; 32],
    pub handler: u32,
    pub owning_row: Option<[u8; 32]>,
}

impl EventTarget {
    /// Encodes the instance, little-endian handler, and optional owning row.
    /// The length distinguishes the two canonical forms.
    pub fn encode(self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(if self.owning_row.is_some() { 68 } else { 36 });
        bytes.extend_from_slice(&self.instance);
        bytes.extend_from_slice(&self.handler.to_le_bytes());
        if let Some(owner) = self.owning_row {
            bytes.extend_from_slice(&owner);
        }
        bytes
    }
}

/// The members of another space, or a list in a particular instance.
/// The list number is the locked identifier on the indicated side.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum Group {
    Members {
        space: [u8; 32],
        at_least: Role,
    },
    List {
        space: [u8; 32],
        instance: [u8; 32],
        side: Side,
        list: u32,
    },
}

/// The namespace of a list number within an instance.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum Side {
    Input = 0,
    State = 1,
    Output = 2,
}

/// The subject of one entry in a space's member relation (SPACE-9).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum Subject {
    Principal(PrincipalId),
    Everyone,
    Group(Group),
}

impl Subject {
    /// The empty key denotes everyone. A principal has exactly 32 bytes.
    /// Group keys have a tag and a fixed width for each kind.
    pub fn key(&self) -> std::borrow::Cow<'_, [u8]> {
        match self {
            Self::Principal(id) => id.0.as_slice().into(),
            Self::Everyone => (&[][..]).into(),
            Self::Group(Group::Members { space, at_least }) => {
                [&[1][..], space, &[*at_least as u8]].concat().into()
            }
            Self::Group(Group::List {
                space,
                instance,
                side,
                list,
            }) => [
                &[2][..],
                space,
                instance,
                &[*side as u8],
                &list.to_le_bytes(),
            ]
            .concat()
            .into(),
        }
    }
}

pub use super::Role;

/// Trusted surface covered by the verified gesture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum Surface {
    Shell = 1,
    Terminal = 2,
    /// A host-owned control outside pattern content (Q22).
    Native = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum Mode {
    Auto,
    Review,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct Settings {
    pub mode: Mode,
    pub hold_ms: u64,
    pub keeps_source: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum Audience {
    Everyone,
    Members,
}

pub type InvitationId = [u8; 16];
/// Built-in verb names and permanent wire identifiers for description.
pub const SPACE_VERBS: [(&str, SpaceVerbId); 21] = [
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
    ("runtime-updates", SpaceVerbId::RuntimeUpdates),
];

/// Permanent handler identifiers within the reserved instance.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u32)]
pub enum SpaceVerbId {
    Grant = 1,
    Revoke = 2,
    Leave = 3,
    Delete = 4,
    Invite = 5,
    Recover = 6,
    Withdraw = 7,
    Redeem = 8,
    Instantiate = 9,
    Bind = 10,
    Remove = 11,
    Forget = 12,
    Branch = 13,
    Merge = 14,
    Discard = 15,
    Undo = 16,
    Name = 17,
    Unname = 18,
    RecordDelegation = 19,
    RevokeDelegation = 20,
    // 21 to 27 belong to releases and following, 28 to 33 to requests.
    RuntimeUpdates = 34,
}

pub use Surface as ReviewSurface;

/// Client-supplied fields covered by the session signature.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Review {
    pub space_id: [u8; 32],
    pub verb_id: SpaceVerbId,
    pub args_digest: [u8; 32],
    pub nonce: [u8; 32],
    pub gesture_time_ms: i64,
    pub surface: ReviewSurface,
}

/// Encodes the fixed-width signing domain with little-endian wire integers.
pub fn space_review_signing_bytes(review: &Review) -> Vec<u8> {
    let mut bytes = b"cf-space-review/v2\0".to_vec();
    bytes.extend(review.space_id);
    bytes.extend((review.verb_id as u32).to_le_bytes());
    bytes.extend(review.args_digest);
    bytes.extend(review.nonce);
    bytes.extend(review.gesture_time_ms.to_le_bytes());
    bytes.push(review.surface as u8);
    bytes
}

/// Evidence supplied by the client, including the exact signed fields.
#[derive(Clone, Debug)]
pub struct SignedReview {
    pub review: Review,
    /// The session key's public key. A verifier checks it against the
    /// session's signing key before it verifies the signature with it. The
    /// signature does not cover it.
    pub key: Vec<u8>,
    /// The signature alone.
    pub signature: Vec<u8>,
}

/// Client terms of an invitation. The authenticated session supplies the issuer.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Invite<'a> {
    pub id: InvitationId,
    pub role: Role,
    pub addressee: Option<PrincipalId>,
    pub max_uses: u32,
    pub expires_at_ms: i64,
    pub note: &'a str,
    pub space_name: Option<&'a str>,
    pub inviter_name: Option<&'a str>,
    pub secret: Option<&'a [u8]>,
}

impl Invite<'_> {
    /// Binds the member-access warning and all terms to the SPACE-25 gesture.
    /// The enclosing signature binds the space and verb.
    pub fn args_digest(self) -> [u8; 32] {
        content_hash(&self.review_bytes())
    }

    pub(super) fn review_bytes(self) -> Vec<u8> {
        // Separate the extended terms from the optional 32-byte secret digest
        // while preserving the exact signing bytes for unnamed invitations.
        let named = self.space_name.is_some() || self.inviter_name.is_some();
        let mut bytes = if named {
            b"cf-invite/member-access/names\0".to_vec()
        } else {
            b"cf-invite/member-access\0".to_vec()
        };
        bytes.extend(self.id);
        bytes.push(self.role as u8);
        bytes.push(u8::from(self.addressee.is_some()));
        if let Some(actor) = self.addressee {
            bytes.extend(actor.0);
        }
        bytes.extend(self.max_uses.to_le_bytes());
        bytes.extend(self.expires_at_ms.to_le_bytes());
        bytes.extend((self.note.len() as u64).to_le_bytes());
        bytes.extend(self.note.as_bytes());
        if named {
            for name in [self.space_name, self.inviter_name] {
                bytes.push(u8::from(name.is_some()));
                if let Some(name) = name {
                    bytes.extend((name.len() as u64).to_le_bytes());
                    bytes.extend(name.as_bytes());
                }
            }
        }
        if let Some(secret) = self.secret {
            bytes.extend(content_hash(secret));
        }
        bytes
    }
}

/// Complete arguments of a reserved verb. Secrets live only for this call.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SpaceVerb<'a> {
    Grant(Subject, Role),
    Revoke(Subject),
    Leave,
    Delete([u8; 32]),

    /// Keeps an explicit condition in the signed arguments, even when false.
    DeleteWithGuard {
        space: [u8; 32],
        only_if_unshared: bool,
    },

    Invite(Invite<'a>),
    Withdraw(InvitationId),
    Redeem(InvitationId, Option<&'a [u8]>),
}

impl std::fmt::Debug for SpaceVerb<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.id().fmt(f)
    }
}

impl SpaceVerb<'_> {
    /// Returns the handler used for retry and review binding.
    pub fn id(self) -> SpaceVerbId {
        match self {
            Self::Grant(..) => SpaceVerbId::Grant,
            Self::Revoke(_) => SpaceVerbId::Revoke,
            Self::Leave => SpaceVerbId::Leave,
            Self::Delete(_) | Self::DeleteWithGuard { .. } => SpaceVerbId::Delete,
            Self::Invite(_) => SpaceVerbId::Invite,
            Self::Withdraw(_) => SpaceVerbId::Withdraw,
            Self::Redeem(..) => SpaceVerbId::Redeem,
        }
    }

    /// Encodes review arguments in field order. Invitation secrets are
    /// represented only by their digest.
    pub fn arguments(self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let key: std::borrow::Cow<'_, [u8]> = match &self {
            Self::Invite(args) => return args.review_bytes(),
            Self::Withdraw(id) => return id.to_vec(),
            Self::Redeem(id, secret) => {
                bytes.extend(id);
                if let Some(secret) = secret {
                    bytes.extend(content_hash(secret));
                }
                return bytes;
            }
            Self::Leave => return 0u32.to_le_bytes().to_vec(),
            Self::Delete(id) | Self::DeleteWithGuard { space: id, .. } => id.as_slice().into(),
            Self::Grant(subject, _) | Self::Revoke(subject) => subject.key(),
        };
        let fields = if matches!(self, Self::Grant(..) | Self::DeleteWithGuard { .. }) {
            2u32
        } else {
            1
        };
        bytes.extend(fields.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.push(5); // ABI bytes.
        bytes.extend((key.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&key);
        if let Self::Grant(_, role) = self {
            bytes.extend(2u32.to_le_bytes());
            bytes.push(7); // ABI enum.
            bytes.extend((role as u32).to_le_bytes());
        } else if let Self::DeleteWithGuard {
            only_if_unshared, ..
        } = self
        {
            bytes.extend(2u32.to_le_bytes());
            bytes.extend([1, u8::from(only_if_unshared)]); // ABI boolean.
        }
        bytes
    }

    /// Computes SHA-256 over the actual arguments being invoked.
    pub fn args_digest(self) -> [u8; 32] {
        content_hash(&self.arguments())
    }
}

/// Permanent handler numbers extend the reserved interface independently
/// of the exhaustive reviewed-verb and administration dispatch tables.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Verb {
    Publish = 21,
    Retract,
    Deprecate,
    HandOver,
    Follow,
    Unfollow,
    Apply,
}

/// Field order determines ABI field numbers, starting at one.
pub type Columns = &'static [(&'static str, &'static str)];

const STATEMENT: Columns = &[("statement", "bytes")];

pub const VERBS: &[(&str, Verb, Columns)] = &[
    (
        "publish",
        Verb::Publish,
        &[("statement", "bytes"), ("audience?", "enum")],
    ),
    ("retract", Verb::Retract, STATEMENT),
    ("deprecate", Verb::Deprecate, STATEMENT),
    ("hand-over", Verb::HandOver, STATEMENT),
    (
        "follow",
        Verb::Follow,
        &[
            ("lineage?", "bytes"),
            ("sourceSpace?", "bytes"),
            ("publisher?", "bytes"),
            ("mode", "enum"),
            ("holdMs", "bytes"),
            ("keepsSource", "bool"),
            ("sourceAddress?", "text"),
            ("viewerProof?", "bytes"),
        ],
    ),
    ("unfollow", Verb::Unfollow, &[("lineage?", "bytes")]),
    (
        "apply",
        Verb::Apply,
        &[
            ("lineage", "bytes"),
            ("number?", "bytes"),
            ("deprecation?", "bytes"),
        ],
    ),
];

/// An explicit apply selects a release or a signed deprecation by digest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Apply {
    Release(u64),
    Replacement([u8; 32]),
}

impl SpaceVerbId {
    pub fn reviewed(self) -> bool {
        matches!(
            self,
            Self::Grant | Self::Revoke | Self::Delete | Self::Invite
        )
    }
}
