//! Owner catalogs and audience-limited publication history. The signed
//! upgrade bytes retain both the full reach and its canonical difference.

use super::*;
use crate::space_instance::{AdminError, Role};
use commonfabric_core_store::space::follow::{Publication, RecordedStatement};

pub const VIEWS: &[(u32, &str, Columns)] = &[
    (
        15,
        "publications",
        &[
            ("lineage", "bytes"),
            ("publisher", "bytes"),
            ("audience", "enum"),
            ("number", "bytes"),
            ("planHash", "bytes"),
            ("deprecated", "bool"),
            ("statement", "bytes"),
            ("recordedAtMs", "int"),
        ],
    ),
    (
        16,
        "releases",
        &[("statement", "bytes"), ("recordedAtMs", "int")],
    ),
    (
        17,
        "follows",
        &[
            ("issuer", "bytes"),
            ("issuerRole?", "enum"),
            ("active", "bool"),
            ("lineage?", "bytes"),
            ("sourceSpace?", "bytes"),
            ("publisher?", "bytes"),
            ("followId?", "bytes"),
            ("mode", "enum"),
            ("holdMs", "bytes"),
            ("keepsSource", "bool"),
            ("installedNumber", "bytes"),
            ("installedDigest?", "bytes"),
            ("position", "bytes"),
            ("delegate?", "bytes"),
            ("recordedAtMs", "int"),
            ("upgrades", "array"),
            ("state", "text"),
            ("holds", "bool"),
            ("difference?", "bytes"),
            ("deprecation?", "bytes"),
            ("observedDigest?", "bytes"),
            ("stagedNumber?", "bytes"),
            ("changes?", "bytes"),
            ("refusal?", "text"),
        ],
    ),
];

/// Additional owner-only columns of the running lineage used by publish.
pub const CANDIDATE_COLUMNS: Columns = &[
    ("lockHash", "bytes"),
    ("subplans", "bytes"),
    ("reachDifference", "text"),
];

pub struct PublicationView {
    pub publication: Publication,
    pub latest: RecordedStatement,
}

/// The host supplies this transient staging state at read time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Current,
    Staged,
    Waiting,
    Refused,
    Unavailable,
    Conflict,
    Suspended,
}

impl State {
    /// The state of `follow`, given what the host last observed at its
    /// source.
    pub fn of(follow: &Follow, stage: Option<&Stage>) -> Self {
        match stage {
            _ if follow.status != Status::Active => Self::Suspended,
            None => Self::Unavailable,
            Some(s) if !follow.holds(s.publisher) => Self::Suspended,
            Some(s) if follow.conflicts(s.observed_digest) => Self::Conflict,
            Some(s) => s.state,
        }
    }

    /// The name that FOLLOW-51 gives this state.
    pub fn name(self) -> String {
        format!("{self:?}").to_lowercase()
    }
}

/// The latest verified observation for this follow, supplied by the
/// staging worker. Keeping it outside SQLite avoids stale observations
/// surviving a restart.
#[derive(Clone, PartialEq, Eq)]
pub struct Stage {
    pub publisher: PrincipalId,
    pub observed_digest: Option<Hash>,
    pub state: State,
    pub number: Option<u64>,
    pub changes: Option<Vec<u8>>,
    pub difference: Option<Vec<u8>>,
    pub deprecation: Option<Vec<u8>>,
    pub refusal: Option<String>,
}

pub struct FollowView {
    pub origin: Origin,
    pub issuer_role: Option<Role>,
    pub settings: Settings,
    pub active: bool,
    pub lineage: Option<Follow>,
    pub scope: StandingScope,
    pub upgrades: Vec<Vec<u8>>,
    pub state: State,
    pub stage: Option<Stage>,
}

impl FollowView {
    /// Projects the byte-valued issuer and optional lineage expected by the
    /// member panel. An absent lineage denotes the standing follow.
    pub fn fields(&self) -> Vec<Option<Value>> {
        let bytes = |b: Hash| Value::Bytes(b.to_vec());
        let number = |n: u64| Some(Value::Bytes(n.to_le_bytes().to_vec()));
        let f = self.lineage;
        let stage = self.stage.as_ref();
        vec![
            Some(bytes(self.origin.owner.0)),
            self.issuer_role.map(|r| Value::Enum(r as u32)),
            Some(Value::Bool(self.active)),
            f.map(|f| bytes(f.target.lineage)),
            f.map(|f| f.target.source_space)
                .or(self.scope.source_space)
                .map(bytes),
            f.map(|f| f.target.publisher)
                .or(self.scope.publisher)
                .map(|p| bytes(p.0)),
            f.map(|f| bytes(f.follow_id)),
            Some(Value::Enum(self.settings.mode as u32)),
            number(self.settings.hold_ms),
            Some(Value::Bool(self.settings.keeps_source)),
            number(f.map_or(0, |f| f.installed_number)),
            f.and_then(|f| f.installed_digest.map(bytes)),
            number(self.origin.position),
            self.origin.delegate.map(|p| bytes(p.0)),
            Some(Value::Int(self.origin.recorded_at_ms)),
            Some(Value::Array(
                self.upgrades
                    .iter()
                    .map(|r| Some(Value::Bytes(r.clone())))
                    .collect(),
            )),
            Some(Value::text(&self.state.name().as_str().into())),
            Some(Value::Bool(self.active && self.state != State::Suspended)),
            stage.and_then(|s| s.difference.clone()).map(Value::Bytes),
            stage.and_then(|s| s.deprecation.clone()).map(Value::Bytes),
            stage.and_then(|s| s.observed_digest).map(bytes),
            stage.and_then(|s| s.number).and_then(number),
            stage.and_then(|s| s.changes.clone()).map(Value::Bytes),
            stage
                .and_then(|s| s.refusal.as_deref())
                .map(|r| Value::text(&r.into())),
        ]
    }
}

impl SpaceInstance {
    /// Lists publication heads, including the last control after a release.
    pub fn publications(&self, actor: PrincipalId) -> Result<Vec<PublicationView>, AdminError> {
        self.owner(actor)?;
        self.store
            .list_publications()?
            .into_iter()
            .map(|publication| {
                let latest = self
                    .store
                    .list_release_statements(publication.lineage)?
                    .pop()
                    .ok_or(Error::Format("Missing publication head"))?;
                Ok(PublicationView {
                    publication,
                    latest,
                })
            })
            .collect()
    }

    /// RULING-PENDING(FOLLOW-7). Inaccessible and missing publications
    /// produce the same refusal without reading any statement bytes.
    pub fn releases(
        &self,
        actor: PrincipalId,
        lineage: LineageId,
    ) -> Result<Vec<RecordedStatement>, AdminError> {
        let member = self.role(actor).is_some_and(Role::can_read);
        if self.deleted()
            || self.fenced
            || !self
                .store
                .list_publications()?
                .iter()
                .any(|p| p.lineage == lineage.0 && (member || p.audience == Audience::Everyone))
        {
            return Err(ReasonClass::NotFound.into());
        }
        Ok(self.store.list_release_statements(lineage.0)?)
    }

    /// Returns active and retired follows. Source availability is unknown
    /// until the host supplies its latest publication observation.
    pub fn follows(&self, actor: PrincipalId) -> Result<Vec<FollowView>, AdminError> {
        self.follows_with(actor, |_| None)
    }

    /// Checks publisher continuity and the installed digest against each
    /// observation before exposing the worker's staged changes.
    pub fn follows_with(
        &self,
        actor: PrincipalId,
        mut observe: impl FnMut(&Follow) -> Option<Stage>,
    ) -> Result<Vec<FollowView>, AdminError> {
        self.owner(actor)?;
        let mut rows = vec![];
        for f in self.store.list_follows()? {
            let upgrades = self
                .store
                .list_upgrade_records(f.follow_id)?
                .into_iter()
                .map(|r| {
                    r.encode()
                        .map_err(|_| Error::Format("Invalid upgrade record"))
                })
                .collect::<binding::Result<_>>()?;
            let active = f.status == Status::Active;
            let stage = if active { observe(&f) } else { None };
            let state = State::of(&f, stage.as_ref());
            rows.push(FollowView {
                origin: f.origin,
                issuer_role: self.role(f.origin.owner),
                settings: f.settings,
                active,
                lineage: Some(f),
                scope: StandingScope::default(),
                upgrades,
                state,
                stage,
            });
        }
        for s in self.store.list_standing_follows()? {
            let active = s.status == Status::Active;
            rows.push(FollowView {
                origin: s.origin,
                issuer_role: self.role(s.origin.owner),
                settings: s.settings,
                active,
                lineage: None,
                scope: s.scope,
                upgrades: vec![],
                state: if active {
                    State::Current
                } else {
                    State::Suspended
                },
                stage: None,
            });
        }
        Ok(rows)
    }
}

impl PublicationView {
    /// Returns one owner catalog row in publication field order.
    pub fn fields(&self) -> Vec<Option<Value>> {
        let p = self.publication;
        vec![
            Some(Value::Bytes(p.lineage.to_vec())),
            Some(Value::Bytes(p.publisher.0.to_vec())),
            Some(Value::Enum(p.audience as u32)),
            Some(Value::Bytes(p.number.to_le_bytes().to_vec())),
            Some(Value::Bytes(p.plan.0.to_vec())),
            Some(Value::Bool(p.deprecated)),
            Some(Value::Bytes(self.latest.bytes.clone())),
            Some(Value::Int(self.latest.recorded_at_ms)),
        ]
    }
}

impl Candidate {
    /// Appends signing inputs to the owner lineage row. The summary uses
    /// permanent declaration IDs so that a rename stays a change.
    pub fn fields(&self) -> Vec<Option<Value>> {
        let mut summary = Vec::new();
        for (kind, declarations) in [
            ("Added", &self.difference.added),
            ("Removed", &self.difference.removed),
        ] {
            for id in declarations.0.keys() {
                summary.push(format!("{kind} {id:?}"));
            }
        }
        for id in self.difference.changed.keys() {
            summary.push(format!("Changed {id:?}"));
        }
        if summary.is_empty() {
            summary.push("No changes in reach".into());
        }
        vec![
            Some(Value::Bytes(self.lock.to_vec())),
            Some(Value::Bytes(self.subplans.concat())),
            Some(Value::text(&summary.join("\n").as_str().into())),
        ]
    }
}

/// Projects a release or control without modifying the signed bytes.
pub fn release_fields(record: &RecordedStatement) -> Vec<Option<Value>> {
    vec![
        Some(Value::Bytes(record.bytes.clone())),
        Some(Value::Int(record.recorded_at_ms)),
    ]
}
