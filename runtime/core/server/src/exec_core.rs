//! Installs verified instances and sequences their authenticated events.

pub(crate) mod answers;
mod calls;
pub(crate) mod collaborative;
pub(crate) mod columns;
pub mod composition;
pub(crate) mod cursor;
pub use cursor::reads_call;
pub(crate) mod demand;
mod editor;
mod engine;
#[cfg(feature = "measure")]
pub mod facts;
mod holds;
pub(crate) mod window;
use commonfabric_core_abi::collaborative::{EDIT, Submission};
pub(crate) use editor::{Cursor, Stream};
pub use engine::{
    HeadReader, LoadedInstance, PublishedExport, PublishedSpaceHead, SpaceEngine, Target,
};
pub(crate) use engine::{HeadTable, WindowLease, WindowTargets, targets};
pub(crate) mod diagnostics;
mod dispatch;
use diagnostics::{Failure, report};
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
pub(crate) mod fixture;
mod revisions;
pub(crate) mod roots;
mod seed;
pub(crate) use seed::{bound_columns, bound_value, default_singleton, missing_singletons};
#[cfg(test)]
mod tests;
use demand::Demand;
pub(crate) mod install;
pub use install::{
    Offer as UpgradeOffer, PatternSpace, UpgradeAuthority, authorize_pattern_upgrade,
    collection_refusal,
};
pub(crate) mod embedded;
mod links;
pub(crate) mod lookups;
pub(crate) mod mounts;
pub(crate) mod part_state;
pub(crate) trait DirectoryLinks: Send + Sync {
    /// The public identifier of the connection that owns these subscriptions.
    fn session_id(&self) -> [u8; 32];

    /// Clears a place in another space only when this one will keep the view.
    fn make_room_elsewhere(&self, sub: u32) -> bool;

    /// Whether an external read has lost the recipient of this session.
    fn departed(&self) -> bool;

    fn columns(&self) -> Option<Arc<std::sync::Mutex<columns::SessionValues>>>;
    fn busy(&self) -> bool;
    /// After how many milliseconds an event that needs `space` can be sent
    /// again, or `None` if this host cannot serve the space.
    fn returns_in_ms(&self, space: [u8; 32]) -> Option<u32>;
    /// After how many milliseconds to open a view again that shows nothing now,
    /// because another space that it reads is in use. `None` if no such space
    /// can be read here later. The view may not need all of these spaces, so
    /// the first that returns counts.
    fn opens_in_ms(&self) -> Option<u32>;
    fn inside(&self, store: &Store, handle: [u8; 32]) -> Option<String>;
    fn outside(&self, url: &str) -> bool;
    /// The address of an instance that the page shows, wherever it is stored.
    fn part(&self, target: &commonfabric_core_store::instances::ExternalInstance)
    -> Option<String>;
    /// Those who can see who opens `target`, an instance of another space that
    /// `handle` names.
    fn watchers(
        &self,
        handle: Id,
        target: &commonfabric_core_store::instances::ExternalInstance,
    ) -> Option<Label>;
    #[allow(clippy::too_many_arguments)]
    fn project_external(
        &self,
        _external: &dyn Fn(
            Id,
        ) -> HostResult<
            Option<commonfabric_core_store::instances::ExternalInstance>,
        >,
        _homes: &roots::Homes,
        _reader: &commonfabric_core_exec::VerifiedPlan,
        _world: &mut commonfabric_core_exec::World,
        _session: &commonfabric_core_exec::cfc::Session,
        _labels: &mut commonfabric_core_kernel::LabelDictionary,
        _handle: Id,
        _interface: InterfaceId,
        // Becomes the readers of the instance's space, also for a reader who
        // gets no value of it.
        _audience: &mut commonfabric_core_kernel::TimedLabel,
        // Whether the result only reaches viewers. A handler gets a remote
        // reference without its values.
        _display: bool,
        // The levels from the page to the reader.
        _trail: &Trail,
    ) -> HostResult<
        Result<
            (
                commonfabric_core_store::instances::ExternalInstance,
                ProviderExpiry,
            ),
            UnavailableReason,
        >,
    > {
        Ok(Err(UnavailableReason::Refused))
    }
}
pub use links::{LinkResolver, LinkWindow};
mod projection;
pub(crate) use projection::restore_editor;
mod provider;
pub(crate) use provider::{Handles, Provider, readable_field, wished_handles};
pub(crate) mod refused;
mod text;
pub(crate) use text::Checked;
pub(crate) use text::PublishedText;
#[cfg(test)]
pub(crate) use text::tests::{assert_matches_scan, search_plan};
mod world;
use commonfabric_core_exec::client::views;
pub(crate) use world::EventRows;
pub use world::Worlds;
pub(crate) use world::loaders;

use crate::{
    HostResult,
    auth::did,
    directory::application::{ProviderExpiry, Trail, inputs},
    http::PlanAssets,
    plans::verified::{Declared, SpacePlans, declared},
    protocol::{
        Disposition, EventMessage, FirstMessage, Outcome, Reason, ReasonClass, Refusal,
        ServerMessage, Shown, SubscribeMessage, Unsupported, WindowMessage,
        call::{self, NotKept},
    },
    queue::{
        AdmittedRequest, BatchDelivery, BatchEnd, CoreRead, EventInput, EventPreparer,
        FrameDelivery, SpaceCore, SpaceResources, ViewReply,
    },
    session::{ActingSession, SessionId},
};
use commonfabric_core_exec::{
    Value,
    cfc::{integrity_floor, unwrap_singleton, with_release_reader},
    client::{
        self, BrowserPolicy, BrowserSession, BrowserSubscription, ConfirmedRow,
        release::{CheckedFirst, CheckedFrame, Recipient, Release},
    },
    eval::{Evaluator, EventOrigin},
    roles::{Role, SpaceRoles, role},
    runtime::{Change, Together, admit_calls, apply_rows},
    subs::ViewWindow,
};
use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{Atom, FactoredLabel, IntegrityAtom, Label, ReadLimit};
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::PrincipalId,
    image::{self, MemoryImage},
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument, RefusalReason},
    schema::{Index, RelationKey, Value as Stored, outcome::ObservationLabel},
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
    sync::Arc,
    time::{Duration, Instant},
};

/// Numeric column bindings supplied by the instance installer.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bootstrap {
    pub root_owner: Option<String>,
    pub inputs: Vec<[u32; 3]>,
    pub rows: Vec<SeedRow>,
    #[serde(deserialize_with = "u32_map")]
    pub members: BTreeMap<u32, MemberInput>,
}

/// A durable member collection ordered by a field in the minimum interface.
#[derive(Clone, PartialEq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberInput {
    pub collection: [u8; 32],
    pub order: u32,
}

/// One installer-supplied row or one row per authorized principal.
#[derive(Clone, PartialEq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedRow {
    pub relation: u32,
    #[serde(default)]
    pub each_principal: bool,
    pub subject: Option<String>,
    #[serde(deserialize_with = "u32_map")]
    pub fields: BTreeMap<u32, serde_json::Value>,
    #[serde(default)]
    pub attest: BTreeSet<u32>,
}

fn u32_map<'de, D, V>(deserializer: D) -> Result<BTreeMap<u32, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    BTreeMap::<String, V>::deserialize(deserializer)?
        .into_iter()
        .map(|(k, v)| {
            k.parse::<u32>()
                .map(|id| (id, v))
                .map_err(serde::de::Error::custom)
        })
        .collect()
}

// Recovery reads the interrupted subscriptions without publishing to their recipients.
#[derive(Default)]
pub(crate) struct RetrySubscriptions {
    demands: BTreeMap<SessionId, (ActingSession, BTreeMap<u32, Demand>)>,
    links: BTreeMap<SessionId, Arc<dyn DirectoryLinks>>,
}

struct Peer {
    session: BrowserSession,
    actor: ActingSession,
    recipient: Recipient,
    presence_dirty: bool,
    demand: BTreeMap<u32, Demand>,
    /// What the next frame returns to each subscription for its own events.
    returned: BTreeMap<u32, Vec<client::SessionResult>>,
}

impl Peer {
    /// Returns the answer through the view that sent the event. The views of
    /// one session can run in separate workers. Without a stated control, a
    /// nested instance can be known only by its plan.
    ///
    /// Gives false if no matching subscription shows the instance.
    fn give_back(&mut self, kept: answers::Kept) -> bool {
        let answers::Kept {
            instance,
            plan,
            results,
            subscription,
            ..
        } = kept;
        let member = Id::from_bytes(instance);
        let shown = self.demand.iter().filter_map(|(&sub, d)| {
            if subscription.is_some_and(|id| id != sub) {
                return None;
            }
            let certainty = if d.subscription.instance == instance {
                0
            } else if d.applied.contains_key(&member) {
                1
            } else if d.children.contains(&plan) {
                2
            } else {
                return None;
            };
            Some((certainty, sub))
        });
        let shown = shown.min();
        if let Some((_, sub)) = shown {
            self.returned.entry(sub).or_default().extend(results);
        }
        shown.is_some()
    }
}

/// Fields that say who has a role, each with its instance.
type RoleFields = BTreeSet<([u8; 32], FieldUse)>;

/// Installed instances share verified plans and retain independent input bindings.
pub struct BrowserBindings {
    effects: Arc<crate::connectors::Registry>,
    pending_requests: BTreeMap<SessionId, BTreeSet<u32>>,
    pages: Arc<cursor::Pages>,
    worker: Option<Arc<crate::directory::EngineWorlds>>,
    directory_image: Option<MemoryImage>,
    opening_actor: Option<PrincipalId>,
    directory_instances: Option<BTreeSet<Id>>,
    removed_instances: BTreeSet<Id>,
    programs: provider::Programs,
    reference_consumers: BTreeMap<[u8; 32], BTreeSet<[u8; 32]>>,
    /// The field of each instance that says who has a role, here or in an instance
    /// that takes it from there.
    role_fields: Arc<std::sync::RwLock<RoleFields>>,
    links: Option<Arc<dyn LinkResolver>>,
    directory_links: BTreeMap<SessionId, Arc<dyn DirectoryLinks>>,
    publication: engine::Publication,
    roots: roots::Roots,
    admission: Arc<std::sync::RwLock<Arc<PlanAssets>>>,
    assets: Arc<PlanAssets>,
    principals: Vec<PrincipalId>,
    seed: Bootstrap,
    routes: dispatch::Routes,
    /// The sole collection row reachable by the current single-event batch.
    event_row: Option<(RelationKey, image::Row)>,
    /// Storage reads shared by the parallel projections of one release.
    released_page: Option<world::ReleasedPage>,
    indexes: BTreeMap<RelationKey, Vec<Index>>,
    peers: BTreeMap<SessionId, Peer>,
    refused: BTreeMap<(SessionId, u32), refused::RefusedView>,
    waits: refused::Waits,
    /// The image before the last commit, if a page is refused at a limit.
    previous: Option<image::Root>,
    retry: Option<Arc<RetrySubscriptions>>,
    revisions: revisions::Revisions,
    /// The batch that last made or removed a row of a relation, or gave one
    /// other readers or another expiry.
    reshaped: BTreeMap<RelationKey, u64>,
    /// The batch at which the image was last loaded from the store.
    loaded: u64,
    sites: text::Sites,
    columns: columns::Pending,
    sessions: Arc<columns::Sessions>,
    answers: Arc<answers::Answers>,
    // Authenticated verb batches supply their own receipts. A session
    // field can change even when the report has no durable row edits.
    /// The space that the last event needs and that cannot be read now.
    unread: std::sync::Mutex<Option<[u8; 32]>>,
    session_change: Option<(SessionId, BTreeSet<[u8; 32]>)>,
    session_edits:
        BTreeMap<commonfabric_core_store::events::IngressId, BTreeMap<FieldUse, views::Field>>,
    /// The rows that the values of the tab name which each event carries or
    /// writes.
    session_named: BTreeMap<
        commonfabric_core_store::events::IngressId,
        BTreeMap<FieldUse, BTreeSet<[u8; 32]>>,
    >,
    session_results:
        BTreeMap<commonfabric_core_store::events::IngressId, Vec<client::SessionResult>>,
    /// Session fields that an event wrote and that the server keeps.
    session_fields: BTreeMap<commonfabric_core_store::events::IngressId, Vec<dispatch::Left>>,
    identity: Option<SpaceIdentity>,
    connections: Arc<SpaceIdentity>,
    installations: BTreeMap<[u8; 32], install::State>,
    root: Option<image::Root>,
    supplied: Arc<std::sync::RwLock<BTreeMap<PrincipalId, u32>>>,
}

fn subject(principal: PrincipalId) -> String {
    did(&principal.0)
}

pub(crate) fn partition(principal: PrincipalId) -> u32 {
    u32::from_le_bytes(principal.0[..4].try_into().unwrap()).max(1)
}

/// Resolves index joins against the writer's installed dictionary. `find`
/// returns the class of a joined label.
pub(crate) fn index_classes(
    row: &mut Row,
    def: &RelationDef,
    labels: &LabelStore,
    find: impl Fn(&FactoredLabel) -> Option<u32>,
) -> HostResult<()> {
    for index in row.visibility.keys().copied().collect::<Vec<_>>() {
        let shape = row
            .index_label(def, index, |id| labels.class_shape(id))
            .ok_or("Unknown index label")?;
        let class = find(&shape).ok_or("Uninstalled index class")?;
        row.visibility.insert(index, class);
    }
    Ok(())
}

fn class(labels: &LabelStore, label: Label) -> HostResult<u32> {
    labels
        .find_class(&FactoredLabel::new(label, vec![])?)
        .ok_or_else(|| "Uninstalled class".into())
}

fn confidentiality(def: &PolicyDef, name: &str) -> HostResult<Label> {
    audience(def, name, &BTreeMap::new())
}

pub(crate) fn audience(
    def: &PolicyDef,
    name: &str,
    roles: &PlanTable<InputId, Vec<String>>,
) -> HostResult<Label> {
    Ok(Label {
        confidentiality: checked(commonfabric_core_exec::cfc::resolve_readers(
            &def.confidentiality,
            name,
            roles,
        ))?,
        integrity: vec![],
    })
}

/// A policy can refer to both the declaring space and an input of the instance.
pub(crate) fn space_audience(
    plan: &ExecutablePlan,
    space: [u8; 32],
    def: &PolicyDef,
    name: &str,
    roles: &PlanTable<InputId, Vec<String>>,
) -> HostResult<Label> {
    Ok(Label {
        confidentiality: checked(commonfabric_core_exec::cfc::space_readers(
            plan,
            &def.confidentiality,
            name,
            space,
            roles,
        ))?,
        ..Default::default()
    })
}

pub(crate) fn private(name: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        ..Default::default()
    }
}

/// Principal-dependent classes needed by both execution paths. Registering
/// the shape does not supply evidence for a value.
pub(crate) fn principal_labels(principal: PrincipalId) -> [Label; 7] {
    let name = subject(principal);
    let owner = private(&name);
    let authored = client::supplied_label(name.clone());
    let direct = claim(commonfabric_core_exec::runtime::direct_event(name.clone()));
    let represented = claim(IntegrityAtom::RepresentsPrincipal { subject: name });
    // LANG-123 and LABEL-104 apply to private fields as well. The witness
    // belongs to the same label as the field's confidentiality.
    [
        owner.clone(),
        authored.clone(),
        represented.clone(),
        direct.clone(),
        Label {
            confidentiality: owner.confidentiality.clone(),
            ..direct
        },
        Label {
            confidentiality: owner.confidentiality.clone(),
            ..authored
        },
        Label {
            confidentiality: owner.confidentiality,
            ..represented
        },
    ]
}

/// The labels of what a person stores in the shared places whose readers name
/// them (LABEL-130), and of the indexes over it, each also with the evidence of
/// its writer that it can have. A declaration that `audience` cannot bind adds
/// none.
pub(crate) fn stored_labels(
    plan: &ExecutablePlan,
    principal: PrincipalId,
    audience: impl Fn(&PolicyDef) -> HostResult<Label>,
) -> Vec<Label> {
    let mut places = BTreeSet::new();
    for (&relation, definition) in &plan.relations {
        let row = plan.stored_readers(relation, None).collect::<BTreeSet<_>>();
        let mut add = |fields: &[FieldId], row: &BTreeSet<PolicyId>| {
            let fields = fields.iter().copied().map(Some);
            let mut policies = row.clone();
            policies.extend(fields.flat_map(|field| plan.stored_readers(relation, field)));
            if !policies.is_empty() {
                places.insert(policies);
            }
        };
        add(&[], &row);
        for &field in definition.fields.keys() {
            add(&[field], &BTreeSet::new());
            add(&[field], &row);
        }
        for index in definition.indexes.values() {
            if let IndexDef::Ordered { keys } = index {
                let fields = keys.iter().filter_map(|key| match key.column {
                    OrderColumn::Field { field } => Some(field),
                    _ => None,
                });
                add(&fields.collect::<Vec<_>>(), &row);
            }
        }
    }
    let [_, authored, represented, direct, ..] = principal_labels(principal);
    let evidence = [Label::default(), authored, represented, direct];
    places
        .iter()
        .filter_map(|policies| {
            let labels = policies.iter().map(|id| audience(&plan.policies[id]));
            let labels = labels.collect::<HostResult<Vec<_>>>().ok()?;
            Some(labels.into_iter().flat_map(|label| label.confidentiality))
        })
        .flat_map(|readers| {
            let confidentiality = readers.collect::<Vec<_>>();
            evidence.clone().map(|evidence| Label {
                confidentiality: confidentiality.clone(),
                ..evidence
            })
        })
        .collect()
}

/// The classes a delegate's writes need beside the
/// ones of the principal it acts for.
pub(crate) fn delegate_labels(principal: PrincipalId, delegate: PrincipalId) -> [Label; 2] {
    let principal = subject(principal);
    let owner = private(&principal);
    let written = claim(IntegrityAtom::AuthoredFor {
        principal,
        delegate: subject(delegate),
    });
    [
        written.clone(),
        Label {
            confidentiality: owner.confidentiality,
            ..written
        },
    ]
}

/// Reserve the shapes alongside the writer's other classes. Only the
/// executor attaches a witness after checking the writer and its evidence.
pub(crate) fn certification_labels(
    plan: &ExecutablePlan,
    actor: PrincipalId,
) -> impl Iterator<Item = Label> {
    let private = private(&subject(actor)).confidentiality;
    plan.policies
        .values()
        .filter_map(|policy| {
            let mut names = policy
                .condition(atom_kind::UI_ACTION)
                .and_then(PolicyAtom::ui_contract)
                .map(|contract| contract.required_event_integrity)
                .unwrap_or_default();
            if let Some(add) = policy.condition(atom_kind::ADD_INTEGRITY) {
                names.extend(add.parameters.first()?.certifications()?);
            }
            names.sort();
            names.dedup();
            (!names.is_empty()).then(|| Label {
                integrity: names
                    .into_iter()
                    .map(|policy_id| IntegrityAtom::PolicyCertified {
                        policy_id,
                        enforcer: None,
                    })
                    .collect(),
                ..Default::default()
            })
        })
        .flat_map(move |label| {
            [
                Label {
                    confidentiality: private.clone(),
                    integrity: label.integrity.clone(),
                },
                label,
            ]
        })
}

fn claim(atom: IntegrityAtom) -> Label {
    Label {
        integrity: vec![atom],
        ..Default::default()
    }
}

fn key(plan: &ExecutablePlan, relation: RelationId) -> RelationKey {
    RelationKey {
        lineage: plan.header.lineage,
        relation,
    }
}

pub(crate) fn empty(id: [u8; 32], owner: [u8; 32], partition: u32, indexes: &[Index]) -> Row {
    Row {
        id,
        owner,
        partition,
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::new(),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: indexes.iter().map(|&i| (i, 0)).collect(),
    }
}

pub(crate) fn state_id(
    identity: &SpaceIdentity,
    lineage: LineageId,
    instance: [u8; 32],
    relation: RelationId,
    owner: Option<PrincipalId>,
) -> [u8; 32] {
    let mut site = lineage.0;
    site[..4].copy_from_slice(&relation.0.to_le_bytes());
    let name = owner.map(|p| subject(p).encode_utf16().collect::<Vec<_>>());
    *mint(
        identity,
        &Cause::State {
            owner: Id::from_bytes(instance),
            site: SiteId(site),
            partition: name.as_deref().map_or(Partition::Space, Partition::User),
        },
    )
    .as_bytes()
}

impl BrowserBindings {
    // A page can receive both a direct projection and a composed window.
    // Both deliveries extend the same connection's label dictionary.
    fn browser(&self, actor: ActingSession) -> BrowserSession {
        match self.directory_links.get(&actor.id) {
            Some(links) => BrowserSession {
                id: links.session_id().to_vec(),
                principal: subject(actor.principal),
            },
            None => browser(&self.connections, actor),
        }
    }

    fn new(assets: Arc<PlanAssets>, principals: Vec<PrincipalId>, seed: Bootstrap) -> Self {
        Self {
            effects: Default::default(),
            pending_requests: Default::default(),
            admission: Arc::new(std::sync::RwLock::new(assets.clone())),
            assets,
            seed,
            pages: Default::default(),
            worker: None,
            directory_image: None,
            opening_actor: None,
            directory_instances: None,
            removed_instances: Default::default(),
            programs: Default::default(),
            reference_consumers: Default::default(),
            role_fields: Default::default(),
            links: None,
            directory_links: BTreeMap::new(),
            publication: Default::default(),
            roots: Default::default(),
            principals,
            routes: Default::default(),
            event_row: None,
            released_page: None,
            indexes: BTreeMap::new(),
            peers: BTreeMap::new(),
            refused: BTreeMap::new(),
            waits: Default::default(),
            previous: None,
            retry: None,
            revisions: Default::default(),
            reshaped: BTreeMap::new(),
            loaded: 0,
            sites: Default::default(),
            columns: Default::default(),
            sessions: Default::default(),
            answers: Default::default(),
            session_change: None,
            unread: Default::default(),
            session_edits: Default::default(),
            session_named: Default::default(),
            session_results: Default::default(),
            session_fields: Default::default(),
            identity: None,
            installations: Default::default(),
            root: None,
            supplied: Default::default(),
            connections: Arc::new(SpaceIdentity::new(
                &crate::auth::random_key().expect("space entropy").to_bytes(),
            )),
        }
    }

    fn initialize(&mut self, store: &mut Store) -> HostResult<()> {
        self.identity = Some(store.space_identity()?);
        self.install_roots(store)?;
        let mut labels = self.prepare_labels(store)?;
        for (_, asset) in self.assets.installed_plans() {
            let verified = asset.installed.verified();
            let plan = verified.executable();

            for &relation in plan.relations.keys() {
                let k = key(plan, relation);
                self.indexes.insert(k, store.indexes(k)?);
            }
            let Some(state) = self.configured_state(plan.header.lineage) else {
                continue;
            };
            let mut seeds = self.initial_rows(plan, state, &labels)?;
            store.record_installation(plan.header.lineage, &state.descriptor)?;
            store.read(|s| {
                for &(relation, id) in &seeds.keys().copied().collect::<Vec<_>>() {
                    if s.get(relation, &id)?.is_some() {
                        seeds.remove(&(relation, id));
                    }
                }
                Ok(())
            })?;
            if !seeds.is_empty() {
                self.directory_image = None;
                labels.write(store, |tx| {
                    for ((relation, _), row) in seeds {
                        tx.upsert_row(relation, &row)?;
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    fn configured_state(&self, lineage: LineageId) -> Option<&install::State> {
        self.installations
            .values()
            .find(|s| s.lineage == lineage && s.selection.directory.is_none())
    }

    fn prepare_labels(&self, store: &mut Store) -> HostResult<LabelStore> {
        let mut labels = LabelStore::open(store)?;
        // Root publication needs every reader's policy bindings. Event
        // evidence belongs to active connections, except where installation
        // also needs those classes to attest a seed or a user default.
        let seeds = self
            .installations
            .values()
            .any(|s| s.rows.iter().any(|row| !row.attest.is_empty()))
            || self.assets.installed_plans().any(|(_, asset)| {
                let plan = asset.installed.verified();
                plan.relations.values().any(|r| {
                    r.scope == Scope::PerUser
                        && r.fields
                            .values()
                            .any(|field| seed::empty_selection(&plan, field))
                })
            });
        let writers = match &self.opening_actor {
            Some(actor) if !seeds => std::slice::from_ref(actor),
            _ => &self.principals,
        };
        self.register_principals(store, &mut labels, &self.principals, writers)?;
        Ok(labels)
    }

    /// Lists the label classes that the store must hold before a policy of an
    /// installed plan is bound for a reader, and before a row of a writer is
    /// attested.
    fn principal_classes(
        &self,
        principals: &[PrincipalId],
        writers: &[PrincipalId],
    ) -> HostResult<Vec<Label>> {
        let mut initial = vec![Label::default()];
        for (_, asset) in self.assets.installed_plans() {
            let plan = asset.installed.verified().executable();
            for &writer in writers {
                initial.extend(certification_labels(plan, writer));
            }
            let rosters: BTreeSet<_> = self
                .installations
                .values()
                .filter(|s| s.lineage == plan.header.lineage)
                .filter(|s| s.selection.directory.as_ref().is_none_or(|d| d.available()))
                .map(|state| {
                    state
                        .selection
                        .directory
                        .as_ref()
                        .map(|d| &d.roles)
                        .filter(|r| !r.is_empty())
                })
                .collect();
            let empty = PlanTable::new();
            for roster in rosters {
                let roles = roster.unwrap_or(&empty);
                let readers = |def: &PolicyDef, name: &str| {
                    space_audience(plan, self.roots.space, def, name, roles)
                };
                for &principal in principals {
                    let name = subject(principal);
                    for def in plan.policies.values() {
                        initial.push(readers(def, &name)?);
                    }
                }
                for &writer in writers {
                    let name = subject(writer);
                    initial.extend(stored_labels(plan, writer, |def| readers(def, &name)));
                }
            }
        }
        initial.extend(writers.iter().flat_map(|&p| principal_labels(p)));
        Ok(initial)
    }

    fn register_principals(
        &self,
        store: &mut Store,
        labels: &mut LabelStore,
        principals: &[PrincipalId],
        writers: &[PrincipalId],
    ) -> HostResult<()> {
        labels.intern_labels(store, &self.principal_classes(principals, writers)?)?;
        // Admission can use a supplier class only after the dictionary commits.
        let mut supplied = self
            .supplied
            .write()
            .map_err(|_| "Supplier lock poisoned")?;
        for &principal in writers {
            supplied.insert(
                principal,
                class(labels, client::supplied_label(subject(principal)))?,
            );
        }
        Ok(())
    }

    fn initial_rows(
        &self,
        plan: &ExecutablePlan,
        state: &install::State,
        labels: &LabelStore,
    ) -> HostResult<seed::Seeds> {
        let identity = self.identity.as_ref().ok_or("Missing mint")?;
        let state_id =
            |relation, owner| state_id(identity, plan.header.lineage, state.owner, relation, owner);
        self.seed_rows(plan, state, labels, state_id)
    }

    fn policy(
        &self,
        instance: [u8; 32],
        plan: &ExecutablePlan,
        labels: &LabelStore,
        actor: ActingSession,
        time: i64,
        limit: Option<&ReadLimit>,
    ) -> HostResult<BrowserPolicy> {
        self.reader_policy(instance, plan, labels, actor, time, limit)?
            .ok_or_else(|| "Instance input unavailable".into())
    }

    /// `limit` is that of the session that is shown the result. An event has none:
    /// its handler reads what the person may read, and `check_delivery` applies the
    /// limit to what the session is told.
    fn base_policy(
        &self,
        instance: [u8; 32],
        labels: &LabelStore,
        actor: ActingSession,
        time: i64,
        limit: Option<&ReadLimit>,
    ) -> BrowserPolicy {
        BrowserPolicy {
            access: commonfabric_core_exec::cfc::Stored {
                limit: limit.cloned(),
                ..Default::default()
            },
            viewer_role: role(actor.principal, &self.roots.roles),
            time: time.max(0) as u64 / 1000,
            position: labels.position(),
            instance,
            partition: partition(actor.principal),
            ..Default::default()
        }
    }

    fn reader_policy(
        &self,
        instance: [u8; 32],
        plan: &ExecutablePlan,
        labels: &LabelStore,
        actor: ActingSession,
        time: i64,
        limit: Option<&ReadLimit>,
    ) -> HostResult<Option<BrowserPolicy>> {
        let policy = self.base_policy(instance, labels, actor, time, limit);
        self.input_policy(policy, plan, labels, actor, false)
    }

    fn input_policy(
        &self,
        mut policy: BrowserPolicy,
        plan: &ExecutablePlan,
        labels: &LabelStore,
        actor: ActingSession,
        root_read: bool,
    ) -> HostResult<Option<BrowserPolicy>> {
        let state = self
            .installations
            .get(&policy.instance)
            .filter(|s| s.lineage == plan.header.lineage)
            .ok_or("Unknown instance")?;
        let name = subject(actor.principal);
        policy.inputs.clone_from(&state.inputs);
        if let Some(directory) = &state.selection.directory {
            let admits = self.roots.admits(actor, labels, policy.time);
            let keeps = |id: &InputId| {
                crate::directory::application::inputs::keeps_readers(plan, state.inputs.get(id))
            };
            if !directory.readable(&name, admits, labels, policy.time, root_read, keeps) {
                return Ok(None);
            }
            self.roots.check_shapes(
                actor,
                labels,
                directory
                    .reference_labels(actor.principal)
                    .iter()
                    .map(Option::as_ref),
            )?;
        }
        let empty = PlanTable::new();
        let roles = state
            .selection
            .directory
            .as_ref()
            .map_or(&empty, |d| &d.roles);
        for (&id, def) in &plan.policies {
            let label = space_audience(plan, self.roots.space, def, &name, roles)?;
            policy.bindings.insert(id, class(labels, label)?);
            let floors = checked(integrity_floor(&def.integrity, &name))?;
            if !floors.is_empty() {
                policy.floors.insert(id, floors);
            }
        }
        policy.policy_space =
            (!plan.interface.module_policies.is_empty()).then_some(self.roots.space);
        if !plan.interface.module_policies.is_empty()
            && policy.viewer_role.is_some_and(Role::can_read)
            && let Some(fact) = commonfabric_core_exec::cfc::reader_fact(
                self.roots.space,
                &name,
                self.publication.roles.role(actor.principal),
            )
        {
            policy.access.facts.push(fact.clone());
            policy.access.display.push(fact);
        }
        let parts = || self.assets.parts(plan).every();
        self.roots.read_facts(actor, plan, parts, &mut policy);
        Ok(Some(policy))
    }
}

// Extract the server-only fact before building either wire message.
fn take_reader(policy: &mut BrowserPolicy) -> Option<Atom> {
    let access = &mut policy.access;
    let index = access
        .facts
        .iter()
        .position(|a| matches!(a, Atom::SpaceReader { .. }))?;
    let reader = access.facts.remove(index);
    access.display.retain(|a| a != &reader);
    Some(reader)
}

fn checked<T>(result: Result<T, commonfabric_core_exec::Refusal>) -> HostResult<T> {
    result.map_err(|error| Failure::new("execution", error).into())
}

fn view_encoding(roots: &roots::Roots, peer: &Peer) -> commonfabric_core_abi::ViewEncoding {
    roots
        .sessions
        .get(&peer.actor.id)
        .map(|s| s.views)
        .unwrap_or_default()
}

fn encode_first(
    encoding: commonfabric_core_abi::ViewEncoding,
    first: &mut CheckedFirst,
    expose: &dyn Fn(&Label) -> Label,
) -> HostResult<FirstMessage> {
    let bytes = first
        .encode_with(|first| encoding.first(first, expose))
        .ok_or("Invalid first encoding")?;
    let ServerMessage::First(reply) = ServerMessage::decode(&bytes)? else {
        return Err("Expected first".into());
    };
    Ok(reply)
}

/// The partitions in which a page can find a private answer. The labels
/// still have to admit the reader within the bounds of the session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct AnswerReaders {
    pub instance: [u8; 32],
    pub actor: PrincipalId,
    pub delegated: Option<PrincipalId>,
}

impl AnswerReaders {
    fn for_page(instance: [u8; 32], actor: ActingSession, roots: &roots::Roots) -> Self {
        Self {
            instance,
            actor: actor.principal,
            delegated: roots.reader(actor),
        }
    }

    /// A private demand row names its instance and its full issuer. The short
    /// partition number alone does not identify a reader.
    pub(crate) fn includes(
        &self,
        plan: &ExecutablePlan,
        relation: RelationId,
        row: &image::Row,
    ) -> Option<bool> {
        if row.partition == 0
            || !commonfabric_core_verify::upgrade::fixed_response(plan, relation)
            || !plan
                .rules
                .get(&RuleId(relation.0))
                .is_some_and(|rule| matches!(rule.trigger, RuleTrigger::Demand { .. }))
        {
            return None;
        }
        Some(
            row.owner == self.instance
                && std::iter::once(self.actor)
                    .chain(self.delegated)
                    .any(|reader| {
                        row.partition == partition(reader) && row.issuer == Some(reader.0)
                    }),
        )
    }
}

#[derive(Clone)]
struct Reader {
    principal: PrincipalId,
    instance: Option<[u8; 32]>,
    answers: Option<AnswerReaders>,
    selection: Arc<install::Selection>,
}

impl From<PrincipalId> for Reader {
    fn from(principal: PrincipalId) -> Self {
        Self {
            principal,
            instance: None,
            answers: None,
            selection: Default::default(),
        }
    }
}

impl Reader {
    fn visible(&self, plan: &ExecutablePlan, r: RelationId, row: &image::Row) -> bool {
        if let Some((_, scope)) = calls::caller(plan, r) {
            let of = |instance| calls::belongs(scope, row, &instance, self.principal);
            return self.instance.is_some_and(of);
        }
        if let Some(visible) = self
            .answers
            .and_then(|readers| readers.includes(plan, r, row))
        {
            return visible;
        }
        self.selection.visible(
            r,
            plan.relations[&r].scope,
            row.partition,
            row.owner,
            self.principal,
        )
    }
}

impl BrowserBindings {
    fn reader(&self, principal: PrincipalId, instance: [u8; 32]) -> Reader {
        Reader {
            principal,
            instance: Some(instance),
            answers: None,
            selection: self.installations[&instance].selection.clone(),
        }
    }
}

fn visible_to(scope: Scope, part: u32, owner: [u8; 32], p: PrincipalId) -> bool {
    match scope {
        Scope::PerSpace => part == 0,
        Scope::PerUser => part == partition(p) && owner == p.0,
        Scope::PerSession => false,
    }
}

/// Builds a portable row for the browser's unindexed image.
fn confirmed_row(relation: RelationId, mut row: image::Row) -> ConfirmedRow {
    // CRAB omits the server's per-index classes. The first paint must use
    // the same row layout the browser reconstructs from the wire.
    row.visibility.clear();
    ConfirmedRow { relation, row }
}

fn table(
    labels: &LabelStore,
    policy: &BrowserPolicy,
    rows: &[ConfirmedRow],
) -> HostResult<BTreeMap<u32, Label>> {
    let mut classes: BTreeSet<_> = policy.bindings.values().copied().collect();
    for r in rows {
        classes.extend(row_classes(&r.row));
    }
    classes.remove(&0);
    classes
        .into_iter()
        .map(|id| Ok((id, portable_class(labels, id)?)))
        .collect()
}

/// Classes that survive conversion to an unindexed client row.
fn row_classes(row: &image::Row) -> impl Iterator<Item = u32> + '_ {
    let derived = row
        .fields
        .keys()
        .any(|field| !row.field_labels.contains_key(field));
    std::iter::once(row.labels.existence)
        .chain(row.field_labels.values().copied())
        .chain(derived.then_some(row.labels.derived))
        .filter(|&id| id != 0)
}

pub(crate) fn portable_class(labels: &LabelStore, id: u32) -> HostResult<Label> {
    if id == 0 {
        return Ok(Label::default());
    }
    let shape = labels.class_shape(id).ok_or("Missing durable class")?;
    portable_shape(shape)
}

fn portable_shape(shape: &FactoredLabel) -> HostResult<Label> {
    if !shape.exchange_units().is_empty() {
        return Err("Non-portable label".into());
    }
    Ok(Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    })
}

fn policy_time(seq: &Sequencer) -> HostResult<i64> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(seq
        .coarse_time_ms()
        .max(i64::try_from(now.as_secs())?.saturating_mul(1000)))
}

fn receipt(request: &AdmittedRequest, generation: u64, disposition: Disposition) -> call::Outcome {
    call::Outcome {
        not_kept: vec![],
        observation: None,
        event: Some(request.message.client_event_id.clone()),
        request: None,
        generation,
        disposition,
    }
}

/// Settle the poisoned retry key without invoking its handler again.
pub(crate) fn record_fault(
    store: &mut Store,
    request: &AdmittedRequest,
    limits: &crate::queue::Limits,
) -> HostResult<()> {
    let mut sequencer = Sequencer::open(
        store,
        commonfabric_core_store::sequencer::BatchLimits {
            max_events: 1,
            max_bytes: limits.batch_bytes(),
        },
    )?;
    let generation = sequencer.durable().generation;
    let mut fault = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        Ok(EventOverlay::new(EventOutcome::Invocation {
            receipt: Box::new(receipt(request, generation, Disposition::Fault)),
            applied: false,
        }))
    };
    sequencer.submit(
        vec![request.queued()],
        &mut fault,
        BatchOptions {
            coarse_time_ms: request.admitted_at_ms(),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// Why a person may not send an event that needs `required` at least. A control
/// for the owner names the owner, so that nobody asks for a role that would not
/// be enough.
fn missing_role(
    person: Option<Role>,
    required: Role,
    plan: &ExecutablePlan,
    handler: u32,
) -> ReasonClass {
    let owner = plan.interface.owner_handlers.contains(&HandlerId(handler));
    ReasonClass::missing_role(person, if owner { Role::Owner } else { required })
}

fn refused(class: ReasonClass) -> Disposition {
    match Reason::from_class(class) {
        Some(reason) => Disposition::Refused { reason },
        None => Disposition::Fault,
    }
}

pub(crate) fn browser(identity: &SpaceIdentity, actor: ActingSession) -> BrowserSession {
    let id = mint(
        identity,
        &Cause::Created {
            ingress: actor.id.0,
            site: SiteId(actor.principal.0),
            ordinal: 0,
        },
    );
    BrowserSession {
        id: id.as_bytes().to_vec(),
        principal: subject(actor.principal),
    }
}

fn subscription(
    request: &SubscribeMessage,
    row: commonfabric_core_store::instances::Instance,
) -> HostResult<BrowserSubscription> {
    Ok(BrowserSubscription {
        id: request.sub_id,
        space: request.space.clone(),
        instance: row.id.as_bytes().to_vec(),
        plan: row.plan,
        view: ViewId(request.view),
        params: commonfabric_core_abi::view_parameters(&request.parameters)
            .ok_or("Invalid parameters")?,
        window: window(&request.window)?,
    })
}

fn window(request: &crate::protocol::ViewWindow) -> HostResult<ViewWindow> {
    Ok(ViewWindow {
        after: if request.cursor.is_empty() {
            None
        } else {
            Some(Id::from_bytes(request.cursor.as_slice().try_into()?))
        },
        count: Some(request.count),
    })
}

pub(crate) fn is_refresh(message: &EventMessage) -> bool {
    HandlerId(message.handler) == views::REFRESH && message.arguments.is_empty()
}

impl BrowserBindings {
    fn event_demands(&self, actor: ActingSession) -> Option<&BTreeMap<u32, Demand>> {
        if let Some(retry) = &self.retry {
            let (owner, demands) = retry.demands.get(&actor.id)?;
            return (*owner == actor).then_some(demands);
        }
        let peer = self.peers.get(&actor.id)?;
        (peer.actor == actor).then_some(&peer.demand)
    }

    fn report_event(
        &self,
        hash: PlanHash,
        request: &AdmittedRequest,
        error: &(dyn std::error::Error + 'static),
    ) {
        let view = self.peers.get(&request.session.id).and_then(|peer| {
            peer.demand
                .values()
                .find(|d| {
                    d.subscription.instance == request.target.instance || d.children.contains(&hash)
                })
                .map(|d| d.subscription.view)
        });
        let phase = if is_refresh(&request.message) {
            "editor"
        } else {
            "event"
        };
        report(Some(hash), view, phase, "evaluate", error);
    }

    /// Whether a page of this session shows `instance` through plan `hash`.
    fn mounted(&self, id: SessionId, instance: [u8; 32], hash: PlanHash) -> bool {
        self.peers.get(&id).is_some_and(|peer| {
            peer.demand
                .values()
                .filter(|d| d.withdrawn.is_none())
                .any(|d| {
                    d.subscription.instance == instance && d.subscription.plan == hash
                        || d.applied.get(&Id::from_bytes(instance)) == Some(&hash)
                        || d.children.contains(&hash)
                            && self.assets.installed_plan(hash).is_some_and(|asset| {
                                self.configured_state(asset.installed.verified().header.lineage)
                                    .is_some_and(|state| state.owner == instance)
                            })
                })
        })
    }

    fn evaluate(
        &mut self,
        verified: &commonfabric_core_exec::VerifiedPlan,
        request: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &mut LabelStore,
        worlds: &mut Worlds,
        decided_by: Option<&commonfabric_core_kernel::FactoredLabel>,
    ) -> HostResult<EventOverlay> {
        let actor = request.session;
        let plan = verified.executable();
        let head = self
            .root
            .as_ref()
            .ok_or("Missing image")?
            .positions()
            .clone();
        let finish = |disposition| -> HostResult<EventOverlay> {
            Ok(EventOverlay::new(EventOutcome::Invocation {
                applied: matches!(disposition, Disposition::Committed { .. }),
                receipt: Box::new(receipt(request, head.generation, disposition)),
            }))
        };
        let decline = |class| finish(refused(class));
        // The event of a rule is settled, because nobody sends it again.
        let repeatable = request.rule.is_none();
        if let Some(auth) = self.roots.sessions.get(&actor.id)
            // The directory checked the grant at admission. A device
            // linked during this tick was absent at the tick's start.
            && auth.live(crate::lifecycle::now().max(request.admitted_at_ms() as u64)).is_err()
        {
            return decline(ReasonClass::ENDED);
        }
        let refresh = request.rule.is_none() && is_refresh(&request.message);
        let required = if refresh { Role::Reader } else { Role::Writer };
        let person = role(actor.principal, &self.roots.roles);
        if person.is_none_or(|r| r < required) {
            let handler = match request.rule {
                Some(id) => plan.rules[&id].handler.0,
                None => request.target.handler,
            };
            return decline(missing_role(person, required, plan, handler));
        }
        if request.rule.is_none()
            && !refresh
            && request.message.handler != EDIT
            && verified
                .session_handler(HandlerId(request.target.handler))
                .is_none()
        {
            return decline(ReasonClass::NotFound);
        }
        if refresh {
            let policy = self.policy(
                request.target.instance,
                plan,
                labels,
                actor,
                request.admitted_at_ms(),
                None,
            )?;
            let Some(demands) = self.event_demands(actor) else {
                return decline(ReasonClass::NotFound);
            };
            let fields = views::session_fields(
                plan,
                &policy,
                demands
                    .values()
                    .filter(|d| d.subscription.instance == request.target.instance)
                    .flat_map(|d| {
                        views::controllers(plan, d.subscription.view, d.remote.iter().copied())
                    }),
            );
            let edits = crate::directory::application::checked_controls(
                plan,
                &policy,
                &fields,
                &request.message.session_values,
                labels.dictionary(),
            );
            let Some(edits) = edits.filter(|edits| !edits.is_empty()) else {
                return decline(ReasonClass::Invalid);
            };
            self.session_edits.insert(request.ingress(), edits);
            return finish(Disposition::Committed {
                positions: call::Positions {
                    space: head.space_position,
                    user: None,
                },
                result: Shown::Value(Stored::Unit),
                minted: vec![],
            });
        }
        if request.message.evidence.is_some() {
            return decline(ReasonClass::Evidence);
        }
        let rule = request.rule.map(|id| &plan.rules[&id]);
        let handler = match rule {
            Some(rule) => rule.handler,
            None => HandlerId(request.target.handler),
        };
        // A reviewed handler needs an authenticated claim in the same
        // transaction, including for an event formed under an older plan.
        if plan.interface.reviewed_writers.contains(&handler) {
            return decline(ReasonClass::Evidence);
        }
        if plan.interface.owner_handlers.contains(&handler) && person != Some(Role::Owner) {
            return decline(ReasonClass::missing_role(person, Role::Owner));
        }
        let message = &request.message;
        let mut created = commonfabric_core_abi::NewRows::default();
        for dependency in &message.dependencies {
            let Some(EventOutcome::Invocation { receipt, .. }) =
                overlay.predecessor(&actor.principal.0, &request.target.instance, dependency)?
            else {
                return decline(ReasonClass::Dependency);
            };
            let Disposition::Committed { minted, .. } = receipt.disposition else {
                return decline(ReasonClass::Dependency);
            };
            created.insert(dependency, minted);
        }
        let policy = self.policy(
            request.target.instance,
            plan,
            labels,
            actor,
            request.admitted_at_ms(),
            None,
        )?;
        let upload = worlds.uploads.remove(&request.ingress());
        let mut scratch = self.event_row.as_ref().map(|_| Worlds::default());
        let mut guard = scratch.as_mut().unwrap_or(worlds).project(
            verified,
            self.viewer(actor, policy.instance, columns::Source::Overlay(overlay)),
            &policy,
            labels,
            self.root.as_ref().ok_or("Missing image")?,
            Some(overlay),
        )?;
        if let Some((k, row)) = &self.event_row {
            guard.event_row(&policy, labels, k.relation, row)?;
        }
        let trail = Trail::new(policy.instance);
        let direct = self.compose_inputs(
            &mut guard,
            actor,
            &self.browser(actor),
            &policy,
            labels,
            columns::Source::Overlay(overlay),
            &|id| {
                let snapshot = overlay.durable_snapshot();
                crate::describe::visible_in(snapshot, actor.principal, labels, id, None)
            },
            None,
            None,
            &trail,
        )?;
        let projection = &mut *guard;
        self.roots.check_projection(actor, labels, projection)?;
        self.bind_local_roles(
            plan,
            self.roots.access(actor),
            &policy,
            &self.browser(actor),
            projection,
            labels,
            columns::Source::Overlay(overlay),
            |id| {
                let snapshot = overlay.durable_snapshot();
                crate::describe::visible_in(snapshot, actor.principal, labels, id, None)
            },
        )?;
        let dictionary = &mut projection.dictionary;
        let world = &mut projection.world;
        let homes = self.roots.attach(actor, plan, world);
        let connection = self.browser(actor);
        let (mut session, actor_display) = checked(policy.session(&connection, 0, dictionary))?;
        let limit = self.roots.limit(actor);
        let viewer = checked(told(&policy, limit, &connection, dictionary))?
            .unwrap_or_else(|| actor_display.clone());
        if let Some(directory) = &self.installations[&policy.instance].selection.directory {
            session.bind_owner(subject(directory.creator).as_str().into());
        }
        if let Some(auth) = self.roots.sessions.get(&actor.id) {
            session.bind_session_key(auth.signer().as_str().into());
        }
        if rule.is_none() && message.handler == EDIT {
            let Some(submission) = Submission::decode(&message.arguments) else {
                return decline(ReasonClass::Invalid);
            };
            let Some(input) = self.editor_input(
                actor,
                &submission.editor,
                verified.hash(),
                &request.target.instance,
            ) else {
                return decline(ReasonClass::NotFound);
            };
            let snapshot = overlay.durable_snapshot();
            let instance = Id::from_bytes(policy.instance);
            if !self.roots.can_read(actor) || !self.roots.sees_in(actor, snapshot, labels, instance)
            {
                return decline(ReasonClass::NotFound);
            }
            let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
            let identity = self.identity.as_ref().ok_or("Missing mint")?;
            let (bindings, authority) = Default::default();
            let mut part;
            let child;
            let mut owned = None;
            let disclose;
            let (verified, world, session) = if submission
                .editor
                .at
                .as_ref()
                .is_some_and(|at| !at.path.is_empty())
            {
                let page =
                    Evaluator::new(verified, world, &session, identity, &bindings, &authority);
                let Some(found) = self.part_editor(
                    actor,
                    &submission.editor,
                    input,
                    &page,
                    &viewer,
                    dictionary,
                    labels,
                    snapshot,
                ) else {
                    return decline(ReasonClass::NotFound);
                };
                part = found;
                if let Err(refusal) = part.world.check_presence(dictionary, &actor_display, input) {
                    return finish(refusal.disposition());
                }
                disclose = part.world.may_receive_presence(dictionary, &viewer, input);
                owned = Some(part.seed_editor(
                    overlay,
                    &mut result,
                    &projection.history,
                    labels,
                    dictionary,
                    input,
                    actor.principal,
                )?);
                child = part.plan.verified();
                (&child, &part.world, &part.session)
            } else {
                if policy.inputs.get(&input).is_some_and(|f| {
                    self.installations[&policy.instance].external(f.relation, f.field)
                }) {
                    return decline(ReasonClass::Unsupported(Unsupported::Linked));
                }
                if let Err(refusal) = world.check_presence(dictionary, &actor_display, input) {
                    return finish(refusal.disposition());
                }
                disclose = world.may_receive_presence(dictionary, &viewer, input);
                dispatch::Edits::seed_text(
                    &dispatch::Transaction {
                        host: self,
                        request,
                        labels,
                        overlay,
                        allocations: &Default::default(),
                    },
                    plan,
                    projection,
                    input,
                    &mut result,
                )?;
                (verified, &projection.world, &session)
            };
            // An edit can run without telling its sender the version of
            // the text or whether the supplied base was current.
            let declined = |reason| {
                if disclose {
                    decline(reason)
                } else {
                    finish(Disposition::Undisclosed)
                }
            };
            let dictionary = &mut projection.dictionary;
            let version = match dispatch::edit_text(
                &Evaluator::new(verified, world, session, identity, &bindings, &authority),
                dictionary,
                labels,
                overlay,
                &mut result,
                dispatch::Edit {
                    input,
                    part: owned.is_some(),
                    base: submission.base,
                    changes: submission.changes,
                    history: &projection.history,
                },
            ) {
                Ok(Ok(version)) => version,
                Ok(Err(commonfabric_core_ir::collaborative::Error::Stale)) => {
                    return declined(ReasonClass::Expired);
                }
                Ok(Err(_)) => return declined(ReasonClass::Invalid),
                Err(error) if error.is::<binding::Error>() => return Err(error),
                Err(error) => {
                    self.report_event(verified.hash(), request, &*error);
                    return finish(if disclose {
                        Disposition::Fault
                    } else {
                        Disposition::Undisclosed
                    });
                }
            };
            let partition = result.upserts.last().ok_or("Missing text row")?.1.partition;
            if let Some(mut edit) = owned {
                let (_, row) = result.upserts.pop().ok_or("Missing edited text")?;
                edit.write.value.value = row.fields[&edit.field.field].clone();
                edit.write.value.label = row.field_labels[&edit.field.field];
                result.upserts.pop().ok_or("Missing initial text")?;
                result.part_text.push(edit);
            }
            let disposition = Disposition::Committed {
                positions: call::Positions {
                    space: head.space_position + u64::from(partition == 0),
                    user: (partition != 0)
                        .then(|| head.partitions.get(&partition).copied().unwrap_or_default() + 1),
                },
                result: Shown::Value(Stored::Int(version.try_into()?)),
                minted: vec![],
            };
            let disposition = if disclose {
                disposition
            } else {
                Disposition::Undisclosed
            };
            result.commit_decision = EventOutcome::Invocation {
                applied: true,
                receipt: Box::new(receipt(request, head.generation, disposition)),
            };
            if let Some(scan) = request.scan.as_deref() {
                result.rule_firings.push(scan.clone());
            }
            return Ok(result);
        }
        let mut home_inputs = homes.bind(
            verified,
            world,
            &session,
            self.identity.as_ref().ok_or("Missing mint")?,
            dictionary,
        )?;
        home_inputs.extend(direct);
        let externals = provider::resolve_external_handles(
            verified,
            &home_inputs,
            world,
            &session,
            self.identity.as_ref().ok_or("Missing mint")?,
            dictionary,
            &self.roots.homes,
            self.directory_links.get(&actor.id).map(Arc::as_ref),
            &|id| Ok(overlay.durable_snapshot().external_instance(id)?),
            // The caller can pass a handle that only an unread wish resolves.
            &|_| true,
            None,
            &trail,
        )?;
        if composition::lists_absent(plan) {
            let clearance = session.clearance();
            home_inputs.extend(composition::named_lists(
                verified, clearance, dictionary, world,
            )?);
        }
        // The sender has to look again before it acts on a row that the run of
        // an earlier event did not create where the sender expected it.
        let unnamed = |class| {
            decline(if created.missed() {
                ReasonClass::Evidence
            } else {
                class
            })
        };
        let owner = if let Some(bytes) = &message.owning_row {
            let owner = <[u8; 32]>::try_from(bytes.as_slice())
                .ok()
                .or_else(|| created.get(&commonfabric_core_abi::Core::allocation_cause(bytes)?));
            let Some(owner) = owner else {
                return unnamed(ReasonClass::NotFound);
            };
            Some(owner)
        } else {
            None
        };
        let supplied = dictionary.intern(client::supplied_label(subject(actor.principal)))?;
        let argument = if let Some((event, source)) = &upload {
            Some(checked(commonfabric_core_exec::across::transfer(
                event, source, dictionary,
            ))?)
        } else if rule.is_none() {
            let Some(event) = commonfabric_core_abi::Core::resolved_arguments(
                &message.arguments,
                &supplied,
                &created,
            )
            .filter(crate::resolve::valid_principals) else {
                return unnamed(ReasonClass::Invalid);
            };
            Some(event)
        } else {
            None
        };
        let Some(mut values) =
            commonfabric_core_abi::Core::tab_values(&message.session_values, &supplied, &created)
        else {
            return unnamed(ReasonClass::Invalid);
        };
        let definition = &plan.handlers[&handler];
        let Some(carried) = crate::resolve::take_called(plan, definition, &policy, &mut values)
        else {
            return decline(ReasonClass::Invalid);
        };
        if !crate::resolve::valid_tab_values(plan, definition, &policy, world, &values) {
            return decline(ReasonClass::Invalid);
        }
        admit_calls(plan, handler, world, dictionary)?;
        // Later events of the batch find a projection without these rows.
        let mut stated = std::borrow::Cow::Borrowed(&*world);
        if !values.lists.is_empty() {
            let world = stated.to_mut();
            client::tab_lists::state_lists(world, &values.lists, &session, &supplied);
        }
        // The browser holds no session field of an instance that the server draws
        // inside a page.
        let from_tab = rule.is_none() && self.event_demands(actor).is_some();
        let drawn_by_server =
            from_tab && !self.browser_holds(actor.id, policy.instance, verified.hash());
        if drawn_by_server {
            let mount = (policy.instance, verified.hash());
            let fields = self.session_fields(actor.id, mount, Some(overlay));
            for (slot, field) in fields.unwrap_or_default() {
                let key = client::session_key(policy.instance, slot.relation, policy.partition);
                let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
                let held = checked(field.restore(plan, ty, dictionary))?;
                values.fields.entry((key, slot.field)).or_insert(held);
            }
        }
        let named = demand::stated_rows(plan, &values);
        if !named.is_empty() {
            self.session_named.insert(request.ingress(), named);
        }
        let (loaded, activated) = (&projection.loaded, &projection.activated);
        let gone = checked(client::settle_tab_values(
            &stated,
            plan,
            &mut values,
            session.clearance(),
            &|relation| loaded.contains(&relation) || activated.contains(&relation),
            dictionary,
        ))?;
        if !gone.is_empty() && !values.lists.is_empty() {
            client::tab_lists::restate_lists(stated.to_mut(), &values.lists);
        }
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let allocations = Default::default();
        // A program can send the number of a control that no page showed it.
        let shown = request.message.plan.map_or(verified.hash(), PlanHash);
        let from_view = self.mounted(actor.id, request.target.instance, shown);
        let decided = decided_by.map(|label| dictionary.intern(label.clone()));
        let decided = decided.transpose()?;
        let mut evaluator = Evaluator::new(
            verified,
            &stated,
            &session,
            self.identity.as_ref().ok_or("Missing mint")?,
            &bindings,
            &authority,
        );
        evaluator.gone = Some(&gone);
        if owner.is_some_and(|id| {
            client::tab_lists::has_row(&values.lists, &id)
                || !evaluator.may_name_owner(&id, dictionary)
        }) || !client::tab_lists::may_name(&evaluator, &values.lists, dictionary)
        {
            return decline(ReasonClass::NotFound);
        }
        if rule.is_none() {
            evaluator.origin = EventOrigin::Session;
            evaluator.from_view = from_view;
        }
        evaluator.allocations = Some(&allocations);
        evaluator.together = decided.as_ref();
        evaluator.session_inputs = Some(&values.fields);
        let mut fuel = request.fuel();
        let event = if let Some(rule) = rule {
            let mut counters = Default::default();
            let output = match evaluator.query(rule.query, &[], dictionary, fuel, &mut counters) {
                Ok(output) => output,
                Err(_) if world.withheld.read().is_some() => {
                    return decline(ReasonClass::Unavailable);
                }
                Err(error) => {
                    return finish(error.disposition());
                }
            };
            fuel = fuel.saturating_sub(counters.fuel_used);
            if output.existence != dictionary.public()
                || output.rows.len() != 1
                || output.rows[0].record.label != dictionary.public()
            {
                return decline(ReasonClass::Invalid);
            }
            output.rows.into_iter().next().unwrap().record
        } else {
            argument.expect("Browser invocation has decoded arguments")
        };
        let mut args = vec![event];
        for &input in definition.state.values() {
            let value = match home_inputs.get(&input) {
                Some(value) => Ok(value.clone()),
                None => evaluator.input(input, dictionary),
            };
            match value {
                Ok(value) if !matches!(*value.value, Value::Reason(_)) => args.push(value),
                _ if let Some(space) = world.withheld.read() => {
                    *self.unread.lock().unwrap() = repeatable.then_some(space);
                    return decline(ReasonClass::Unavailable);
                }
                value => match (evaluator.wish_refusal(input), value) {
                    (Some(refusal), _) => return finish(refusal),
                    (None, Ok(value)) => args.push(value),
                    (None, Err(error)) => return finish(error.disposition()),
                },
            }
        }
        let (execution, mut observation) =
            evaluator.invoke_labeled(handler, args, request.ingress(), dictionary, fuel, &viewer);
        // After the handler has run, a refusal can depend on what it read.
        let settle = |disposition, observation: Option<ObservationLabel>| {
            let disposition = match observation {
                Some(_) => disposition,
                None => Disposition::Undisclosed,
            };
            let mut result = finish(disposition)?;
            result.commit_decision.record_invocation(observation);
            Ok(result)
        };
        // The handler ran without a value it asked for.
        if let Some(space) = world.withheld.read() {
            *self.unread.lock().unwrap() = repeatable.then_some(space);
            return decline(ReasonClass::Unavailable);
        }
        let (mut run, mut disposition) = match execution {
            Ok(execution) => execution,
            Err(disposition) => return settle(disposition, observation),
        };
        if run
            .changes
            .iter()
            .any(|entry| matches!(&entry.change, Change::CreateInstance { .. }))
        {
            return decline(ReasonClass::Unsupported(Unsupported::Instance));
        }
        if run.changes.iter().any(|entry| matches!(&entry.change,
            Change::Set(row, field, _) if self.installations[&policy.instance].external(row.relation, *field)
        )) {
            return settle(refused(ReasonClass::Unsupported(Unsupported::Linked)), observation);
        }
        if !client::tab_lists::knew_reads(plan, &run, &values, drawn_by_server)
            || client::tab_lists::leaves_row(plan, &run)
        {
            return settle(refused(ReasonClass::Invalid), observation);
        }
        if let Some(disposition) =
            run.refuse_foreign_files(&self.roots.space, plan, &viewer, dictionary)
        {
            return settle(disposition, observation);
        }
        if from_tab {
            // A page that the browser evaluates keeps no values here. The rows
            // that they name are still needed.
            let written = run.changes.iter().filter_map(|entry| match &entry.change {
                Change::Set(key, field, value)
                    if plan.relations[&key.relation].scope == Scope::PerSession
                        && *key
                            == client::session_key(
                                policy.instance,
                                key.relation,
                                policy.partition,
                            ) =>
                {
                    let relation = key.relation;
                    let field = *field;
                    Some((FieldUse { relation, field }, value))
                }
                _ => None,
            });
            let named = demand::named_rows(plan, written);
            if !named.is_empty() {
                let all = self.session_named.entry(request.ingress()).or_default();
                all.extend(named);
            }
        }
        let mut tab = columns::Tab::of_event(&values);
        let sends = (run.changes.iter()).any(|e| matches!(e.change, Change::SendMember(..)));
        let mut together = Together::default();
        if sends {
            together.ran(&run, dictionary)?;
        }
        let own_changes = tab.record(plan, handler, &mut run, |_| false).to_vec();
        // Upload evidence is specific to a receipt. Stage the exact shapes
        // that survived execution, including any destination confidentiality.
        if upload.is_some() {
            for entry in &run.changes {
                match &entry.change {
                    Change::Set(_, _, value) => {
                        labels.stage_class(dictionary.resolve(&value.label)?)?;
                    }
                    Change::Create(_, row) => {
                        for value in row.fields.values() {
                            labels.stage_class(dictionary.resolve(&value.label)?)?;
                        }
                    }
                    _ => {}
                }
            }
        }
        let tx = dispatch::Transaction {
            host: self,
            request,
            labels,
            overlay,
            allocations: &allocations,
        };
        let mut edits = dispatch::Edits::default();
        let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let staged = match edits.apply(world, policy.partition, &run, None) {
            Err(error) => {
                drop(guard);
                Err(error)
            }
            Ok(()) if sends => {
                // An uncommitted provider write must never survive a refusal in the
                // writer's projection cache. Isolate every participant until commit.
                let mut parent = std::mem::take(projection);
                drop(guard);
                // A member can call back into this instance, in the same tab.
                let world = &mut parent.world;
                for ((key, field), value) in values.fields {
                    if let Some(row) = world.rows.get_mut(&key) {
                        row.fields.insert(field, value);
                    }
                }
                client::tab_lists::state_lists(world, &values.lists, &session, &supplied);
                let brought = tab.carry(
                    &carried,
                    None,
                    plan,
                    &policy,
                    world,
                    &session,
                    &supplied,
                    &mut parent.dictionary,
                );
                if brought.is_none() {
                    worlds.invalidate_instance(request.target.instance);
                    return decline(ReasonClass::Invalid);
                }
                let partition = policy.partition.to_le_bytes();
                commonfabric_core_exec::runtime::apply_rows(world, &own_changes, &partition);
                tx.deliver(
                    worlds,
                    (
                        verified.hash(),
                        dispatch::Participant {
                            projection: parent,
                            edits,
                            tab,
                        },
                    ),
                    (run, together),
                    decided_by,
                    // A page can send its event again after it has moved on.
                    (from_tab || carried != Default::default()).then_some(&carried),
                    (&viewer, &mut observation),
                    fuel,
                    &mut result,
                )
            }
            Ok(()) => {
                let instance = policy.instance;
                let world::Projection {
                    world, dictionary, ..
                } = &mut *projection;
                let left = self.left_in_tab(actor, instance, verified, &tab, world, dictionary)?;
                let persisted = edits.persist(&tx, plan, projection, &mut result);
                drop(guard);
                persisted.map(|()| match left {
                    Ok(values) => dispatch::Delivery::Applied {
                        hidden: false,
                        left: vec![values],
                    },
                    Err(class) => dispatch::Delivery::Stopped(refused(class)),
                })
            }
        };
        let mut left = match staged {
            Ok(dispatch::Delivery::Applied { hidden, left }) => {
                if hidden {
                    disposition = Disposition::Undisclosed;
                    observation = None;
                }
                left
            }
            Ok(dispatch::Delivery::Stopped(failure)) => {
                worlds.invalidate_instance(request.target.instance);
                if matches!(disposition, Disposition::Undisclosed)
                    || matches!(failure, Disposition::Undisclosed)
                {
                    return finish(Disposition::Undisclosed);
                }
                return settle(failure, observation);
            }
            Err(error) if error.is::<binding::Error>() => return Err(error),
            Err(error) if error.is::<dispatch::NewClasses>() || error.is::<dispatch::Decided>() => {
                worlds.batch.decide(false);
                worlds.invalidate_instance(request.target.instance);
                if let Some(upload) = upload {
                    worlds.uploads.insert(request.ingress(), upload);
                }
                return Err(error);
            }
            Err(error) => {
                self.report_event(verified.hash(), request, &*error);
                worlds.invalidate_instance(request.target.instance);
                return finish(Disposition::Fault);
            }
        };
        // The results begin with the one of the event's own instance.
        left.sort_by_key(|left| left.instance != policy.instance);
        if observation.is_none() {
            disposition = Disposition::Undisclosed;
            // Nothing else says that the event had an effect (CALL-16).
            for left in &mut left {
                left.changes = None;
            }
        }
        // A refused event leaves every subscription on its prior controls.
        if let Some(demands) = self.event_demands(actor).filter(|_| from_tab) {
            let shown = demands.values().filter(|d| {
                d.subscription.instance == request.target.instance && !d.remote.is_empty()
            });
            let controllers = shown.flat_map(|d| {
                views::controllers(plan, d.subscription.view, d.remote.iter().copied())
            });
            let inputs = views::session_fields(plan, &policy, controllers);
            let own = left.iter_mut().find(|l| l.instance == policy.instance);
            let mut edits = own.map_or_else(BTreeMap::new, |l| std::mem::take(&mut l.edits));
            edits.retain(|slot, _| {
                inputs.contains(slot) && !plan.relations[&slot.relation].presence()
            });
            if !edits.is_empty() {
                self.session_edits.insert(request.ingress(), edits);
            }
            let results = left.iter_mut().filter_map(|left| {
                let changes = left.changes.take()?;
                let named = left.instance != policy.instance || !changes.given.is_empty();
                Some(client::SessionResult {
                    event: message.client_event_id.clone(),
                    called: named.then_some(left.instance),
                    plan: left.plan,
                    changes,
                })
            });
            let results: Vec<_> = results.collect();
            if !results.is_empty() {
                self.session_results.insert(request.ingress(), results);
            }
        }
        left.retain(|left| {
            from_tab && !(left.fields.is_empty() && left.lists.is_empty() && left.given.is_empty())
        });
        for left in &left {
            let mount = (self.roots.space, left.instance, left.plan);
            let values = columns::SessionValues {
                fields: [(mount, left.fields.clone())].into(),
                lists: left.lists.iter().map(|&id| (mount, id)).collect(),
                given: left.given.iter().map(|f| (mount, f.clone())).collect(),
                ..Default::default()
            };
            self.columns
                .stage_values(actor.id, request.ingress(), values);
        }
        if !self
            .columns
            .fits(&self.sessions, actor.id, overlay, &self.directory_links)
        {
            worlds.invalidate_instance(request.target.instance);
            return decline(ReasonClass::Budget);
        }
        if !left.is_empty() {
            self.session_fields.insert(request.ingress(), left);
        }
        if let Disposition::Committed { positions, .. } = &mut disposition {
            let mut touched = result
                .upserts
                .iter()
                .map(|(_, row)| row.partition)
                .collect::<BTreeSet<_>>();
            for &(relation, id) in &result.deletes {
                if let Some(row) = overlay.get(relation, &id)? {
                    touched.insert(row.partition);
                }
            }
            positions.space = head.space_position + u64::from(touched.contains(&0));
            if touched.contains(&policy.partition) {
                positions.user =
                    Some(head.partitions.get(&policy.partition).copied().unwrap_or(0) + 1);
            }
        }
        result.externals.extend(externals);
        result.commit_decision = EventOutcome::Invocation {
            receipt: Box::new(receipt(request, head.generation, disposition)),
            applied: true,
        };
        result.commit_decision.record_invocation(observation);
        Ok(result)
    }

    fn bind_slots(
        &self,
        policy: &mut BrowserPolicy,
        demand: &Demand,
        members: &BTreeMap<Id, PlanHash>,
        rows: &[ConfirmedRow],
    ) -> HostResult<()> {
        if demand.projected_only {
            let plan = self.assets.entries[&demand.subscription.plan]
                .installed
                .verified();
            policy.inputs.retain(|id, f| {
                plan.relations[&f.relation].scope == Scope::PerSession
                    || demand.holds.relations().any(|r| r == f.relation)
                    || demand.projected_editors.contains_key(id)
                        && rows.iter().any(|row| {
                            row.relation == f.relation && row.row.fields.contains_key(&f.field.0)
                        })
            });
        }
        policy.members.clone_from(members);
        let children = self
            .assets
            .delivery_hashes(demand.children.iter().chain(members.values()).copied())?;
        let page = self.installations.get(&policy.instance);
        let lock = std::cell::LazyCell::new(|| page.and_then(|p| p.selection.part_lock()));
        for hash in children {
            let child = self.assets.entries[&hash].installed.verified().executable();
            let mut inputs = BTreeMap::new();
            for &[i, r, f] in &self.seed.inputs {
                let input = InputId(i);
                let binding = FieldUse {
                    relation: RelationId(r),
                    field: FieldId(f),
                };
                if child.inputs.contains_key(&input)
                    && child
                        .relations
                        .get(&binding.relation)
                        .is_some_and(|relation| relation.fields.contains_key(&binding.field))
                    && inputs
                        .insert(input, binding.clone())
                        .is_some_and(|old| old != binding)
                {
                    return Err("Ambiguous child state binding".into());
                }
            }
            // A part can own session columns without an installation of its
            // own. The lock of the page's bundle names them.
            if demand.children.contains(&hash)
                && self.assets.installed_plan(hash).is_none()
                && child
                    .relations
                    .values()
                    .any(|r| r.scope == Scope::PerSession)
                && let Some(lock) = &*lock
            {
                cursor::session_inputs(child, lock, &mut inputs)?;
            }
            if demand.children.contains(&hash) && self.assets.installed_plan(hash).is_some() {
                policy.targets.insert(
                    hash,
                    Id::from_bytes(
                        self.configured_state(child.header.lineage)
                            .ok_or("Missing child target")?
                            .owner,
                    ),
                );
            }
            policy.children.insert(hash, inputs);
        }
        Ok(())
    }

    fn first(
        &mut self,
        image: &mut MemoryImage,
        read: &mut CoreRead,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<FirstMessage> {
        let (reply, demand) = self.open_view(image, read, actor, request, None)?;
        let peer = self.peers.get_mut(&actor.id).expect("subscribing peer");
        if !demand.missing_requests.is_empty() {
            self.pending_requests
                .entry(actor.id)
                .or_default()
                .insert(request.sub_id);
        }
        self.publication
            .dependencies
            .lock()
            .expect("handle table")
            .replace(
                engine::Owner::Subscription(actor.id, request.sub_id),
                demand.targets_read.clone(),
            );
        peer.demand.insert(request.sub_id, demand);
        peer.presence_dirty = true;
        Ok(reply)
    }

    /// Checks the first delivery without installing the subscription. A file
    /// fetch reads the plan and controls of just the delivering subscription.
    fn open_view(
        &mut self,
        image: &mut MemoryImage,
        read: &mut CoreRead,
        actor: ActingSession,
        request: &SubscribeMessage,
        fetch: Option<(PlanHash, &mut Recipient)>,
    ) -> HostResult<(FirstMessage, Demand)> {
        if !self.roots.can_read(actor) {
            return Err("Space read refused".into());
        }
        let row = self.resolve_root(read.store(), &request.instance)?;
        let hash = row.plan;
        if fetch.as_ref().is_some_and(|(plan, _)| *plan != hash) {
            return Err("The page changed plans".into());
        }
        let verified = self
            .assets
            .root(hash)
            .ok_or("Unknown instance")?
            .installed
            .verified();
        let plan = verified.executable();
        let mut policy = self.policy(
            *row.id.as_bytes(),
            plan,
            read.labels,
            actor,
            policy_time(read.sequencer)?,
            self.roots.limit(actor).as_ref(),
        )?;
        let subscription = subscription(request, row)?;
        let mut demand = Demand::new(
            &self.assets,
            plan,
            subscription.clone(),
            &policy,
            self.installations[&policy.instance]
                .selection
                .directory
                .is_some(),
            self.roots.sessions.get(&actor.id).is_some_and(|s| s.parts),
        )?;
        demand.request_id = request.request_id;
        demand.parameters.clone_from(&request.parameters);
        demand.role_revision = self.publication.role_revision;
        demand.loaded = self.loaded;
        let batch = read.sequencer.durable().batch;
        let resumed = crate::directory::application::resumed_controls(
            plan,
            &policy,
            &request.session_values,
            read.labels.dictionary(),
        );
        let resumed = resumed
            .into_iter()
            .map(|(field, value)| (field, (batch, value)));
        demand.controls.extend(resumed);
        if let Some(peer) = self.peers.get(&actor.id) {
            for (&sub, other) in &peer.demand {
                if other.subscription.instance != subscription.instance
                    || other.subscription.plan != subscription.plan
                    || (fetch.is_some() && sub != request.sub_id)
                {
                    continue;
                }
                // A sibling subscription can hold a newer value.
                demand.controls.extend(other.controls.clone());
                demand.carried.extend(other.carried.clone());
                demand.waiting.clone_from(&other.waiting);
            }
        }
        let session = self.browser(actor);
        let store = read.sequencer.store();
        let labels = &*read.labels;
        let mut required = BTreeSet::new();
        let defer = self.installations[&policy.instance]
            .selection
            .directory
            .is_some()
            && demand.projected_only
            && demand.prediction.is_empty()
            && !demand.project_children
            && !demand.opens_parts
            && demand.member_interfaces.is_empty()
            && demand.wishes.is_empty()
            // A demand rule can join a viewer-specific response before
            // the template selects its visible lists.
            && !plan.rules.values().any(|r| matches!(r.trigger, RuleTrigger::Demand { .. }))
            && !self.has_instances(policy.instance)
            && !collaborative::enabled(plan)
            && plan.interface.field_scopes.is_empty();
        for &view in &demand.mounted {
            let def = &plan.views[&view];
            let mut relations = demand::collections(plan, def.inputs.iter().cloned());
            if defer && !relations.is_empty() {
                demand::include_targets(plan, &mut relations);
                let (lists, rest): (BTreeSet<_>, BTreeSet<_>) = relations.iter().partition(|r| {
                    let relation = &plan.relations[r];
                    matches!(relation.scope, Scope::PerSpace | Scope::PerUser)
                        && !policy.inputs.values().any(|f| f.relation == **r)
                        && demand::carries_instances(plan, relation) == Some(false)
                });
                let loaded = |&r| image.sequenced().relation(key(plan, r)).is_some();
                if !lists.is_empty() && rest.iter().all(loaded) {
                    demand.deferred.insert(view, lists);
                    required.extend(rest);
                    continue;
                }
            }
            if let Some(QueryNode {
                operator: Operator::Scan { relation },
                ..
            }) = plan.queries[&def.query].nodes.first()
                && !plan.relations[relation].indexes.is_empty()
                && image.sequenced().relation(key(plan, *relation)).is_none()
                && !columns::private(plan)
                && !demand.display_views.contains(&view)
                && !self.installations[&policy.instance].selection.scoped()
                && projection::indexed(
                    &verified,
                    def.query,
                    *relation,
                    store,
                    labels,
                    &policy,
                    &session,
                    self.identity.as_ref().unwrap(),
                    image.sequenced(),
                    self.viewer(actor, policy.instance, columns::Source::Store(store)),
                )?
            {
                relations.remove(relation);
            }
            required.extend(relations);
        }
        demand.include_responses(plan, &mut required);
        if demand.project_children {
            required.extend(&demand.captures);
        }
        demand::include_targets(plan, &mut required);
        let deferred = demand.deferred.values().flatten().copied();
        demand.optional = deferred.filter(|r| !required.contains(r)).collect();
        let mut query = projection::Read {
            roots: &self.roots,
            sites: &self.sites,
            assets: &self.assets,
            host: self,
            root: self.root.as_ref().ok_or("Missing image")?,
            actor,
            session: &session,
            labels: read.labels,
            policy: &policy,
            identity: self.identity.as_ref().ok_or("Missing identity")?,
            revisions: &self.revisions,
            reshaped: &self.reshaped,
            store: read.sequencer.store(),
        };
        demand::include_targets(plan, &mut required);
        // First hydration can be the largest read of the subscription.
        // The caller restores the prior registration if admission fails.
        read.worlds.set_subscription(
            (actor.id, request.sub_id),
            Some((plan.header.lineage, policy.instance, actor.principal.0)),
        );
        let prepared = world::promote_with(
            &self.publication.dependencies,
            image,
            store,
            plan,
            required,
            (!demand.remote.is_empty()).then_some(world::Hydration {
                worlds: read.worlds,
                query: &query,
                verified: &verified,
                demand: &mut demand,
            }),
            None,
        )?;
        query.root = image.sequenced();
        let (mut projected, applied, mounts) = match prepared {
            Some(output) => output,
            None => query.project(&verified, &mut demand, read.worlds)?,
        };
        let mut rows = self.reader_rows(
            image.sequenced(),
            Release {
                plan: &verified,
                policy: &policy,
                session: &session,
            },
            actor,
            read.labels,
            &demand.relations,
        )?;
        rows.extend(demand.holds.deliver(
            &query,
            &verified,
            &mut projected,
            false,
            None,
            read.worlds,
        )?);
        rows.extend(demand.prediction_rows(
            Release {
                plan: &verified,
                policy: &policy,
                session: &session,
            },
            image.sequenced(),
            &self.viewer(actor, policy.instance, columns::Source::Store(store)),
            read.labels,
            &projected,
        )?);
        for row in &mut rows {
            demand.mask_editor(plan, &policy.inputs, row);
        }
        mounts::Places::deliver(mounts, &mut policy);
        self.bind_slots(&mut policy, &demand, &applied, &rows)?;
        let support = {
            let reader = self.reader(actor.principal, policy.instance);
            let knows = self.knows(actor, &session, &policy, read.labels)?;
            let support = demand.support(image.sequenced(), plan, reader.clone(), &knows, &rows)?;
            if self.names_removed(actor) {
                policy.removed = demand.removed(
                    image.sequenced(),
                    plan,
                    &reader,
                    knows,
                    rows.iter().chain(&support),
                )?;
            }
            support
        };
        let mut classes = table(read.labels, &policy, &rows)?;
        classes.extend(table(read.labels, &policy, &support)?);
        self.roots
            .check_local(actor, read.labels, classes.keys().copied())?;
        let classes = classes.into_iter().collect::<Vec<_>>();
        let peer = self.peers.entry(actor.id).or_insert_with(|| Peer {
            actor,
            recipient: Recipient::new(session.clone()),
            presence_dirty: false,
            session,
            demand: BTreeMap::new(),
            returned: BTreeMap::new(),
        });
        demand.applied = applied;
        let plans = self.assets.delivery(
            std::iter::once(hash).chain(
                demand
                    .children
                    .iter()
                    .chain(demand.applied.values())
                    .copied(),
            ),
            &request.held_plan_hashes,
        )?;
        let pos = read.sequencer.durable();
        let reader = take_reader(&mut policy);
        let first = client::First {
            policy: policy.clone(),
            request_id: request.request_id,
            sequence: 1,
            session: peer.session.clone(),
            subscription: subscription.clone(),
            space_position: pos.space_position,
            user_position: Some(*pos.partition_positions.get(&policy.partition).unwrap_or(&0)),
            rows,
            plans,
        };
        let release = Release {
            plan: &verified,
            session: &peer.session,
            policy: &policy,
        };
        let verified_plans = first
            .plans
            .iter()
            .filter_map(|plan| Some((plan.hash, self.assets.entries.get(&plan.hash)?)))
            .map(|(hash, asset)| (hash, asset.installed.clone()))
            .collect::<Vec<_>>();
        let paint = request.include_changes.then_some(verified_plans.as_slice());
        let mut checked_first = with_release_reader(reader.clone(), || {
            release.first_views(&first, &support, &classes, paint, projected)
        })
        .map_err(|error| Failure::new("first_views", error))?;
        let reply = encode_first(
            view_encoding(&self.roots, peer),
            &mut checked_first,
            &Self::delivery_labels(&self.roots, &self.assets, peer, reader)?,
        )?;
        let recipient = match fetch {
            Some((_, recipient)) => recipient,
            None => &mut peer.recipient,
        };
        checked(recipient.admit(&checked_first))?;
        Ok((reply, demand))
    }

    /// Preserves the viewer's checked reader alternative when the private
    /// module reference itself becomes opaque on the wire.
    fn delivery_labels<'a>(
        roots: &'a roots::Roots,
        assets: &PlanAssets,
        peer: &'a Peer,
        reader: Option<Atom>,
    ) -> HostResult<impl Fn(&Label) -> Label + 'a> {
        let expose = roots.projection(peer.actor, &peer.session.principal)?;
        let mut records = BTreeMap::new();
        if reader.is_some() {
            for (_, asset) in assets.installed_plans() {
                for record in checked(commonfabric_core_exec::cfc::exchange_records(
                    asset.installed.verified().executable(),
                    Some(roots.space),
                ))? {
                    records.insert(record.reference.clone(), record);
                }
            }
        }
        let records = records.into_values().collect::<Vec<_>>();
        Ok(move |label: &Label| {
            if !records.is_empty()
                && label
                    .confidentiality
                    .iter()
                    .flatten()
                    .any(|a| matches!(a, Atom::ModulePolicy(_)))
                && let Ok(resolved) =
                    commonfabric_core_kernel::decisions::exchange::evaluate_exchange_rules(
                        label,
                        reader.as_slice(),
                        &records,
                        commonfabric_core_kernel::DEFAULT_EXCHANGE_FUEL,
                    )
            {
                return expose(&resolved);
            }
            expose(label)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn refresh(
        &mut self,
        id: SessionId,
        seq: &Sequencer,
        labels: &mut LabelStore,
        delivery_time: i64,
        request: Option<&WindowMessage>,
        settlements: Vec<client::Settlement>,
        changed: &[commonfabric_core_store::sequencer::RowKey],
        worlds: &mut Worlds,
        deliveries: &mut BatchDelivery,
    ) -> HostResult<FrameDelivery> {
        let mut peer = self.peers.remove(&id).ok_or("Missing session")?;
        let mut ends = Ends::default();
        let result = self.project_peer(
            &mut peer,
            seq.store(),
            seq.durable(),
            labels,
            delivery_time,
            request,
            settlements,
            changed,
            worlds,
            &mut ends,
        );
        self.finish_peer(peer, seq, labels, worlds, deliveries, ends, result)
    }

    /// Whether a frame can name removed rows to this session. A page of an
    /// earlier build cannot read such a frame.
    fn names_removed(&self, actor: ActingSession) -> bool {
        let session = self.roots.sessions.get(&actor.id);
        session.is_some_and(|session| session.removed_rows)
    }

    /// Whether a row still exists at the time of the projection and the
    /// session may know of it.
    fn knows<'a>(
        &'a self,
        actor: ActingSession,
        session: &BrowserSession,
        policy: &BrowserPolicy,
        labels: &'a LabelStore,
    ) -> HostResult<impl Fn(&image::Row) -> bool + use<'a>> {
        let (reader, _) = checked(policy.session(session, 0, labels.dictionary()))?;
        let clearance = reader.clearance().clone();
        let time = policy.time;
        Ok(move |row: &image::Row| {
            if row.expiry.is_some_and(|end| end < 0 || (end as u64) < time) {
                return false;
            }
            let class = row.labels.existence;
            class == 0
                || cursor::resolved_class(labels, class).is_some_and(|l| clearance.allows(l))
                    && self
                        .roots
                        .check_local(actor, labels, std::iter::once(class))
                        .is_ok()
        })
    }

    /// Work on a detached recipient. The sequencer cannot advance while a
    /// worker borrows the committed head and its clearance inputs.
    #[allow(clippy::too_many_arguments)]
    fn project_peer(
        &self,
        peer: &mut Peer,
        store: &Store,
        head: &commonfabric_core_store::sequencer::SpacePositions,
        labels: &LabelStore,
        delivery_time: i64,
        request: Option<&WindowMessage>,
        settlements: Vec<client::Settlement>,
        changed: &[commonfabric_core_store::sequencer::RowKey],
        worlds: &mut Worlds,
        ends: &mut Ends,
    ) -> HostResult<FrameDelivery> {
        enum Reset {
            Withdraw,
            Retire,
        }

        let mut resets = Vec::new();
        let mut withdrawn = BTreeMap::new();
        let mut projections = views::Frames::new();
        let mut presence_dirty = request.is_some();
        let previous = request.and_then(|w| {
            peer.demand
                .get(&w.sub_id)
                .map(|d| (w.sub_id, d.subscription.window.clone()))
        });
        let mut active = None;
        let mut states = Vec::new();
        let mut previous_holds = Vec::new();
        let mut returned = std::mem::take(&mut peer.returned);
        let result: HostResult<FrameDelivery> = diagnostics::report_withheld(|| {
            if !self.roots.can_read(peer.actor) {
                return Err("Space read refused".into());
            }
            let mut classes = BTreeMap::new();
            let mut new_children = BTreeSet::new();
            let mut applied_updates = Vec::new();

            let mut reader = None;
            let mut frame = client::Frame {
                sequence: 1,
                deltas: vec![],
                plans: vec![],
                settlements,
            };
            for (&sub, demand) in &mut peer.demand {
                if request.is_some_and(|w| w.sub_id != sub) {
                    continue;
                }
                active = Some(sub);
                let verified = self.assets.entries[&demand.subscription.plan]
                    .installed
                    .verified();
                let plan = verified.executable();
                let root = self.root.as_ref().ok_or("Missing image")?;
                let instance = demand.subscription.instance.as_slice().try_into()?;
                let removed = !self.installations.contains_key(&instance);
                let limit = self.roots.limit(peer.actor);
                let policy = if removed {
                    None
                } else {
                    self.reader_policy(
                        instance,
                        plan,
                        labels,
                        peer.actor,
                        delivery_time,
                        limit.as_ref(),
                    )?
                };
                let unavailable = policy.is_none();
                let mut policy = match policy {
                    Some(policy) => policy,
                    None if demand.projected_only && request.is_none() => {
                        // Even an empty image must resolve every declared policy.
                        // Reuse only the declarations already admitted for this
                        // subscription. Access facts and inputs stay empty.
                        let prior = peer
                            .recipient
                            .policy(sub)
                            .ok_or("Missing previous policy")?;
                        let mut empty = self.base_policy(
                            instance,
                            labels,
                            peer.actor,
                            delivery_time,
                            limit.as_ref(),
                        );
                        demand.begin(empty.time);
                        empty.bindings.clone_from(&prior.bindings);
                        empty.floors.clone_from(&prior.floors);
                        empty.policy_space = prior.policy_space;
                        empty
                    }
                    None => return Err("Instance input unavailable".into()),
                };
                let mut edits = Vec::new();
                if !demand.projected_only {
                    let viewer = self.reader(peer.actor.principal, instance);
                    let release = Release {
                        plan: &verified,
                        policy: &policy,
                        session: &peer.session,
                    };
                    let states =
                        self.call_states(release, peer.actor, labels, &demand.relations)?;
                    // A changed right to read also changes what the page may hold
                    // of the states that stay as they are.
                    let prior = peer.recipient.policy(sub);
                    let state_deleted = |&(k, id): &commonfabric_core_store::sequencer::RowKey| {
                        k.lineage == plan.header.lineage
                            && demand.relations.contains(&k.relation)
                            && calls::caller(plan, k.relation).is_some()
                            && root.relation(k).is_some_and(|r| r.slot(&id).is_none())
                    };
                    // Nothing names the page's row for a state that is deleted.
                    let stale = prior.is_none_or(|prior| !calls::same_access(prior, &policy))
                        || states.is_some() && changed.iter().any(state_deleted);
                    for &(k, id) in changed {
                        if k.lineage != plan.header.lineage
                            || !demand.relations.contains(&k.relation)
                        {
                            continue;
                        }
                        let source = root.relation(k).ok_or("Missing loaded relation")?;
                        let current = source.slot(&id).and_then(|slot| source.row(slot));
                        if calls::caller(plan, k.relation).is_some() {
                            // The page holds a state under another identifier.
                            if let Some(states) = states.as_ref().filter(|_| !stale)
                                && let Some(row) = current
                                && viewer.visible(plan, k.relation, &row)
                            {
                                let row = confirmed_row(k.relation, row);
                                states.change(&row, &peer.recipient, sub, &mut edits);
                            }
                            continue;
                        }
                        let current = current
                            .filter(|row| viewer.visible(plan, k.relation, row))
                            .map(|row| confirmed_row(k.relation, row))
                            .map(|mut row| {
                                demand.mask_editor(
                                    plan,
                                    &self.installations[&instance].inputs,
                                    &mut row,
                                );
                                row
                            });
                        match (current, peer.recipient.confirmed(sub, &id)) {
                            (Some(row), prior) if prior.is_none_or(|old| old.row != row.row) => {
                                edits.push(client::RowEdit::Put(Box::new(row)));
                            }
                            (None, Some(_)) => edits.push(client::RowEdit::Remove {
                                relation: k.relation,
                                id,
                            }),
                            _ => {}
                        }
                    }
                    if let Some(states) = &states
                        && stale
                    {
                        states.update(root, &viewer, &peer.recipient, sub, &mut edits)?;
                    }
                    let moved = changed.iter().any(|(k, _)| {
                        k.lineage == plan.header.lineage
                            && (demand.relations.contains(&k.relation)
                                || demand.targets.contains(&k.relation)
                                || demand.tab_targets.contains(&k.relation))
                    });
                    // An event can bring a value of the tab and change no row.
                    let named = self.names_removed(peer.actor);
                    let loaded = std::mem::replace(&mut demand.loaded, self.loaded) != self.loaded;
                    let mut moved =
                        moved || named && (loaded || demand.chosen != demand.chosen(plan));
                    // What the person may read can change without a change of a
                    // row. While it stays the same, so do the answers.
                    let tracks =
                        !demand.targets.is_empty() || named && !demand.tab_targets.is_empty();
                    let rights = tracks.then(|| demand::Rights {
                        policy: client::BrowserPolicy {
                            time: 0,
                            ..policy.clone()
                        },
                        grants: labels.grant_revision(),
                        roles: self.publication.role_revision,
                    });
                    let same = rights.as_ref() == demand.rights.as_deref()
                        && !self.roots.has_read_grant(peer.actor);
                    demand.rights = rights.map(Box::new);
                    // A change of rights can hide a target named only in a
                    // stored row. Recheck all sources of references together.
                    moved |= !same || demand.reference_expiry.passed(policy.time as i64);
                    // A call state contains no references and has its own delivery path.
                    let reference_rows = || {
                        let relations = demand.relations.iter().copied();
                        let relations = relations.filter(|&r| calls::caller(plan, r).is_none());
                        world::rows(root, plan, viewer.clone(), relations)
                    };
                    if tracks && !moved {
                        let shown = peer.recipient.policy(sub).ok_or("Missing policy")?;
                        policy.removed.clone_from(&shown.removed);
                        if named && cursor::check_loads() {
                            let rows = reference_rows()?;
                            let knows = self.knows(peer.actor, &peer.session, &policy, labels)?;
                            let support =
                                demand.support(root, plan, viewer.clone(), &knows, &rows)?;
                            let rows = rows.iter().chain(&support);
                            assert_eq!(
                                demand.removed(root, plan, &viewer, knows, rows)?,
                                policy.removed,
                                "The list of removed rows changed with no change of a row"
                            );
                        }
                    } else if tracks {
                        let rows = reference_rows()?;
                        let knows = self.knows(peer.actor, &peer.session, &policy, labels)?;
                        let support = demand.support(root, plan, viewer.clone(), &knows, &rows)?;
                        if named {
                            let rows = rows.iter().chain(&support);
                            policy.removed = demand.removed(root, plan, &viewer, knows, rows)?;
                        }
                        let ids = support.iter().map(|r| r.row.id).collect::<BTreeSet<_>>();
                        for old in peer
                            .recipient
                            .support(sub)
                            .filter(|r| !ids.contains(&r.row.id))
                        {
                            edits.push(client::RowEdit::Remove {
                                relation: old.relation,
                                id: old.row.id,
                            });
                        }
                        for row in support {
                            if peer
                                .recipient
                                .confirmed(sub, &row.row.id)
                                .is_none_or(|old| old.row != row.row)
                            {
                                edits.push(client::RowEdit::PutSupport(Box::new(row)));
                            }
                        }
                    }
                }
                let role_changed = demand.viewer_role != policy.viewer_role
                    || ((plan.reads_membership() || demand.project_children || demand.opens_parts)
                        && demand.role_revision != self.publication.role_revision);
                if demand.targets_read.iter().any(|target| matches!(target, Target::Handle(handle) if changed.iter().any(|(_,id)|id==handle))) {
                    demand.links = Default::default();
                }
                if role_changed {
                    demand.links = Default::default();
                    demand.cache.park();
                }
                if let Some(w) = request {
                    demand.subscription.window = window(&w.window)?;
                    demand.cache.park();
                }
                let mut reset = removed.then_some(Reset::Retire);
                let read = projection::Read {
                    roots: &self.roots,
                    sites: &self.sites,
                    assets: &self.assets,
                    host: self,
                    root,
                    actor: peer.actor,
                    session: &peer.session,
                    labels,
                    policy: &policy,
                    identity: self.identity.as_ref().ok_or("Missing identity")?,
                    revisions: &self.revisions,
                    reshaped: &self.reshaped,
                    store,
                };
                let settles = demand.projected_only
                    && frame
                        .settlements
                        .iter()
                        .any(|s| peer.recipient.pending_subscription(&s.id) == Some(sub));
                let silent = edits.is_empty() && !settles && !returned.contains_key(&sub);
                // The rows beside the views come with a projection, and a
                // delta of the page has to name them.
                let kept = request.is_none()
                    && !unavailable
                    && !role_changed
                    && demand.withdrawn.is_none()
                    && peer.recipient.policy_position(sub) == Some(policy.position)
                    && (silent || demand.released_relations().next().is_none())
                    && read.unchanged(&verified, demand, peer.recipient.views(sub));
                if kept && silent {
                    continue;
                }
                if !demand.remote.is_empty() && !kept {
                    let begun = Instant::now();
                    let projected = if unavailable {
                        Err(projection::UnavailableProjection.into())
                    } else {
                        #[cfg(feature = "measure")]
                        crate::directory::measurement::record(
                            crate::directory::measurement::Observation::QueuedProjection(
                                peer.actor.principal.0,
                            ),
                        );
                        read.project(&verified, demand, worlds)
                    };
                    let (mut current, applied, mounts) = match projected {
                        // The other views of this session stay open. The
                        // browser asks for this one again and is told why.
                        Err(error) if request.is_none() && diagnostics::names_limit(&*error) => {
                            let view = &demand.subscription;
                            let (plan, view) = (Some(view.plan), Some(view.view));
                            report(plan, view, "delivery", "refresh", &*error);
                            frame.settlements.retain(|s| {
                                peer.recipient.pending_subscription(&s.id) != Some(sub)
                            });
                            ends.limited.push(refused::LimitedView {
                                sub_id: sub,
                                request_id: demand.request_id,
                                page: refused::Page::open(demand),
                                took: begun.elapsed(),
                            });
                            continue;
                        }
                        // Withdraw the old values, keeping the demand live so a
                        // restored export can populate the same window again.
                        Err(error)
                            if request.is_none()
                                && (error.is::<projection::UnavailableProjection>()
                                    || (demand.projected_only
                                        && error.is::<roots::WishRefused>())) =>
                        {
                            if demand.projected_only && !removed {
                                reset = Some(Reset::Withdraw);
                            }
                            demand.cache.park();
                            demand.links = Default::default();
                            (demand.empty_views(), Default::default(), None)
                        }
                        Err(error) if request.is_none() && error.is::<roots::WishRefused>() => {
                            reset = Some(Reset::Retire);
                            edits.clear();
                            Default::default()
                        }
                        result => result?,
                    };
                    let held = !demand.holds.is_empty();
                    if held {
                        previous_holds.push((sub, demand.holds.clone()));
                    }
                    let inputs = demand.holds.deliver(
                        &read,
                        &verified,
                        &mut current,
                        reset.is_some() || unavailable,
                        Some((&peer.recipient, sub)),
                        worlds,
                    )?;
                    mounts::Places::deliver(mounts, &mut policy);
                    let previous = demand.applied.values().copied().collect::<BTreeSet<_>>();
                    new_children.extend(
                        applied
                            .values()
                            .filter(|hash| {
                                !previous.contains(hash) && !demand.children.contains(hash)
                            })
                            .copied(),
                    );
                    let mut rows = if unavailable {
                        vec![]
                    } else {
                        demand.prediction_rows(
                            Release {
                                plan: &verified,
                                policy: &policy,
                                session: &peer.session,
                            },
                            root,
                            &self.viewer(peer.actor, instance, columns::Source::Store(store)),
                            labels,
                            &current,
                        )?
                    };
                    rows.extend(inputs);
                    if !unavailable {
                        self.bind_slots(&mut policy, demand, &applied, &rows)?;
                    }
                    applied_updates.push((sub, applied));
                    if held || !demand.prediction.is_empty() || !demand.projected_editors.is_empty()
                    {
                        let mut removed = peer
                            .recipient
                            .confirmed_rows(sub)
                            .filter(|entry| !demand.relations.contains(&entry.relation))
                            .map(|entry| (entry.row.id, entry.relation))
                            .collect::<BTreeMap<_, _>>();
                        for row in rows {
                            removed.remove(&row.row.id);
                            if peer
                                .recipient
                                .confirmed(sub, &row.row.id)
                                .is_none_or(|old| old.row != row.row)
                            {
                                edits.push(client::RowEdit::Put(Box::new(row)));
                            }
                        }
                        edits.extend(
                            removed
                                .into_iter()
                                .map(|(id, relation)| client::RowEdit::Remove { relation, id }),
                        );
                    }
                    presence_dirty |= !demand.projected_editors.is_empty() && !edits.is_empty();
                    let changes = views::diff(
                        peer.recipient.views(sub).ok_or("Missing previous output")?,
                        &current,
                    );
                    if !changes.is_empty() {
                        presence_dirty |= changes.values().flatten().any(|edit| {
                            matches!(edit, views::Edit::Place { .. } | views::Edit::Remove(_))
                        });
                        projections.insert(sub, changes);
                    }
                } else if !unavailable {
                    self.bind_slots(&mut policy, demand, &demand.applied, &[])?;
                }
                let bindings_changed = peer
                    .recipient
                    .policy(sub)
                    .is_some_and(|prior| prior.bindings != policy.bindings);
                let policy_changed = role_changed
                    || bindings_changed
                    || peer.recipient.policy(sub).is_none_or(|prior| {
                        prior.mounts != policy.mounts
                            || prior.undrawn != policy.undrawn
                            || prior.removed != policy.removed
                    })
                    || peer.recipient.policy_position(sub) != Some(policy.position);
                presence_dirty |= policy_changed;
                // A browser without a result replays the handler.
                let mut session = returned.remove(&sub).unwrap_or_default();
                if unavailable {
                    session.clear();
                } else {
                    let release = Release {
                        plan: &verified,
                        policy: &policy,
                        session: &peer.session,
                    };
                    session.retain(|result| release.may_hold(result).is_ok());
                }
                if request.is_none()
                    && !matches!(reset, Some(Reset::Retire))
                    && reset.is_some() == demand.withdrawn.is_some()
                    && !policy_changed
                    && edits.is_empty()
                    && session.is_empty()
                    && !projections.contains_key(&sub)
                    && !settles
                    && demand.applied == policy.members
                {
                    continue;
                }
                let updates = edits
                    .iter()
                    .filter_map(|edit| match edit {
                        client::RowEdit::Put(row) | client::RowEdit::PutSupport(row) => {
                            Some(row.as_ref().clone())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                classes.extend(table(labels, &policy, &updates)?);
                self.roots
                    .check_local(peer.actor, labels, classes.keys().copied())?;
                let pos = head;
                reader = take_reader(&mut policy).or(reader);
                if let Some(reset) = reset {
                    resets.push((frame.deltas.len(), reset));
                }
                frame.deltas.push(client::ConfirmedDelta {
                    session,
                    window: request.map(|w| window(&w.window)).transpose()?,
                    subscription: sub,
                    request_id: request.map(|w| w.request_id),
                    space_position: pos.space_position,
                    user_position: Some(
                        *pos.partition_positions.get(&policy.partition).unwrap_or(&0),
                    ),
                    policy: Some(policy.clone()),
                    edits,
                });
                states.push((sub, verified, policy));
            }
            if frame.deltas.is_empty() && frame.settlements.is_empty() {
                return Ok(FrameDelivery::default());
            }
            active = None;
            frame.plans = self.assets.delivery(new_children, &[])?;
            let releases = states
                .iter()
                .map(|(sub, plan, policy)| {
                    (
                        *sub,
                        Release {
                            plan,
                            session: &peer.session,
                            policy,
                        },
                    )
                })
                .collect();
            let classes = classes.into_iter().collect::<Vec<_>>();
            let delivery = with_release_reader(reader.clone(), || {
                CheckedFrame::check_views(&frame, &classes, &peer.recipient, &releases, projections)
            })
            .map_err(|error| Failure::new("check_views", error))?;
            let bytes = {
                let expose =
                    Self::delivery_labels(&self.roots, &self.assets, peer, reader.clone())?;
                // A slow browser can still hold rows absent from the last checked
                // image. Prepare its empty windows while the release is available.
                for (index, action) in resets {
                    let delta = &frame.deltas[index];
                    let demand = &peer.demand[&delta.subscription];
                    let release = &releases[&delta.subscription];
                    let first = client::First {
                        policy: release.policy.clone(),
                        session: peer.session.clone(),
                        subscription: demand.subscription.clone(),
                        request_id: demand.request_id,
                        sequence: 1,
                        space_position: delta.space_position,
                        user_position: delta.user_position,
                        rows: vec![],
                        plans: vec![],
                    };
                    let bindings = table(labels, release.policy, &[])?
                        .into_iter()
                        .collect::<Vec<_>>();
                    let empty = demand.empty_views();
                    let mut checked_first = checked(with_release_reader(reader.clone(), || {
                        release.first_views(&first, &[], &bindings, None, empty)
                    }))?;
                    let reset = encode_first(
                        view_encoding(&self.roots, peer),
                        &mut checked_first,
                        &expose,
                    )?;
                    match action {
                        Reset::Retire => ends.replaced.push(reset),
                        Reset::Withdraw => {
                            withdrawn.insert(delta.subscription, Box::new(reset));
                        }
                    }
                }
                view_encoding(&self.roots, peer)
                    .frame(&delivery, &expose)
                    .ok_or("Invalid frame encoding")?
            };
            let ServerMessage::Frame(reply) = ServerMessage::decode(&bytes)? else {
                return Err("Expected frame".into());
            };
            peer.recipient = delivery.into_recipient();
            for (sub, _, policy) in &states {
                let demand = peer.demand.get_mut(sub).expect("active demand");
                demand.withdrawn = withdrawn.remove(sub);
                demand.viewer_role = policy.viewer_role;
                demand.role_revision = self.publication.role_revision;
            }
            peer.presence_dirty |= presence_dirty;
            for (sub, applied) in applied_updates {
                let demand = peer.demand.get_mut(&sub).expect("active demand");
                demand.members_changed |= demand.applied != applied;
                demand.applied = applied;
            }
            Ok(FrameDelivery {
                dictionaries: reply.dictionaries,
                deltas: reply.deltas,
            })
        });
        if let Err(error) = &result {
            for (&sub, demand) in &peer.demand {
                if active.map_or_else(
                    || states.is_empty() || states.iter().any(|(id, _, _)| *id == sub),
                    |id| id == sub,
                ) {
                    report(
                        Some(demand.subscription.plan),
                        Some(demand.subscription.view),
                        "delivery",
                        "refresh",
                        &**error,
                    );
                }
            }
        }
        if result.is_err() {
            // The recipient still has all rows from the previous frame.
            for (sub, holds) in previous_holds {
                peer.demand.get_mut(&sub).expect("active demand").holds = holds;
            }
            // The browser may not have what was computed.
            for demand in peer.demand.values_mut() {
                demand.read = None;
            }
        }
        if result.is_err()
            && let Some((id, window)) = previous
            && let Some(demand) = peer.demand.get_mut(&id)
        {
            demand.subscription.window = window;
            demand.cache.park();
        }
        result
    }

    fn register_demand(
        &self,
        worlds: &mut Worlds,
        actor: ActingSession,
        sub: u32,
        demand: &Demand,
    ) {
        let key = (actor.id, sub);
        if demand.withdrawn.is_some() {
            worlds.set_subscription(key, None);
        } else if !worlds.active.contains_key(&key)
            && let Some(asset) = self.assets.root(demand.subscription.plan)
            && let Ok(instance) = demand.subscription.instance.as_slice().try_into()
        {
            let lineage = asset.installed.verified().header.lineage;
            worlds.set_subscription(key, Some((lineage, instance, actor.principal.0)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_peer(
        &mut self,
        peer: Peer,
        seq: &Sequencer,
        labels: &mut LabelStore,
        worlds: &mut Worlds,
        deliveries: &mut BatchDelivery,
        ends: Ends,
        result: HostResult<FrameDelivery>,
    ) -> HostResult<FrameDelivery> {
        if result.is_ok() {
            // Withdrawing a reader can free its entire projection.
            for (&sub, demand) in &peer.demand {
                self.register_demand(worlds, peer.actor, sub, demand);
            }
            let mut handles = self.publication.dependencies.lock().expect("handle table");
            for (&sub, demand) in &peer.demand {
                if !demand.missing_requests.is_empty() {
                    self.pending_requests
                        .entry(peer.actor.id)
                        .or_default()
                        .insert(sub);
                }
                handles.replace(
                    engine::Owner::Subscription(peer.actor.id, sub),
                    demand.targets_read.clone(),
                );
            }
        }
        let actor = peer.actor;
        let id = actor.id;
        self.peers.insert(id, peer);
        if result.is_ok() {
            let replaced = ends.replaced.iter().map(|first| first.sub_id);
            for sub in replaced.chain(ends.limited.iter().map(|view| view.sub_id)) {
                self.unsubscribe(
                    CoreRead {
                        sequencer: seq,
                        labels,
                        worlds,
                    },
                    actor,
                    sub,
                );
            }
            let refusals = ends.replaced.into_iter().map(|first| (id, first));
            deliveries.refusals.extend(refusals);
            let now = Instant::now();
            for view in ends.limited {
                let reopen = self.reopen_limited(id, view, now);
                deliveries.reopens.push(reopen);
            }
        }
        result
    }
}

impl Bindings for BrowserBindings {
    fn unsettled(&self, session: SessionId) -> Option<Outcome> {
        let space = (*self.unread.lock().unwrap())?;
        let links = self.directory_links.get(&session);
        Some(match links.and_then(|links| links.returns_in_ms(space)) {
            Some(retry_after_ms) => Outcome::Busy { retry_after_ms },
            None => crate::queue::rejected(ReasonClass::Unavailable),
        })
    }

    fn restore_subscriptions(&self, worlds: &mut Worlds) {
        for peer in self.peers.values() {
            for (&sub, demand) in &peer.demand {
                self.register_demand(worlds, peer.actor, sub, demand);
            }
        }
    }

    fn resync_withdrawn(
        &mut self,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> Option<FirstMessage> {
        let demand = self
            .peers
            .get_mut(&actor.id)
            .filter(|peer| peer.actor == actor && self.roots.can_read(actor))?
            .demand
            .get_mut(&request.sub_id)?;
        let mut first = demand.withdrawn.as_deref()?.clone();
        first.request_id = request.request_id;
        demand.request_id = request.request_id;
        Some(first)
    }

    fn replace_assets(&mut self, assets: Arc<PlanAssets>) {
        let mut handles = self.publication.dependencies.lock().expect("handle table");
        for id in std::mem::take(&mut self.publication.instances).into_keys() {
            handles.replace(engine::Owner::Instance(id), Default::default());
        }
        self.peers.retain(|&id, peer| {
            peer.demand.retain(|&sub, demand| {
                if assets.root(demand.subscription.plan).is_some() {
                    return true;
                }
                handles.replace(engine::Owner::Subscription(id, sub), Default::default());
                peer.recipient.unsubscribe(sub);
                peer.presence_dirty = true;
                false
            });
            !peer.demand.is_empty()
        });
        self.sites.retain(|lineage, _| {
            self.assets.roots().any(|(hash, asset)| {
                asset.installed.verified().header.lineage == *lineage
                    && assets.root(*hash).is_some()
            })
        });
        *self.admission.write().expect("admission assets") = assets.clone();
        self.assets = assets;
    }

    fn current_event(&self, event: &AdmittedRequest, hash: PlanHash) -> bool {
        self.assets.installed_plan(hash).is_some_and(|asset| {
            let lineage = asset.installed.verified().header.lineage;
            self.installations
                .get(&event.target.instance)
                .is_some_and(|s| s.lineage == lineage)
        })
    }

    fn designate(
        &mut self,
        store: &mut Store,
        labels: &LabelStore,
        image: &mut MemoryImage,
        actor: ActingSession,
        event: &[u8],
        instance: Option<&[u8]>,
    ) -> HostResult<bool> {
        let target = if let Some(bytes) = instance {
            if bytes.is_empty() {
                return Ok(false);
            }
            let Ok(row) = self.resolve_root(store, bytes) else {
                return Ok(false);
            };
            Some(row.id)
        } else {
            None
        };
        if !commonfabric_core_exec::roles::designate_root(store, actor.principal, event, target)? {
            return Ok(false);
        }
        self.publish_roots(store, labels, image, None)?;
        Ok(true)
    }

    fn source_changed(&mut self, read: CoreRead, id: SessionId) -> HostResult<BatchDelivery> {
        let mut delivery = BatchDelivery::default();
        let returns = |peer: &Peer| !peer.returned.is_empty();
        let returns = self.peers.get(&id).is_some_and(returns);
        if let Some(peer) = self.peers.get_mut(&id) {
            for demand in peer.demand.values_mut() {
                demand.links = Default::default();
                if !demand.missing_requests.is_empty() {
                    // Whether a request was sent is no row that the cache follows.
                    demand.cache.park();
                }
            }
        }
        let delivery_time = policy_time(read.sequencer)?;
        let depends = self.peers.get(&id).is_some_and(|peer| {
            peer.demand.values().any(|d| {
                self.assets.root(d.subscription.plan).is_some_and(|asset| {
                    let plan = asset.installed.verified();
                    d.projected_only
                        || plan.reads_membership()
                        || d.subscription
                            .instance
                            .as_slice()
                            .try_into()
                            .is_ok_and(|instance| self.has_instances(instance))
                        || !plan.interface.module_policies.is_empty()
                        || plan.inputs.values().any(|input| input.wish.is_some())
                }) || !d.targets_read.is_empty()
                    || !d.children.is_empty()
                    || !d.applied.is_empty()
                    || !d.missing_requests.is_empty()
                    || d.next_expiry().passed(delivery_time.div_euclid(1000))
            })
        });
        if !returns && !depends {
            return Ok(delivery);
        }
        match self.refresh(
            id,
            read.sequencer,
            read.labels,
            delivery_time,
            None,
            vec![],
            &[],
            read.worlds,
            &mut delivery,
        ) {
            Ok(frame) => {
                if !frame.deltas.is_empty() {
                    delivery.frames.insert(id, frame);
                }
            }
            Err(_) => delivery.disconnect.push(id),
        }
        Ok(delivery)
    }
    fn preinstall(&mut self, store: &Store) -> HostResult<()> {
        self.preflight(store)
    }

    fn load(&mut self, store: &Store) -> HostResult<Option<MemoryImage>> {
        self.publication.roles =
            commonfabric_core_exec::space_instance::PublishedRoles::load(store.members())
                .ok_or("Unavailable role snapshot")?;
        let labels = LabelStore::open(store)?;
        self.publication.position = labels.position();
        let mut image = match self.directory_image.take() {
            Some(image)
                if image.sequenced().positions() == &store.read(|s| s.image_positions())? =>
            {
                image
            }
            _ => {
                self.publication.dependencies = Default::default();
                self.publication.instances.clear();
                world::load(store)?
            }
        };
        self.loaded = image.sequenced().positions().batch;
        self.publish_roots(store, &labels, &mut image, None)?;
        Ok(Some(image))
    }

    fn prepare_view(
        &mut self,
        image: &mut MemoryImage,
        store: &mut Store,
        labels: &LabelStore,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<()> {
        if !self.roots.can_read(actor) {
            return Err("Space read refused".into());
        }
        let row = self.resolve_root(store, &request.instance)?;
        let hash = row.plan;
        let verified = self
            .assets
            .root(hash)
            .ok_or("Unknown instance")?
            .installed
            .verified();
        let plan = verified.executable();
        let policy = self.policy(
            *row.id.as_bytes(),
            plan,
            labels,
            actor,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis()
                .try_into()?,
            self.roots.limit(actor).as_ref(),
        )?;
        let demand = Demand::new(
            &self.assets,
            plan,
            subscription(request, row)?,
            &policy,
            self.installations[&policy.instance]
                .selection
                .directory
                .is_some(),
            self.roots.sessions.get(&actor.id).is_some_and(|s| s.parts),
        )?;
        self.promote_instances(image, store, policy.instance)?;
        self.promote_neighbors(image, store, &demand)?;
        let queries = demand.mounted.iter().map(|v| plan.views[v].query).collect();
        text::install(store, &self.assets, &mut self.sites, Some((hash, &queries)))?;
        if !plan.interface.text_contracts.is_empty()
            || demand.project_children && !demand.member_interfaces.is_empty()
        {
            for (_, asset) in self.assets.installed_plans() {
                let provider = asset.installed.verified();
                if provider.interface.provides.keys().any(|id| {
                    demand.project_children && demand.member_interfaces.contains(id)
                        || !provider.interface.text_exports.is_empty()
                            && plan.interface.text_contracts.contains_key(id)
                }) {
                    let inputs = self
                        .installations
                        .values()
                        .filter(|s| s.lineage == provider.header.lineage)
                        .flat_map(|s| s.inputs.values());
                    let mut relations = calls::read_by_views(&provider);
                    relations.extend(inputs.map(|f| f.relation));
                    let dependencies = &self.publication.dependencies;
                    world::promote(dependencies, image, store, &provider, relations)?;
                }
            }
        }
        world::promote(
            &self.publication.dependencies,
            image,
            store,
            plan,
            policy.inputs.values().map(|f| f.relation).collect(),
        )
    }

    fn commit_columns(&mut self, report: &BatchReport) {
        self.columns
            .release(&self.sessions, &self.directory_links, report);
        self.sessions.removed(self.roots.space, report);
    }

    fn prepare_events(
        &mut self,
        image: &mut MemoryImage,
        store: &Store,
        worlds: &Worlds,
        events: &[AdmittedRequest],
    ) -> HostResult<()> {
        self.columns.clear();
        self.routes.clear();
        self.event_row = None;
        let mut pending = Vec::new();
        let mut visited = BTreeSet::new();
        for event in events {
            let hash = PlanHash(event.queued().plan_hash);
            if !self.current_event(event, hash) {
                continue;
            }
            let verified = self
                .assets
                .installed_plan(hash)
                .ok_or("Unknown instance")?
                .installed
                .verified();
            let plan = verified.executable();
            let handler = if let Some(rule) = event.rule {
                let rule = &plan.rules[&rule];
                world::promote(
                    &self.publication.dependencies,
                    image,
                    store,
                    plan,
                    demand::collections(plan, plan.queries[&rule.query].inputs.iter().cloned()),
                )?;
                rule.handler
            } else if event.message.handler == EDIT {
                // An editor can write to an instance that no subscription on
                // this writer has loaded.
                let state = &self.installations[&event.target.instance];
                let inputs = state.inputs.values().map(|field| field.relation);
                let loaded = &self.publication.dependencies;
                world::promote(loaded, image, store, plan, inputs.collect())?;
                self.promote_instances(image, store, event.target.instance)?;
                continue;
            } else if is_refresh(&event.message) {
                continue;
            } else {
                let handler = HandlerId(event.target.handler);
                if verified.session_handler(handler).is_none() {
                    continue;
                }
                handler
            };
            pending.push((event.target.instance, hash, handler));
        }
        while let Some((instance, hash, handler)) = pending.pop() {
            let verified = self.assets.entries[&hash].installed.verified();
            let plan = verified.executable();
            if !visited.insert((instance, hash, handler)) {
                continue;
            }
            let Some(state) = self
                .installations
                .get(&instance)
                .filter(|s| s.lineage == plan.header.lineage)
            else {
                continue;
            };
            self.promote_instances(image, store, instance)?;
            let mut required = state
                .inputs
                .values()
                .map(|binding| binding.relation)
                .collect::<BTreeSet<_>>();
            let effects = &plan.handlers[&handler].effects;
            required.extend(&effects.reads.relations);
            required.extend(
                effects
                    .reads
                    .fields
                    .iter()
                    .chain(&effects.writes)
                    .map(|f| f.relation),
            );
            required.extend(&effects.creates);
            required.extend(&effects.removes);
            for q in &effects.reads.queries {
                required.extend(demand::collections(
                    plan,
                    plan.queries[q].inputs.iter().cloned(),
                ));
            }
            for target in &effects.sends {
                dispatch::prepare(
                    store,
                    state,
                    &self.assets,
                    &verified,
                    target,
                    &mut self.routes,
                    &mut pending,
                )?;
            }
            // Only a single direct event sees exactly the durable prefix.
            // A predecessor or a send could change the row before its use.
            if let [event] = events
                && event.rule.is_none()
                && event.target.instance == instance
                && event.target.handler == handler.0
                && let Some(directory) = &state.selection.directory
                && directory.unbound_fields()
                && !self.roots.has_read_grant(event.session)
                && let Some((relation, id)) =
                    cursor::event_row(plan, handler, &event.message, directory.lock.as_deref())
                && !directory.borrowed.contains_key(&relation)
                && !state.inputs.values().any(|f| f.relation == relation)
                && let Some(row) =
                    worlds.window_row(image.sequenced(), hash, instance, (key(plan, relation), id))
                && self
                    .reader(event.session.principal, instance)
                    .visible(plan, relation, row)
            {
                self.event_row = Some((key(plan, relation), row.clone()));
                required.remove(&relation);
            }
            world::promote(&self.publication.dependencies, image, store, plan, required)?;
        }
        Ok(())
    }

    fn rejection(
        &self,
        image: &mut MemoryImage,
        read: CoreRead,
        request: &AdmittedRequest,
    ) -> HostResult<Option<Reason>> {
        let message = &request.message;
        // Provisional references can only be resolved against the accepted prefix.
        if request.rule.is_some()
            || message.handler == EDIT
            || is_refresh(message)
            || !message.dependencies.is_empty()
        {
            return Ok(None);
        }
        let hash = PlanHash(request.queued().plan_hash);
        if !self.current_event(request, hash) {
            return Ok(None);
        }
        let verified = self.assets.entries[&hash].installed.verified();
        let plan = verified.executable();
        let Some(handler) = verified.session_handler(HandlerId(request.target.handler)) else {
            return Ok(Some(Reason::not_found()));
        };
        let invalid = Some(Reason::invalid());
        let event = if let Some(event) = commonfabric_core_abi::event_arguments(
            &message.arguments,
            &read.labels.dictionary().public(),
        )
        .filter(crate::resolve::valid_principals)
        {
            event
        } else {
            let mut labels = commonfabric_core_kernel::LabelDictionary::new();
            let actor = request.session.principal;
            let supplied = labels.intern(client::supplied_label(subject(actor)))?;
            let Some(mut event) =
                commonfabric_core_abi::Core::pending_arguments(&message.arguments, &supplied)
                    .filter(crate::resolve::valid_principals)
            else {
                return Ok(invalid);
            };
            // Pending arguments also permit external instance addresses. Only
            // directory resolution can turn those into authenticated handles.
            fn external(d: &commonfabric_core_exec::Datum) -> bool {
                matches!(
                    &*d.value,
                    Value::Reference(commonfabric_core_exec::Reference::ExternalInstance(_))
                ) || d.children().any(external)
            }
            if external(&event)
                || crate::directory::files::admit(
                    &mut event,
                    (
                        actor,
                        client::supplied_label(subject(actor)).integrity.first(),
                    ),
                    Some(read.store()),
                    &mut labels,
                )
                .is_none()
            {
                return Ok(invalid);
            }
            read.worlds
                .uploads
                .insert(request.ingress(), (event.clone(), labels));
            event
        };
        let Some(relations) = client::event_relations(plan, handler.argument_row_type, &event)
        else {
            return Ok(invalid);
        };
        if relations.is_empty() && message.owning_row.is_none() {
            return Ok(None);
        }
        world::promote(
            &self.publication.dependencies,
            image,
            read.sequencer.store(),
            plan,
            relations
                .into_iter()
                .filter(|r| {
                    self.event_row
                        .as_ref()
                        .is_none_or(|(k, _)| k.relation != *r)
                })
                .collect(),
        )?;
        let actor = request.session;
        let policy = self.policy(
            request.target.instance,
            plan,
            read.labels,
            actor,
            request.admitted_at_ms(),
            None,
        )?;
        let mut scratch = self.event_row.as_ref().map(|_| Worlds::default());
        let mut guard = scratch.as_mut().unwrap_or(read.worlds).project(
            &verified,
            self.viewer(
                actor,
                policy.instance,
                columns::Source::Store(read.sequencer.store()),
            ),
            &policy,
            read.labels,
            image.sequenced(),
            None,
        )?;
        if let Some((k, row)) = &self.event_row {
            guard.event_row(&policy, read.labels, k.relation, row)?;
        }
        let projection = &mut *guard;
        let labels = &mut projection.dictionary;
        let (session, _) = checked(policy.session(&self.browser(actor), 0, labels))?;
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        // An argument can name a row of a list that the event states.
        let public = labels.public();
        let lists = commonfabric_core_abi::Core::tab_values(
            &message.session_values,
            &public,
            &Default::default(),
        )
        .map(|values| values.lists)
        .unwrap_or_default();
        let mut stated = std::borrow::Cow::Borrowed(&projection.world);
        if !lists.is_empty() {
            client::tab_lists::state_lists(stated.to_mut(), &lists, &session, &public);
        }
        let evaluator = Evaluator::new(
            &verified,
            &stated,
            &session,
            self.identity.as_ref().ok_or("Missing mint")?,
            &bindings,
            &authority,
        );
        if !evaluator.may_name(&event, labels)
            || message
                .owning_row
                .as_ref()
                .is_some_and(|id| !evaluator.may_name_owner(id, labels))
        {
            return Ok(Some(Reason::not_found()));
        }
        Ok(None)
    }

    fn make_room_elsewhere(&self, id: SessionId, sub: u32) -> bool {
        self.directory_links
            .get(&id)
            .is_none_or(|links| links.make_room_elsewhere(sub))
    }

    fn refused_views(&self, id: SessionId) -> Vec<u32> {
        self.refused_views(id)
    }

    fn forget_refused(&mut self, id: SessionId, sub: u32) {
        self.forget_refused(id, sub);
    }

    fn wait_left(
        &self,
        id: SessionId,
        request: &SubscribeMessage,
        now: Instant,
    ) -> Option<Duration> {
        self.waits.left(id, &refused::Page::requested(request), now)
    }

    fn begin_wait(
        &mut self,
        id: SessionId,
        request: &SubscribeMessage,
        now: Instant,
        took: Duration,
    ) {
        self.waits
            .begin(id, refused::Page::requested(request), now, took);
    }

    fn end_waits(&mut self, id: SessionId) {
        self.waits.end_session(id);
    }

    fn stage_release(
        &mut self,
        resources: &mut SpaceResources,
        image: &mut MemoryImage,
        report: &BatchReport,
    ) -> HostResult<()> {
        let instances = self.refresh_references(
            resources.sequencer.store(),
            resources.labels,
            resources.worlds,
            report,
        )?;
        self.register_roles(
            resources.sequencer,
            resources.labels,
            &instances,
            report.durable.batch,
        )?;
        let store = resources.sequencer.store();
        self.advance_root(image.sequenced(), report.durable.batch, &report.changed);
        self.publication.changed(image.sequenced(), &report.changed);
        self.publication.reconcile_instances(store)?;
        self.publication.position = resources.labels.position();
        self.revisions.commit(report.durable.batch, &report.changed);
        for &key in &report.reshaped {
            self.reshaped.insert(key, report.durable.batch);
        }
        self.publish_roots(store, resources.labels, image, Some(&report.changed))?;
        self.publish(image.sequenced());
        Ok(())
    }

    fn publish(&mut self, root: &image::Root) {
        self.root = Some(root.clone());
        self.publication.publish(&self.roots, root);
    }

    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.initialize(store)?;
        self.install_indexes(store)
    }
    fn install_indexes(&mut self, store: &mut Store) -> HostResult<()> {
        text::install(store, &self.assets, &mut self.sites, None)
    }
    fn text_sites(&self) -> text::Sites {
        self.sites.clone()
    }
    /// The engine reads who has a role after each commit, so an event that can change
    /// it is the last of its batch.
    fn batch_end(&self) -> BatchEnd {
        let admission = self.admission.clone();
        let role_fields = self.role_fields.clone();
        let targets = self.installations.iter();
        let targets: BTreeMap<_, _> = targets.map(|(&id, state)| (id, state.lineage)).collect();
        Box::new(move |message| {
            let (Ok(fields), Ok(assets)) = (role_fields.read(), admission.read()) else {
                return true;
            };
            if fields.is_empty() {
                return false;
            }
            let Some((instance, &lineage)) = targets.get_key_value(message.instance.as_slice())
            else {
                return true;
            };
            let mut plans = assets.installed_plans().map(|(_, asset)| &asset.installed);
            let Some(plan) = plans.find(|plan| plan.verified().header.lineage == lineage) else {
                return true;
            };
            crate::directory::application::inputs::may_change_a_role(
                plan.verified().executable(),
                HandlerId(message.handler),
                |place| fields.contains(&(*instance, place)),
            )
        })
    }

    fn event_preparer(&self) -> EventPreparer {
        let admission = self.admission.clone();
        let targets = self
            .installations
            .iter()
            .map(|(&instance, state)| (instance, state.lineage))
            .collect::<BTreeMap<_, _>>();
        let supplied = self.supplied.clone();
        let roles = self.roots.roles.clone();
        Box::new(move |actor, message| {
            let &lineage = targets
                .get(message.instance.as_slice())
                .ok_or(ReasonClass::NotFound)?;
            let assets = admission.read().map_err(|_| ReasonClass::Unavailable)?;
            let (&hash, asset) = assets
                .installed_plans()
                .find(|(_, asset)| asset.installed.verified().header.lineage == lineage)
                .ok_or(ReasonClass::NotFound)?;
            let verified = asset.installed.verified();
            let required = if is_refresh(message) {
                Role::Reader
            } else {
                Role::Writer
            };
            let person = role(actor.principal, &roles);
            if person.is_none_or(|r| r < required) {
                let plan = verified.executable();
                return Err(missing_role(person, required, plan, message.handler));
            }
            let mut plan_hash = message.plan.ok_or(ReasonClass::Invalid)?;
            let supplier = supplied
                .read()
                .map_err(|_| ReasonClass::Unavailable)?
                .get(&actor.principal)
                .copied();
            if assets.root(hash).is_none() && (supplier.is_none() || is_refresh(message)) {
                return Err(ReasonClass::NotFound);
            }
            if is_refresh(message) {
                if message.evidence.is_some()
                    || message.owning_row.is_some()
                    || !message.dependencies.is_empty()
                    || message.session_values.len() > commonfabric_core_protocol::MAX_SESSION_VALUES
                    || message.session_values.is_empty()
                {
                    return Err(ReasonClass::Invalid);
                }
                return Ok(EventInput {
                    plan_hash,
                    arguments: vec![],
                    fuel: NonZeroU64::MIN,
                });
            }
            if message.handler == EDIT {
                if message.evidence.is_some()
                    || message.owning_row.is_some()
                    || !message.dependencies.is_empty()
                    || !message.session_values.is_empty()
                {
                    return Err(ReasonClass::Invalid);
                }
                let edit = Submission::decode(&message.arguments).ok_or(ReasonClass::Invalid)?;
                if let Some(at) = edit.editor.at.filter(|at| !at.path.is_empty()) {
                    if at.plan != plan_hash || at.instance != message.instance.as_slice() {
                        return Err(ReasonClass::Invalid);
                    }
                    // The log replays the containing page. The submission
                    // retains the child hash to check at the end of its path.
                    plan_hash = hash.0;
                }
            } else if plan_hash == hash.0 {
                verified
                    .session_handler(HandlerId(message.handler))
                    .ok_or(ReasonClass::NotFound)?;
                if verified
                    .interface
                    .owner_handlers
                    .contains(&HandlerId(message.handler))
                    && person != Some(Role::Owner)
                {
                    return Err(ReasonClass::missing_role(person, Role::Owner));
                }
            }
            // Editor operations carry a separate submission, without an
            // event argument row. Ordinary inputs share the supplier class.
            let label = if message.handler == EDIT {
                0
            } else {
                supplier.ok_or(ReasonClass::NotFound)?
            };
            let mut arguments = vec![LoggedArgument {
                value: message.arguments.clone(),
                label,
            }];
            if !message.session_values.is_empty() {
                arguments.push(LoggedArgument {
                    value: message.session_values.clone(),
                    label,
                });
            }
            Ok(EventInput {
                plan_hash,
                arguments,
                fuel: NonZeroU64::new(1_000_000).unwrap(),
            })
        })
    }
    fn subscribe_with_image(
        &mut self,
        image: &mut MemoryImage,
        mut read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        let sub = (actor.id, request.sub_id);
        let previous = read.worlds.active.get(&sub).copied();
        self.refused.remove(&sub);
        let first = diagnostics::report_withheld(|| self.first(image, &mut read, actor, &request));
        Ok(match first {
            Ok(reply) => {
                let page = refused::Page::requested(&request);
                self.waits.end(actor.id, page);
                ViewReply::Delivery(reply)
            }
            Err(error) => {
                read.worlds.set_subscription(sub, previous);
                if self
                    .peers
                    .get(&actor.id)
                    .is_some_and(|peer| peer.demand.is_empty())
                {
                    self.peers.remove(&actor.id);
                }
                // The client asks again for a page that shows nothing before a
                // space has opened again, or while one is in use (CLIENT-25). A
                // wish does not read through the links.
                let waits = match error.downcast_ref::<roots::WishRefused>() {
                    Some(wish) => wish.waits,
                    None => {
                        (self.directory_links.get(&actor.id)).and_then(|links| links.opens_in_ms())
                    }
                };
                if let Some(retry_after_ms) = waits {
                    return Ok(ViewReply::Refusal(Refusal::Busy { retry_after_ms }));
                }
                diagnostics::subscription(&request, "subscribe", &*error);
                if diagnostics::names_limit(&*error) {
                    // An earlier request can have opened the same subscription.
                    let open = CoreRead {
                        sequencer: read.sequencer,
                        labels: &mut *read.labels,
                        worlds: &mut *read.worlds,
                    };
                    self.unsubscribe(open, actor, request.sub_id);
                    if let Err(error) = self.keep_refused(image, &read, actor, &request) {
                        diagnostics::subscription(&request, "keep", &*error);
                    }
                }
                ViewReply::Refusal(diagnostics::refusal(&*error))
            }
        })
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        let Ok(value) = window(&request.window) else {
            return Ok(ViewReply::Refusal(Refusal::Refused));
        };
        let Ok(delivery_time) = policy_time(read.sequencer) else {
            return Ok(ViewReply::Refusal(Refusal::Refused));
        };
        let delivery = match self.refresh(
            actor.id,
            read.sequencer,
            read.labels,
            delivery_time,
            Some(&request),
            vec![],
            &[],
            read.worlds,
            &mut BatchDelivery::default(),
        ) {
            Ok(delivery) => delivery,
            Err(error) => return Ok(ViewReply::Refusal(diagnostics::refusal(&*error))),
        };
        let demand = self
            .peers
            .get_mut(&actor.id)
            .unwrap()
            .demand
            .get_mut(&request.sub_id)
            .unwrap();
        demand.subscription.window = value;
        demand.request_id = request.request_id;
        Ok(ViewReply::Delivery(delivery))
    }
    fn unsubscribe(&mut self, read: CoreRead, actor: ActingSession, sub: u32) {
        self.refused.remove(&(actor.id, sub));
        read.worlds.set_subscription((actor.id, sub), None);
        self.publication
            .dependencies
            .lock()
            .expect("handle table")
            .replace(
                engine::Owner::Subscription(actor.id, sub),
                Default::default(),
            );
        if let Some(peer) = self.peers.get_mut(&actor.id) {
            peer.presence_dirty |= peer.demand.remove(&sub).is_some();
            peer.recipient.unsubscribe(sub);
            if peer.demand.is_empty() {
                self.peers.remove(&actor.id);
            }
        }
    }
    fn invoke(
        &mut self,
        verified: commonfabric_core_exec::VerifiedPlan<'_>,
        request: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &mut LabelStore,
        worlds: &mut Worlds,
    ) -> binding::Result<EventOverlay> {
        let hash = verified.hash();
        let scoped = !verified.interface.field_scopes.is_empty();
        *self.unread.lock().unwrap() = None;
        let mut decided = None;
        let result = loop {
            let result = self.evaluate(
                &verified,
                request,
                overlay,
                labels,
                worlds,
                decided.as_ref(),
            );
            match result.map_err(|error| error.downcast::<dispatch::Decided>()) {
                Err(Ok(more)) => {
                    // The handlers run again and can write other values.
                    self.session_named.remove(&request.ingress());
                    decided = Some(more.0);
                }
                Err(Err(error)) => break Err(error),
                Ok(result) => break Ok(result),
            }
        };
        let result = result.map_err(|error| {
            let error = match error.downcast::<dispatch::NewClasses>() {
                Ok(new) => {
                    // The next attempt can write different controls or
                    // return no session values at all.
                    self.session_edits.remove(&request.ingress());
                    self.session_named.remove(&request.ingress());
                    self.session_results.remove(&request.ingress());
                    worlds.new_classes = new.0;
                    return binding::Error::Format("Missing label classes");
                }
                Err(error) => error,
            };
            self.report_event(hash, request, &*error);
            error
                .downcast::<binding::Error>()
                .map(|e| *e)
                .unwrap_or(binding::Error::Format("Event preparation failed"))
        })?;
        // An error ends the batch before it writes anything.
        if self.unread.lock().unwrap().is_some() {
            return Err(binding::Error::Format("An event reads a closed space"));
        }
        if scoped {
            // Session-only edits do not advance a row version. Rehydrate
            // from the accepted prefix before the next event in this batch.
            worlds.invalidate_instance(request.target.instance);
        }
        worlds.observe(&result);
        Ok(result)
    }

    fn release(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
        report: BatchReport,
    ) -> HostResult<BatchDelivery> {
        if let Some((k, before)) = self.event_row.take()
            && report.changed.as_slice() == [(k, before.id)]
        {
            self.released_page =
                resources
                    .worlds
                    .refresh_pages(resources.sequencer.store(), k, before);
        }
        let result = self.release_batch(resources, events, report, false);
        self.released_page = None;
        result
    }
}

/// The subscriptions of one session that a commit ends.
#[derive(Default)]
struct Ends {
    /// Checked empty replacements for views that the viewer may not have.
    replaced: Vec<FirstMessage>,

    /// Views that reached a limit.
    limited: Vec<refused::LimitedView>,
}

struct PeerProjection {
    peer: Peer,
    settlements: Vec<client::Settlement>,
    ends: Ends,
    result: Option<HostResult<FrameDelivery>>,
}

/// All active spaces share the same bounded set of auxiliary workers.
pub(crate) fn projection_pool() -> Option<&'static rayon_core::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon_core::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let count = std::thread::available_parallelism().ok()?.get().min(8);
        rayon_core::ThreadPoolBuilder::new()
            .num_threads(count)
            .thread_name(|_| "row-projection".into())
            .stack_size(crate::launch::EVALUATION_STACK_BYTES)
            .build()
            .ok()
    })
    .as_ref()
}

impl BrowserBindings {
    /// Installs the image after a batch, which changed the rows `changed`.
    fn advance_root(
        &mut self,
        root: &image::Root,
        batch: u64,
        changed: &[commonfabric_core_store::sequencer::RowKey],
    ) {
        let previous = self.root.replace(root.clone());
        if let Some(before) = &previous {
            self.revisions.attribute(before, root, batch, changed);
        }
        self.previous = previous.filter(|_| !self.refused.is_empty());
    }

    fn release_batch(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
        report: BatchReport,
        exports_changed: bool,
    ) -> HostResult<BatchDelivery> {
        let mut delivery = BatchDelivery::default();
        let changed_session = self.session_change.take().map(|(id, instances)| {
            // Editor controls are overlaid and restored for every projection.
            // Stored occurrence columns are part of the decoded rows.
            for instance in instances {
                resources.worlds.invalidate_instance(instance);
            }
            id
        });
        let mut session_edits = std::mem::take(&mut self.session_edits);
        let mut session_named = std::mem::take(&mut self.session_named);
        let mut session_results = std::mem::take(&mut self.session_results);
        let mut session_fields = std::mem::take(&mut self.session_fields);
        let mut replies = BTreeMap::<SessionId, Vec<client::Settlement>>::new();
        let mut submitted = events.iter();
        for (ingress, decision) in report.outcomes {
            let request = submitted
                .find(|event| event.ingress() == ingress)
                .ok_or("Mismatched ingress")?;
            let outcome = Self::redeliver(decision)?;
            let version = PlanHash(request.queued().plan_hash);
            let Outcome::Receipt(stored) = &outcome else {
                return Err("Missing durable receipt".into());
            };
            if matches!(stored.disposition, Disposition::Committed { .. }) {
                let kept = session_fields.remove(&ingress).unwrap_or_default();
                if let Some(peer) = self.peers.get_mut(&request.session.id) {
                    for left in kept {
                        for demand in peer.demand.values_mut() {
                            demand.commit_fields(
                                (left.instance, left.plan),
                                report.durable.batch,
                                Some(&left.fields),
                                None,
                            );
                        }
                    }
                }
                if let Some(results) = session_results.remove(&ingress)
                    && always_shown(resources.sequencer.store(), &request.message)?
                    && let Some(session) = self.roots.sessions.get(&request.session.id)
                {
                    let origin = (request.target.instance, version);
                    let kept = answers::Kept::new(&request.message, origin, results);
                    if let Some(asked) =
                        answers::Asked::by(session, request.session.principal, &request.message)
                    {
                        self.answers.keep(asked, kept.clone());
                    }
                    if let Some(peer) = self.peers.get_mut(&request.session.id) {
                        peer.give_back(kept.for_session(session));
                    }
                }
            }
            if !matches!(stored.disposition, Disposition::PlanChanged)
                && let Some(peer) = self.peers.get_mut(&request.session.id)
                && let Some((&sub, _)) = peer.demand.iter().find(|(_, d)| {
                    d.subscription.instance == request.target.instance
                        || d.children.contains(&version)
                })
            {
                let id = request.message.client_event_id.clone();
                checked(peer.recipient.pending(sub, id.clone()))?;
                let mut confirmed = Vec::new();
                let status = if let Disposition::Committed { minted, .. } = &stored.disposition {
                    confirmed = minted
                        .iter()
                        .map(|row| client::Allocation {
                            site: SiteId(row.site),
                            ordinal: row.ordinal,
                            confirmed: row.id,
                        })
                        .collect();
                    let edits = session_edits.remove(&ingress);
                    let named = session_named.remove(&ingress);
                    for demand in peer.demand.values_mut().filter(|d| {
                        d.subscription.instance == request.target.instance
                            && d.subscription.plan == version
                    }) {
                        if let Some(edits) = &edits {
                            demand.commit_controls(report.durable.batch, edits, None);
                        }
                        if let Some(named) = &named {
                            demand.carried.extend(named.clone());
                        }
                    }
                    let plan = self.assets.entries[&version].installed.verified();
                    let root = self.root.as_ref().ok_or("Missing image")?;
                    for item in &confirmed {
                        if peer.demand[&sub].subscription.plan != plan.hash()
                            || !peer.demand[&sub].relations.iter().any(|&r| {
                                root.relation(key(plan.executable(), r))
                                    .is_some_and(|source| source.slot(&item.confirmed).is_some())
                            })
                        {
                            checked(peer.recipient.retired(&id, item.confirmed))?;
                        }
                    }
                    client::Outcome::Committed
                } else {
                    match &stored.disposition {
                        Disposition::Refused { reason } => client::Outcome::Refused(reason.clone()),
                        Disposition::Fault => client::Outcome::Fault,
                        Disposition::Undisclosed => client::Outcome::Undisclosed,
                        Disposition::PlanChanged | Disposition::Committed { .. } => unreachable!(),
                    }
                };
                replies
                    .entry(request.session.id)
                    .or_default()
                    .push(client::Settlement {
                        id,
                        outcome: status,
                        allocations: confirmed,
                    });
            }
            delivery.outcomes.push(outcome);
        }
        let delivery_time = policy_time(resources.sequencer)?;
        let mut jobs = Vec::new();
        for (&id, peer) in &mut self.peers {
            let mut part_changed = false;
            for &(instance, scope) in &report.parts {
                if scope == 0 || scope == partition(peer.actor.principal) {
                    for demand in peer.demand.values_mut() {
                        if demand.subscription.instance == instance
                            || demand.applied.contains_key(&Id::from_bytes(instance))
                        {
                            demand.cache.park();
                            part_changed = true;
                        }
                    }
                }
            }
            // A local wish can lose its supplier without a row write.
            if !exports_changed
                && !part_changed
                && report.changed.is_empty()
                && changed_session != Some(id)
                && !replies.contains_key(&id)
                && events.iter().all(|event| is_refresh(&event.message))
            {
                continue;
            }
            jobs.push((id, replies.remove(&id).unwrap_or_default()));
        }
        // Local views need no server projection. Keep the first projection
        // on the space thread to reuse the engine's thread-local worlds.
        let parallel = jobs.len() > 1
            && jobs
                .iter()
                .any(|(id, _)| self.peers[id].demand.values().any(|d| !d.remote.is_empty()));
        let pool = parallel.then(projection_pool).flatten();
        let width = pool.map_or(1, |p| p.current_num_threads() + 1);
        for group in jobs.chunks_mut(width) {
            let store = resources.sequencer.store();
            let mut readers = (1..group.len())
                .map_while(|_| store.projection_reader().ok())
                .collect::<Vec<_>>();
            let mut work = group
                .iter_mut()
                .map(|(id, settlements)| PeerProjection {
                    peer: self.peers.remove(id).expect("subscribed peer"),
                    settlements: std::mem::take(settlements),
                    ends: Ends::default(),
                    result: None,
                })
                .collect::<Vec<_>>();
            let head = resources.sequencer.durable();
            let labels = &*resources.labels;
            let project = |job: &mut PeerProjection, store: &Store, worlds: &mut Worlds| {
                job.result = Some(self.project_peer(
                    &mut job.peer,
                    store,
                    head,
                    labels,
                    delivery_time,
                    None,
                    std::mem::take(&mut job.settlements),
                    &report.changed,
                    worlds,
                    &mut job.ends,
                ));
            };
            // A space without separate readers stays on the owner thread.
            let (local, remote) = work.split_at_mut(group.len() - readers.len());
            let mut here = || {
                for job in local.iter_mut() {
                    project(job, store, resources.worlds);
                }
            };
            if let Some(pool) = pool
                && !remote.is_empty()
            {
                pool.in_place_scope(|scope| {
                    for (job, reader) in remote.iter_mut().zip(&mut readers) {
                        let project = &project;
                        let source = client::member::worker_source();
                        scope.spawn(move |_| {
                            let mut run = || project(job, reader.store(), &mut Worlds::default());
                            if let Some(source) = source {
                                client::member::with_source(source, run);
                            } else {
                                run();
                            }
                        });
                    }
                    here();
                });
            } else {
                here();
            }
            for reader in readers {
                store.finish_projection(reader);
            }
            // Only the sequencer publishes dependency changes and withdrawals,
            // in subscription order regardless of which worker finished first.
            for job in work {
                let id = job.peer.actor.id;
                match self.finish_peer(
                    job.peer,
                    resources.sequencer,
                    resources.labels,
                    resources.worlds,
                    &mut delivery,
                    job.ends,
                    job.result.expect("joined projection"),
                ) {
                    Ok(frame) => {
                        if !frame.deltas.is_empty() {
                            delivery.frames.insert(id, frame);
                        }
                    }
                    Err(_) => delivery.disconnect.push(id),
                }
            }
        }
        let store = resources.sequencer.store();
        let ready = self.take_changed(
            store,
            resources.labels,
            &report.changed,
            delivery_time,
            Instant::now(),
        );
        delivery.reopens.extend(ready);
        Ok(delivery)
    }
}

/// A binding supplies the host environment for a verified plan. The space
/// owns admission, executable selection, ordered overlays and durable commit.
pub trait Bindings {
    /// Rebuilds the active viewer set after the worker discards its cache.
    fn restore_subscriptions(&self, _worlds: &mut Worlds) {}

    fn make_room_elsewhere(&self, _id: SessionId, _sub: u32) -> bool {
        true
    }

    fn refused_views(&self, _id: SessionId) -> Vec<u32> {
        vec![]
    }

    fn forget_refused(&mut self, _id: SessionId, _sub: u32) {}

    fn wait_left(
        &self,
        _id: SessionId,
        _request: &SubscribeMessage,
        _now: Instant,
    ) -> Option<Duration> {
        None
    }

    fn begin_wait(
        &mut self,
        _id: SessionId,
        _request: &SubscribeMessage,
        _now: Instant,
        _took: Duration,
    ) {
    }

    fn end_waits(&mut self, _id: SessionId) {}

    fn resync_withdrawn(
        &mut self,
        _actor: ActingSession,
        _request: &SubscribeMessage,
    ) -> Option<FirstMessage> {
        None
    }

    fn replace_assets(&mut self, _assets: Arc<PlanAssets>) {}
    fn install_indexes(&mut self, _store: &mut Store) -> HostResult<()> {
        Ok(())
    }
    fn current_event(&self, _event: &AdmittedRequest, _hash: PlanHash) -> bool {
        true
    }

    fn designate(
        &mut self,
        _store: &mut Store,
        _labels: &LabelStore,
        _image: &mut MemoryImage,
        _actor: ActingSession,
        _event: &[u8],
        _instance: Option<&[u8]>,
    ) -> HostResult<bool> {
        Ok(false)
    }

    fn source_changed(&mut self, _read: CoreRead, _id: SessionId) -> HostResult<BatchDelivery> {
        Ok(Default::default())
    }
    fn text_sites(&self) -> text::Sites {
        Default::default()
    }
    fn preinstall(&mut self, _store: &Store) -> HostResult<()> {
        Ok(())
    }
    fn load(&mut self, _store: &Store) -> HostResult<Option<MemoryImage>> {
        Ok(None)
    }
    fn prepare_view(
        &mut self,
        _image: &mut MemoryImage,
        _store: &mut Store,
        _labels: &LabelStore,
        _actor: ActingSession,
        _request: &SubscribeMessage,
    ) -> HostResult<()> {
        Ok(())
    }
    fn commit_columns(&mut self, _report: &BatchReport) {}
    fn prepare_events(
        &mut self,
        _image: &mut MemoryImage,
        _store: &Store,
        _worlds: &Worlds,
        _events: &[AdmittedRequest],
    ) -> HostResult<()> {
        Ok(())
    }
    /// Rejects unnameable targets and malformed arguments before recording a retry key.
    fn rejection(
        &self,
        _image: &mut MemoryImage,
        _read: CoreRead,
        _event: &AdmittedRequest,
    ) -> HostResult<Option<Reason>> {
        Ok(None)
    }
    fn publish(&mut self, _root: &image::Root) {}

    /// Brings what the space offers to a commit, before `release` computes its
    /// pages.
    fn stage_release(
        &mut self,
        _resources: &mut SpaceResources,
        image: &mut MemoryImage,
        _report: &BatchReport,
    ) -> HostResult<()> {
        self.publish(image.sequenced());
        Ok(())
    }

    fn open(&mut self, store: &mut Store) -> HostResult<()>;
    fn batch_end(&self) -> BatchEnd {
        Box::new(|_| false)
    }
    fn event_preparer(&self) -> EventPreparer;
    fn subscribe(
        &mut self,
        _read: CoreRead,
        _actor: ActingSession,
        _request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        Err("Subscription requires an image".into())
    }

    /// Allows demand-driven promotion during a subscription's durable read.
    fn subscribe_with_image(
        &mut self,
        _image: &mut MemoryImage,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        self.subscribe(read, actor, request)
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>>;
    fn unsubscribe(&mut self, read: CoreRead, actor: ActingSession, sub: u32);
    fn invoke(
        &mut self,
        plan: commonfabric_core_exec::VerifiedPlan<'_>,
        event: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &mut LabelStore,
        worlds: &mut Worlds,
    ) -> binding::Result<EventOverlay>;
    fn release(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
        report: BatchReport,
    ) -> HostResult<BatchDelivery>;
    /// What `session` gets as the answer to an event of the last batch, if that
    /// batch ended without an outcome.
    fn unsettled(&self, _session: SessionId) -> Option<Outcome> {
        None
    }
    fn redeliver(outcome: EventOutcome) -> HostResult<Outcome> {
        let disposition = match outcome {
            EventOutcome::Invocation { receipt, .. } => return Ok(Outcome::receipt(*receipt)),
            EventOutcome::Accepted(_) => return Err("Missing invocation receipt".into()),
            EventOutcome::Refused(reason) => reason.disposition(),
        };
        Ok(Outcome::Receipt(Box::new(
            call::Outcome {
                not_kept: vec![],
                observation: None,
                event: None,
                request: None,
                generation: 0,
                disposition,
            }
            .into(),
        )))
    }
}

#[cfg(test)]
pub(crate) type BeforeInvoke = Arc<dyn Fn(usize, &AdmittedRequest) + Send + Sync>;

/// A single writer with verified assets and recipient-specific delivery.
pub struct ExecSpaceCore<B = BrowserBindings> {
    assets: Arc<PlanAssets>,
    bindings: B,
    source_changed: bool,
    receipts: ReceiptOwner,
    image: Option<MemoryImage>,
    members: Option<crate::plans::ReaderPlans>,
    observer: Option<Box<dyn Fn(usize, binding::Work) + Send>>,
    #[cfg(test)]
    pub(crate) before_invoke: Option<BeforeInvoke>,
    #[cfg(test)]
    pub(crate) guard_for_test: Option<fn(&mut EventOverlay)>,
}

impl ExecSpaceCore {
    pub(crate) fn bind_effects(&mut self, effects: Arc<crate::connectors::Registry>) {
        self.bindings.effects = effects;
    }

    /// Returns the space for which the last event was left unsettled.
    pub(crate) fn take_unread(&self) -> Option<[u8; 32]> {
        self.bindings.unread.lock().unwrap().take()
    }

    pub(crate) fn take_pending_requests(&mut self) -> BTreeMap<SessionId, BTreeSet<u32>> {
        std::mem::take(&mut self.bindings.pending_requests)
    }

    pub(crate) fn missing_requests(
        &self,
        id: SessionId,
        sub: u32,
    ) -> Option<(
        &BrowserSubscription,
        &[crate::directory::application::Missing],
    )> {
        self.bindings
            .peers
            .get(&id)?
            .demand
            .get(&sub)
            .filter(|d| d.withdrawn.is_none() && !d.missing_requests.is_empty())
            .map(|d| (&d.subscription, d.missing_requests.as_slice()))
    }

    /// Whether a page of the session asks for one of the `responses`.
    pub(crate) fn asks_for(
        &self,
        id: SessionId,
        responses: &BTreeSet<crate::connectors::UnsentKey>,
    ) -> bool {
        let peer = self.bindings.peers.get(&id);
        let demands = peer.into_iter().flat_map(|peer| peer.demand.values());
        demands
            .filter(|demand| demand.withdrawn.is_none())
            .flat_map(|demand| &demand.missing_requests)
            .any(|missing| responses.contains(&(missing.response, missing.label.clone())))
    }

    pub(crate) fn projection_thread(&mut self) -> &mut Option<Arc<crate::directory::EngineWorlds>> {
        &mut self.bindings.worker
    }

    pub(crate) fn subscription_requests(&self, id: SessionId) -> Vec<(u32, u32)> {
        self.bindings
            .peers
            .get(&id)
            .into_iter()
            .flat_map(|peer| peer.demand.iter())
            .map(|(&sub, demand)| (sub, demand.request_id))
            .collect()
    }

    /// The session rows that events of this subscription can name: those of its
    /// instance, and those of the members that the page shows. The tab can hold
    /// values of a member that the server draws now, from a page that drew it.
    pub(crate) fn session_inputs(&self, id: SessionId, sub: u32) -> BTreeSet<[u8; 32]> {
        let Some(peer) = self.bindings.peers.get(&id) else {
            return BTreeSet::new();
        };
        let Some(d) = peer.demand.get(&sub).filter(|d| d.withdrawn.is_none()) else {
            return BTreeSet::new();
        };
        let partition = partition(peer.actor.principal);
        let mut inputs = d.session_inputs.clone();
        for (member, hash) in &d.applied {
            let Some(asset) = self.assets.entries.get(hash) else {
                continue;
            };
            let plan = asset.installed.verified();
            let session = plan
                .relations
                .iter()
                .filter(|(_, def)| def.scope == Scope::PerSession && !def.presence());
            inputs.extend(session.map(|(&relation, _)| {
                let key = client::session_key(*member.as_bytes(), relation, partition);
                *key.id.as_bytes()
            }));
        }
        inputs
    }

    /// The same rows, if the members changed since the last call.
    pub(crate) fn changed_session_inputs(
        &mut self,
        id: SessionId,
        sub: u32,
    ) -> Option<BTreeSet<[u8; 32]>> {
        let demand = self.bindings.peers.get_mut(&id)?.demand.get_mut(&sub)?;
        std::mem::take(&mut demand.members_changed).then(|| self.session_inputs(id, sub))
    }

    pub(crate) fn has_page(&self, id: SessionId, instance: [u8; 32], hash: PlanHash) -> bool {
        self.bindings.browser_holds(id, instance, hash)
    }

    pub(crate) fn mounted(&self, id: SessionId, instance: [u8; 32], hash: PlanHash) -> bool {
        self.bindings.mounted(id, instance, hash)
    }

    pub(crate) fn mounted_controllers(
        &self,
        id: SessionId,
        instance: [u8; 32],
        hash: PlanHash,
        plan: &ExecutablePlan,
    ) -> commonfabric_core_ir::plan::PlanKeys<ViewId> {
        self.bindings
            .peers
            .get(&id)
            .into_iter()
            .flat_map(|peer| peer.demand.values())
            .filter(|d| {
                d.subscription.instance == instance
                    && d.subscription.plan == hash
                    && d.withdrawn.is_none()
            })
            .flat_map(|d| views::controllers(plan, d.subscription.view, d.remote.iter().copied()))
            .collect()
    }

    /// A review binds the root template and its session controls to the
    /// subscription that actually delivered it on this connection.
    pub(crate) fn mounted_controls(
        &self,
        id: SessionId,
        instance: [u8; 32],
        hash: PlanHash,
        requested: ViewId,
    ) -> Option<crate::directory::application::Controls> {
        let plan = self.assets.installed_plan(hash)?.installed.verified();
        let peer = self.bindings.peers.get(&id)?;
        if let Some(demand) = peer.demand.values().find(|d| {
            d.subscription.instance == instance
                && d.subscription.plan == hash
                && requested == d.subscription.view
                && crate::http::presentation(plan.executable(), d.subscription.view)
                && d.withdrawn.is_none()
        }) {
            return Some(demand.control_values());
        }
        // A member window can bind its own template. Its parent controls
        // belong to a different field namespace.
        let view = crate::http::web_view(plan.executable())?;
        if requested != view {
            return None;
        }
        let member = Id::from_bytes(instance);
        peer.demand
            .iter()
            .any(|(&sub, d)| {
                d.withdrawn.is_none()
                    && d.applied.get(&member) == Some(&hash)
                    && peer.recipient.policy(sub).is_some_and(|policy| {
                        policy.mounts.iter().flatten().any(|mount| {
                            mount.instance == member && mount.plan == hash && mount.view == view
                        })
                    })
            })
            .then(|| {
                let mount = (instance, hash);
                self.bindings
                    .session_fields(id, mount, None)
                    .unwrap_or_default()
            })
    }

    /// The mounts of a session that show an instance under one plan.
    fn mounts(
        &mut self,
        session: SessionId,
        (instance, hash): ([u8; 32], PlanHash),
    ) -> impl Iterator<Item = &mut Demand> {
        let peer = self.bindings.peers.get_mut(&session);
        let demands = peer.into_iter().flat_map(|peer| peer.demand.values_mut());
        demands.filter(move |demand| {
            demand.subscription.instance == instance && demand.subscription.plan == hash
        })
    }

    /// Leaves in a page what `call` changes there when it commits. Gives false
    /// if no page shows the instance on its own.
    pub(crate) fn await_call(
        &mut self,
        session: SessionId,
        page: ([u8; 32], PlanHash),
        call: u64,
        values: &crate::directory::application::Controls,
    ) -> bool {
        let mut held = false;
        for demand in self.mounts(session, page) {
            demand.waiting.add(call, values.clone());
            held = true;
        }
        held
    }

    /// Takes what `call` still changes in a page. Every mount of the page has
    /// seen the same writes. Gives nothing if the page has gone.
    pub(crate) fn awaited(
        &mut self,
        session: SessionId,
        page: ([u8; 32], PlanHash),
        call: u64,
    ) -> Option<crate::directory::application::Controls> {
        let mounts = self.mounts(session, page);
        mounts.filter_map(|demand| demand.waiting.take(call)).last()
    }

    /// Applies session edits from an authenticated writer before releasing
    /// the batch to any of this session's mounts. `call` is the call that left
    /// them, if one did. `columns` names the instances with a changed
    /// occurrence column.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn commit_controls(
        &mut self,
        id: SessionId,
        instance: [u8; 32],
        hash: PlanHash,
        batch: u64,
        edits: Option<&crate::directory::application::Controls>,
        call: Option<u64>,
        returned: Option<answers::Kept>,
        columns: &BTreeSet<[u8; 32]>,
    ) {
        let changed = &mut self.bindings.session_change;
        if !matches!(changed, Some((session, _)) if *session == id) {
            *changed = Some((id, BTreeSet::new()));
        }
        if let Some((_, instances)) = changed {
            instances.extend(columns);
        }
        if let Some(peer) = self.bindings.peers.get_mut(&id) {
            if let Some(kept) = returned {
                peer.give_back(kept);
            }
            for demand in peer.demand.values_mut() {
                demand.commit_fields((instance, hash), batch, edits, call);
            }
        }
    }

    /// Notes the rows that the values of the tab name which a committed event
    /// carried.
    pub(crate) fn carry(
        &mut self,
        id: SessionId,
        (instance, hash): ([u8; 32], PlanHash),
        named: &BTreeMap<FieldUse, BTreeSet<[u8; 32]>>,
    ) {
        let peer = self.bindings.peers.get_mut(&id);
        let demands = peer.into_iter().flat_map(|peer| peer.demand.values_mut());
        for demand in demands.filter(|demand| {
            demand.subscription.instance == instance && demand.subscription.plan == hash
        }) {
            demand.carried.extend(named.clone());
        }
    }

    /// Releases the view to a temporary recipient. A download cannot advance
    /// the page's delivery position or change the sources it watches.
    pub(crate) fn check_file(
        &mut self,
        mut read: CoreRead,
        actor: ActingSession,
        at: &crate::directory::files::Location,
        delivery: crate::directory::files::Delivery,
    ) -> crate::directory::files::Rechecked {
        use crate::directory::files::Rechecked;
        let request = &delivery.request;
        let sub = (actor.id, request.sub_id);
        let previous = read.worlds.active.get(&sub).copied();
        let Some(image) = self.image.as_mut() else {
            return Rechecked::Unavailable;
        };
        let Some(peer) = self.bindings.peers.get(&actor.id) else {
            return Rechecked::Missing;
        };
        let mut recipient = Recipient::new(peer.session.clone());
        let result = self.bindings.open_view(
            image,
            &mut read,
            actor,
            request,
            Some((delivery.hash, &mut recipient)),
        );
        read.worlds.set_subscription(sub, previous);
        self.bindings.publish(image.sequenced());
        let demand = match result {
            Ok((_, demand)) => demand,
            Err(error) => {
                if error
                    .downcast_ref::<roots::WishRefused>()
                    .is_some_and(|wish| wish.waits.is_some())
                {
                    return Rechecked::Unavailable;
                }
                diagnostics::subscription(request, "fetch", &*error);
                return Rechecked::Missing;
            }
        };
        let current = crate::directory::application::delivered_file(
            &recipient,
            request.sub_id,
            at,
            demand.subscription.view,
            false,
        );
        if current == Some(&delivery.file) {
            Rechecked::Released(delivery.file)
        } else {
            Rechecked::Missing
        }
    }

    pub(crate) fn delivered_file(
        &self,
        session: SessionId,
        at: &crate::directory::files::Location,
    ) -> Option<crate::directory::files::Delivery> {
        let peer = self.bindings.peers.get(&session)?;
        peer.demand.iter().find_map(|(&sub, demand)| {
            let s = &demand.subscription;
            if s.instance != at.instance {
                return None;
            }
            let file = crate::directory::application::delivered_file(
                &peer.recipient,
                sub,
                at,
                s.view,
                false,
            )?;
            Some(crate::directory::files::Delivery {
                hash: s.plan,
                request: SubscribeMessage {
                    sub_id: sub,
                    request_id: demand.request_id,
                    space: s.space.clone(),
                    instance: s.instance.clone(),
                    view: s.view.0,
                    parameters: demand.parameters.clone(),
                    window: crate::protocol::ViewWindow {
                        cursor: s
                            .window
                            .after
                            .map(|id| id.as_bytes().to_vec())
                            .unwrap_or_default(),
                        count: s.window.count?,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                },
                file: file.clone(),
            })
        })
    }

    /// A missing peer after the final unsubscribe needs one empty replacement.
    /// An unchanged peer needs no label dictionary or materialized world.
    pub(crate) fn presence_updates(
        &mut self,
        actor: ActingSession,
        space: [u8; 32],
        cap: commonfabric_core_exec::roles::Role,
        position: commonfabric_core_kernel::MemoPosition,
        last: &mut Option<commonfabric_core_kernel::MemoPosition>,
    ) -> Option<crate::presence::dispatch::Reads> {
        use commonfabric_core_protocol::presence::{Channel, Owner, Room};
        let mut reads = crate::presence::dispatch::Reads::new();
        let Some(peer) = self
            .bindings
            .peers
            .get_mut(&actor.id)
            .filter(|peer| peer.actor == actor)
        else {
            return last.take().map(|_| reads);
        };
        if !peer.presence_dirty && *last == Some(position) {
            return None;
        }
        *last = Some(position);
        peer.presence_dirty = false;
        for (&id, demand) in &peer.demand {
            // A policy advancement invalidates a grant even when a replacement
            // image has not yet passed release.
            if peer.recipient.policy_position(id) != Some(position) {
                continue;
            }
            let hash = demand.subscription.plan;
            let Some(asset) = self.assets.entries.get(&hash) else {
                continue;
            };
            let plan = asset.installed.verified();
            let Ok(grants) = peer.recipient.presence_grants(id, &plan, cap) else {
                continue;
            };
            let Ok(instance) = demand.subscription.instance.as_slice().try_into() else {
                continue;
            };
            for (field, grant) in grants {
                let relation = &plan.relations[&field.relation];
                let channel =
                    if relation.fields[&field.field].storage == StorageClass::CollaborativeText {
                        Channel::Caret
                    } else {
                        Channel::Field
                    };
                let owners = if channel == Channel::Caret || relation.presence() {
                    vec![Owner::Instance(instance)]
                } else {
                    peer.recipient
                        .views(id)
                        .into_iter()
                        .flat_map(|views| views.values())
                        .flat_map(|view| &view.rows)
                        .filter_map(|row| {
                            peer.recipient
                                .confirmed(id, row.id.as_bytes())
                                .filter(|r| r.relation == field.relation)
                                .map(|_| Owner::Row(*row.id.as_bytes()))
                        })
                        .collect()
                };
                for owner in owners {
                    let room = Room {
                        space,
                        owner,
                        field: field.field.0,
                        channel,
                    };
                    reads
                        .entry(id)
                        .or_default()
                        .insert(room, (hash, grant.clone()));
                }
            }
        }
        Some(reads)
    }

    /// Whether this queue already has the plan as an independent root.
    pub(crate) fn can_publish_root(&self, hash: PlanHash) -> bool {
        self.assets.root(hash).is_some()
    }

    /// Returns an installed plan for the exact bytes read under this writer turn.
    pub(crate) fn matching_plan(
        &self,
        hash: PlanHash,
        bytes: &[u8],
    ) -> Option<&crate::plans::verified::PlanAsset> {
        let asset = self.assets.installed_plan(hash)?;
        (asset.bytes.as_ref() == bytes).then_some(asset)
    }

    /// Provides the deployment key for standalone deliveries without a directory.
    pub fn bind_deployment(&mut self, host: &commonfabric_core_identity::SigningKey) {
        self.bindings.roots.standalone_redaction = Some(*host.redaction_key());
    }

    pub(crate) fn take_subscriptions(
        &mut self,
        events: &[AdmittedRequest],
    ) -> Arc<RetrySubscriptions> {
        let mut retry = RetrySubscriptions::default();
        for event in events {
            if let Some(links) = self.bindings.directory_links.remove(&event.session.id) {
                retry.links.insert(event.session.id, links);
            }
            if let Some(peer) = self.bindings.peers.remove(&event.session.id) {
                retry
                    .demands
                    .insert(peer.actor.id, (peer.actor, peer.demand));
            }
        }
        Arc::new(retry)
    }

    pub(crate) fn retry_subscriptions(&mut self, subscriptions: Arc<RetrySubscriptions>) {
        self.bindings
            .directory_links
            .clone_from(&subscriptions.links);
        self.bindings.retry = Some(subscriptions);
    }

    pub(crate) fn bind_columns(&mut self, sessions: Arc<columns::Sessions>) {
        self.bindings.sessions = sessions;
    }

    pub(crate) fn bind_answers(&mut self, answers: Arc<answers::Answers>) {
        self.bindings.answers = answers;
    }

    /// Returns what an earlier event left in its tab with the next frame of the
    /// session. Gives false if the session does not show the instance.
    pub(crate) fn return_again(&mut self, id: SessionId, kept: answers::Kept) -> bool {
        let peer = self.bindings.peers.get_mut(&id);
        peer.is_some_and(|peer| peer.give_back(kept))
    }

    pub(crate) fn directory_links(&mut self) -> &mut BTreeMap<SessionId, Arc<dyn DirectoryLinks>> {
        &mut self.bindings.directory_links
    }

    pub(crate) fn authorities(
        &mut self,
    ) -> &mut BTreeMap<SessionId, crate::lifecycle::chain::Verified> {
        &mut self.bindings.roots.sessions
    }

    pub(crate) fn opening_actor(&mut self, actor: PrincipalId) {
        self.bindings.opening_actor = Some(actor);
    }

    /// Writers covered by `Everyone` can first appear after admission starts.
    pub(crate) fn prepare_writer(
        &mut self,
        store: &mut Store,
        labels: &mut LabelStore,
        actor: PrincipalId,
    ) -> HostResult<()> {
        if self.update_reader(store, labels, actor)? {
            self.publish_authority(store, labels, &[])?;
        } else if !self
            .bindings
            .supplied
            .read()
            .map_err(|_| "Supplier lock poisoned")?
            .contains_key(&actor)
        {
            self.bindings
                .register_principals(store, labels, &[], &[actor])?;
        }
        Ok(())
    }

    /// Returns whether the set of readers to publish roots for changed.
    pub(crate) fn update_reader(
        &mut self,
        store: &mut Store,
        labels: &mut LabelStore,
        actor: PrincipalId,
    ) -> HostResult<bool> {
        let host = &mut self.bindings;
        let readable = role(actor, &host.roots.roles).is_some_and(Role::can_read);
        if readable == host.principals.contains(&actor) {
            return Ok(false);
        }
        if readable {
            host.register_principals(store, labels, &[actor], &[actor])?;
            host.principals.push(actor);
        } else {
            host.principals.retain(|&p| p != actor);
        }
        Ok(true)
    }

    /// Rebuilds authenticated input edges at the directory writer's cut.
    pub(crate) fn bind_directory_instances(
        &mut self,
        space: &commonfabric_core_exec::space_instance::SpaceInstance,
    ) -> HostResult<()> {
        self.bindings.directory_instances =
            Some(space.rule_instances().map(|i| i.instance_id).collect());
        self.bindings.removed_instances = space.removed_instances().collect();
        self.bindings.directory_states(space)?;
        for peer in self.bindings.peers.values_mut() {
            for demand in peer.demand.values_mut() {
                demand.cache.park();
            }
        }
        Ok(())
    }

    pub(crate) fn refresh_binding_labels(&self, store: &mut Store) -> HostResult<LabelStore> {
        self.bindings.prepare_labels(store)
    }

    pub(crate) fn route_roots(&mut self, space: [u8; 32], roles: SpaceRoles, homes: roots::Homes) {
        self.bindings.roots.standalone_redaction = None;
        self.bindings.roots.roles = roles;
        self.bindings.roots.space = space;
        self.bindings.roots.homes = homes;
    }
    pub fn new(assets: Arc<PlanAssets>, principals: Vec<PrincipalId>, seed: Bootstrap) -> Self {
        Self::bind(
            assets.clone(),
            BrowserBindings::new(assets, principals, seed),
        )
    }
}

impl<B: Bindings> ExecSpaceCore<B> {
    fn refresh_installation(&mut self, store: &Store) -> HostResult<()> {
        if self.source_changed {
            let assets = self.assets.current(store)?;
            if !Arc::ptr_eq(&assets, &self.assets) {
                self.bindings.replace_assets(assets.clone());
                self.assets = assets;
            }
            self.source_changed = false;
        }
        Ok(())
    }

    /// Reports binding measurements immediately after each durable batch.
    pub fn observe_commits(&mut self, observer: impl Fn(usize, binding::Work) + Send + 'static) {
        self.observer = Some(Box::new(observer));
    }

    pub fn bind(assets: Arc<PlanAssets>, bindings: B) -> Self {
        Self {
            assets,
            bindings,
            source_changed: true,
            receipts: Default::default(),
            image: None,
            members: None,
            observer: None,
            #[cfg(test)]
            before_invoke: None,
            #[cfg(test)]
            guard_for_test: None,
        }
    }
}

impl<B: Bindings> SpaceCore for ExecSpaceCore<B> {
    fn make_room_elsewhere(&self, id: SessionId, sub: u32) -> bool {
        self.bindings.make_room_elsewhere(id, sub)
    }

    fn refused_views(&self, id: SessionId) -> Vec<u32> {
        self.bindings.refused_views(id)
    }

    fn forget_refused(&mut self, id: SessionId, sub: u32) {
        self.bindings.forget_refused(id, sub);
    }

    fn wait_left(
        &self,
        id: SessionId,
        request: &SubscribeMessage,
        now: Instant,
    ) -> Option<Duration> {
        self.bindings.wait_left(id, request, now)
    }

    fn begin_wait(
        &mut self,
        id: SessionId,
        request: &SubscribeMessage,
        now: Instant,
        took: Duration,
    ) {
        self.bindings.begin_wait(id, request, now, took);
    }

    fn end_waits(&mut self, id: SessionId) {
        self.bindings.end_waits(id);
    }

    fn resync_withdrawn(
        &mut self,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> Option<FirstMessage> {
        self.bindings.resync_withdrawn(actor, request)
    }

    fn designate(
        &mut self,
        store: &mut Store,
        labels: &LabelStore,
        actor: ActingSession,
        event: &[u8],
        instance: Option<&[u8]>,
    ) -> HostResult<bool> {
        self.refresh_installation(store)?;
        let Some(image) = self.image.as_mut() else {
            return Ok(false);
        };
        let designated = self
            .bindings
            .designate(store, labels, image, actor, event, instance)?;
        if designated {
            self.bindings.publish(image.sequenced());
        }
        Ok(designated)
    }

    fn source_changed(&mut self, read: CoreRead, id: SessionId) -> HostResult<BatchDelivery> {
        self.bindings.source_changed(read, id)
    }
    fn pattern_image(&mut self) -> Option<&mut MemoryImage> {
        self.image.as_mut()
    }

    fn refresh_indexes(&mut self, store: &mut Store, worlds: &mut Worlds) -> HostResult<()> {
        if self.source_changed {
            self.refresh_installation(store)?;
            worlds.reset(self);
            self.bindings.install_indexes(store)?;
        }
        Ok(())
    }

    fn pattern_committed(&mut self) {
        self.source_changed = true;
        if let Some(image) = &self.image {
            self.bindings.publish(image.sequenced());
        }
    }

    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.refresh_installation(store)?;
        store.prepare_instances()?;
        self.bindings.preinstall(store)?;
        self.assets.install(store)?;
        self.bindings.open(store)?;
        self.image = self.bindings.load(store)?;
        if let Some(image) = &self.image {
            self.bindings.publish(image.sequenced());
        }
        Ok(())
    }
    fn prepare_view(
        &mut self,
        store: &mut Store,
        labels: &LabelStore,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<()> {
        self.refresh_installation(store)?;
        if let Some(image) = &mut self.image {
            self.bindings
                .prepare_view(image, store, labels, actor, request)?;
            self.bindings.publish(image.sequenced());
        }
        Ok(())
    }
    fn batch_end(&self) -> BatchEnd {
        self.bindings.batch_end()
    }
    fn event_preparer(&self) -> EventPreparer {
        let prepare = self.bindings.event_preparer();
        let pending = self.receipts.pending.clone();
        Box::new(move |actor, event| {
            let input = prepare(actor, event)?;
            if let Some(key) = Retry::from_message(actor.principal, event) {
                pending.lock().expect("outcome admissions").insert(key);
            }
            Ok(input)
        })
    }
    fn subscribe(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        if let Some(image) = &mut self.image {
            let result = self
                .bindings
                .subscribe_with_image(image, read, actor, request);
            self.bindings.publish(image.sequenced());
            result
        } else {
            self.bindings.subscribe(read, actor, request)
        }
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        self.bindings.window(read, actor, request)
    }
    fn unsubscribe(&mut self, read: CoreRead, actor: ActingSession, sub: u32) {
        self.bindings.unsubscribe(read, actor, sub)
    }
    fn redeliver(
        _: ActingSession,
        message: &crate::protocol::EventMessage,
        outcome: &[u8],
    ) -> HostResult<Outcome> {
        let mut outcome = B::redeliver(EventOutcome::decode(outcome)?)?;
        if message.handler == EDIT
            && let Outcome::Receipt(receipt) = &mut outcome
        {
            hide_version(receipt);
        }
        Ok(outcome)
    }
    fn batch(
        &mut self,
        mut resources: SpaceResources,
        events: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery> {
        if self.observer.is_some() {
            resources.sequencer.store().take_work();
        }
        self.refresh_installation(resources.sequencer.store())?;
        resources.worlds.uploads.clear();
        let mut rejected = BTreeMap::new();
        if let Some(image) = &mut self.image {
            self.bindings.prepare_events(
                image,
                resources.sequencer.store(),
                resources.worlds,
                events,
            )?;
            for event in events {
                let read = CoreRead {
                    sequencer: resources.sequencer,
                    labels: resources.labels,
                    worlds: resources.worlds,
                };
                if let Some(reason) = self.bindings.rejection(image, read, event)? {
                    rejected.insert(event.ingress(), Outcome::rejected(reason));
                }
            }
            self.bindings.publish(image.sequenced());
        }
        let complete = || {
            let mut pending = self.receipts.pending.lock().expect("outcome admissions");
            for event in events {
                if let Some(key) = Retry::from_message(event.session.principal, &event.message) {
                    pending.remove(&key);
                }
            }
        };
        resources
            .worlds
            .uploads
            .retain(|id, _| !rejected.contains_key(id));
        if rejected.len() == events.len() {
            complete();
            return Ok(BatchDelivery {
                outcomes: rejected.into_values().collect(),
                ..Default::default()
            });
        }
        if self
            .assets
            .entries
            .values()
            .any(|asset| collaborative::enabled(asset.installed.verified().executable()))
        {
            resources.worlds.batch.begin();
        }
        let requests = events
            .iter()
            .map(|e| (e.ingress(), e))
            .collect::<BTreeMap<_, _>>();
        let mut prepare = text::root_writes(
            resources.sequencer.store(),
            &self.assets,
            self.bindings.text_sites(),
        )?;
        let indexed = prepare.0.iter().any(|sites| !sites.is_empty());
        let generation = resources.sequencer.durable().generation;
        let mut staged = if resources.worlds.uploads.is_empty() {
            None
        } else {
            Some(
                resources
                    .sequencer
                    .store()
                    .read(|s| Ok(LabelStore::load(s)))??,
            )
        };
        let mut provisional = None;
        let mut run = |queued: &QueuedEvent, overlay: &mut OverlayView<'_>| {
            let request = requests[&queued.ingress];
            #[cfg(test)]
            if let Some(hook) = &self.before_invoke {
                hook(events.len(), request);
            }
            // An upgrade can commit after admission but before this batch.
            if !self
                .bindings
                .current_event(request, PlanHash(queued.plan_hash))
            {
                return Ok(EventOverlay::new(EventOutcome::Invocation {
                    receipt: Box::new(receipt(request, generation, Disposition::PlanChanged)),
                    applied: false,
                }));
            }
            let asset = self
                .assets
                .entries
                .get(&PlanHash(queued.plan_hash))
                .ok_or(binding::Error::Format("Missing executable"))?;
            let installed = match &mut self.members {
                Some(cache) if asset.installed.verified().executable().sub_plans.is_empty() => {
                    cache.load(PlanHash(queued.plan_hash))?
                }
                _ => &asset.installed,
            };
            let invalid = |_| binding::Error::Format("Cannot stage upload labels");
            let classes = match &mut staged {
                Some(classes) => classes,
                None => {
                    let result = self.bindings.invoke(
                        installed.verified(),
                        request,
                        overlay,
                        resources.labels,
                        resources.worlds,
                    );
                    if resources.worlds.new_classes.is_empty() {
                        return result;
                    }
                    let labels = LabelStore::load(overlay.durable_snapshot()).map_err(invalid)?;
                    staged.insert(labels)
                }
            };
            // A late refusal frees its provisional IDs for the next event.
            if provisional
                .take()
                .is_some_and(|ingress| !overlay.applied(ingress))
            {
                *classes = LabelStore::load(overlay.durable_snapshot()).map_err(invalid)?;
                for (id, shape) in overlay.staged_classes() {
                    if classes.stage_class(shape).map_err(invalid)? != *id {
                        return Err(binding::Error::Format("Upload class changed"));
                    }
                }
            }
            let first = classes.next_class(0).map_err(invalid)?;
            // An event that stores a label for the first time runs again once
            // the batch has staged its class. Every other event runs once.
            let mut runs = 1;
            let mut result = loop {
                for shape in std::mem::take(&mut resources.worlds.new_classes) {
                    classes.stage_class(&shape).map_err(invalid)?;
                }
                let result = self.bindings.invoke(
                    installed.verified(),
                    request,
                    overlay,
                    classes,
                    resources.worlds,
                );
                // The class of a field decides the class of an index, so a second
                // run can name another one. More runs would only repeat it.
                if resources.worlds.new_classes.is_empty() {
                    break result?;
                }
                if runs == 3 {
                    resources.worlds.new_classes.clear();
                    break EventOverlay::new(EventOutcome::Invocation {
                        receipt: Box::new(receipt(request, generation, Disposition::Fault)),
                        applied: false,
                    });
                }
                runs += 1;
            };
            let end = classes.next_class(0).map_err(invalid)?;
            if first < end {
                result.classes = (first..end)
                    .map(|id| (id, classes.class_shape(id).unwrap().clone()))
                    .collect();
                provisional = Some(queued.ingress);
            }
            #[cfg(test)]
            if let Some(guard) = self.guard_for_test {
                guard(&mut result);
            }
            Ok(result)
        };
        let queued = events
            .iter()
            .filter(|event| !rejected.contains_key(&event.ingress()))
            .map(AdmittedRequest::queued)
            .collect();
        let mut options = BatchOptions {
            signatures: events
                .iter()
                .filter(|e| !rejected.contains_key(&e.ingress()))
                .filter_map(|e| Some((e.ingress(), e.signature.clone()?)))
                .collect(),
            signer_keys: events
                .iter()
                .filter(|e| !rejected.contains_key(&e.ingress()))
                .filter_map(|e| Some((e.ingress(), e.signer.clone()?)))
                .collect(),
            coarse_time_ms: events.last().ok_or("Empty turn")?.admitted_at_ms(),
            ..Default::default()
        };
        if indexed {
            options.derive = Some(&mut prepare);
        }
        let report = match &mut self.image {
            Some(image) => resources
                .sequencer
                .submit_with_image(queued, &mut run, options, image),
            None => resources.sequencer.submit(queued, &mut run, options),
        };
        let report = match report {
            Ok(report) => report,
            Err(error) => {
                resources.worlds.reset(self);
                let unsettled = |event: &AdmittedRequest| {
                    let refused = rejected.remove(&event.ingress());
                    refused.or_else(|| self.bindings.unsettled(event.session.id))
                };
                let Some(outcomes) = events.iter().map(unsettled).collect::<Option<Vec<_>>>()
                else {
                    return Err(error.into());
                };
                complete();
                return Ok(BatchDelivery {
                    outcomes,
                    ..Default::default()
                });
            }
        };
        self.bindings.commit_columns(&report);
        resources.worlds.uploads.clear();
        if staged.is_some() {
            *resources.labels = LabelStore::open(resources.sequencer.store())?;
        }
        complete();
        if let Some(observer) = &self.observer {
            observer(events.len(), resources.sequencer.store().take_work());
        }
        resources.worlds.committed(&report);
        if let Some(image) = &mut self.image {
            self.bindings
                .stage_release(&mut resources, image, &report)?;
        }
        let mut delivery = self.bindings.release(resources, events, report)?;
        if !rejected.is_empty() {
            let mut settled = delivery.outcomes.into_iter();
            delivery.outcomes = events
                .iter()
                .map(|event| {
                    rejected
                        .remove(&event.ingress())
                        .or_else(|| settled.next())
                        .ok_or("Missing event outcome")
                })
                .collect::<Result<_, _>>()?;
        }
        Ok(delivery)
    }
}

/// The digest preserves the handler and owning row in a fixed-width query.
/// The target is last so that a range finds an event without it.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Retry {
    pub principal: [u8; 32],
    pub event: [u8; 32],
    pub target: [u8; 32],
}

impl Retry {
    pub(crate) fn from_message(actor: PrincipalId, event: &EventMessage) -> Option<Self> {
        Some(Self::new(
            actor.0,
            event.outcome_target()?,
            &event.client_event_id,
        ))
    }

    /// Browser gestures use a session ID followed by an ordinal. Give those
    /// IDs a separate target domain so their digest cannot alias a literal ID.
    pub(crate) fn new(principal: [u8; 32], mut target: [u8; 32], id: &[u8]) -> Self {
        use commonfabric_core_ir::bundle::content_hash;
        let event = id.try_into().unwrap_or_else(|_| {
            target = content_hash(&target);
            content_hash(id)
        });
        Self {
            principal,
            target,
            event,
        }
    }
}

fn logged_key(event: &commonfabric_core_store::log::LoggedEvent) -> Option<Retry> {
    let EventOutcome::Invocation { receipt, .. } = &event.outcome else {
        return None;
    };
    Some(Retry::new(
        event.principal,
        commonfabric_core_ir::bundle::content_hash(&event.target),
        receipt.event.as_deref()?,
    ))
}

/// Index only locations in retained history. A lookup always decodes the
/// durable receipt and filters it in the same snapshot as the current labels.
#[derive(Default)]
struct ReceiptIndex {
    through: u64,
    floor: u64,
    retained_from_ms: i64,
    batches: BTreeMap<Retry, u64>,
}

impl ReceiptIndex {
    fn lookup(
        &mut self,
        snapshot: &binding::Snapshot<'_>,
        generation: u64,
        key: Retry,
    ) -> binding::Result<Option<commonfabric_core_store::log::LoggedEvent>> {
        self.lookup_in(snapshot, generation, key..=key)
    }

    /// Finds the first event whose key is in the range.
    fn lookup_in(
        &mut self,
        snapshot: &binding::Snapshot<'_>,
        generation: u64,
        keys: std::ops::RangeInclusive<Retry>,
    ) -> binding::Result<Option<commonfabric_core_store::log::LoggedEvent>> {
        use commonfabric_core_store::log;
        let head = snapshot.image_positions()?;
        if head.generation != generation {
            return Err(binding::Error::Format("Space generation changed"));
        }
        let floor = log::history_floor(snapshot)?.max(1);
        if floor > self.floor {
            // The first retained batch bounds the admission time of all
            // removed events. A quiet space must not advance its trim time.
            if floor > 1 {
                let first = log::read_batch(snapshot, generation, floor)?
                    .ok_or(binding::Error::Format("Missing retained batch"))?;
                self.retained_from_ms = first.header.coarse_time_ms;
            }
            self.batches.retain(|_, batch| *batch >= floor);
            self.floor = floor;
        }
        let read = |batch| {
            log::read_batch(snapshot, generation, batch)?
                .ok_or(binding::Error::Format("Missing retained batch"))
        };
        for batch in self.through.saturating_add(1).max(floor)..=head.batch {
            let record = read(batch)?;
            for event in &record.events {
                if let Some(key) = logged_key(event) {
                    self.batches.insert(key, batch);
                }
            }
            self.through = batch;
        }
        let Some((&key, &batch)) = self.batches.range(keys).next() else {
            return Ok(None);
        };
        let record = read(batch)?;
        record
            .events
            .into_iter()
            .find(|event| logged_key(event) == Some(key))
            .map(Some)
            .ok_or(binding::Error::Format("Missing indexed receipt"))
    }
}

/// Each worker shares its pending keys with readers on all attached sessions.
/// The writer removes the key after sync, before releasing the reply.
type Admissions = Arc<std::sync::Mutex<BTreeSet<Retry>>>;

/// The writer closes the shared reader before parking, even when sockets
/// still hold a handle during shutdown.
#[derive(Default)]
struct ReceiptOwner {
    pending: Admissions,
    handle: ReceiptHandle,
}

pub(crate) type ReceiptHandle = Arc<std::sync::Mutex<Option<Receipts>>>;

impl Drop for ReceiptOwner {
    fn drop(&mut self) {
        self.handle.lock().expect("receipt reader").take();
    }
}

pub(crate) struct Receipts {
    roles: SpaceRoles,
    pub(crate) clock_lead_ms: u64,
    generation: u64,
    pending: Admissions,
    reader: Option<binding::Reader>,
    index: ReceiptIndex,
}

impl Receipts {
    pub(crate) fn detached(store: &Store, core: &ExecSpaceCore) -> HostResult<Self> {
        let generation = store.read(|s| Ok(s.image_positions()?.generation))?;
        Ok(Self {
            roles: SpaceRoles::new(store.members()),
            generation,
            index: ReceiptIndex::default(),
            clock_lead_ms: 60_000,
            pending: core.receipts.pending.clone(),
            reader: None,
        })
    }

    pub(crate) fn attach(
        store: &Store,
        core: &dyn std::any::Any,
    ) -> HostResult<(u64, ReceiptHandle)> {
        let Some(core) = core.downcast_ref::<ExecSpaceCore>() else {
            // Test and non-browser adapters do not store browser invocations.
            let generation = store.read(|s| Ok(s.image_positions()?.generation))?;
            return Ok((generation, Default::default()));
        };
        let handle = core.receipts.handle.clone();
        let mut slot = handle.lock().expect("receipt reader");
        if slot.is_none() {
            let mut reader = store.reader()?;
            let generation = reader.read(|s| Ok(s.image_positions()?.generation))?;
            *slot = Some(Self {
                roles: SpaceRoles::new(store.members()),
                generation,
                index: ReceiptIndex::default(),
                clock_lead_ms: 60_000,
                pending: core.receipts.pending.clone(),
                reader: Some(reader),
            });
        }
        let generation = slot.as_ref().unwrap().generation;
        drop(slot);
        Ok((generation, handle))
    }

    pub(crate) fn query_in(
        &mut self,
        store: &Store,
        key: Retry,
        authority: &crate::lifecycle::chain::Verified,
    ) -> HostResult<crate::protocol::SettledState> {
        store.read(|s| Ok(self.query_snapshot(s, key, authority)))?
    }

    /// Reports the event as admitted until [`Self::settled`] or a restart.
    pub(crate) fn wait(&self, key: Retry) {
        self.pending.lock().expect("outcome admissions").insert(key);
    }

    pub(crate) fn settled(&self, key: &Retry) {
        self.pending.lock().expect("outcome admissions").remove(key);
    }

    /// Finds the target and receipt of an event by its 32-byte identifier, for
    /// the host and before any delivery check.
    pub(crate) fn recorded(
        &mut self,
        store: &Store,
        principal: PrincipalId,
        event: [u8; 32],
    ) -> HostResult<Option<(Vec<u8>, call::Outcome)>> {
        let key = |target| Retry {
            principal: principal.0,
            event,
            target,
        };
        let keys = key([0; 32])..=key([u8::MAX; 32]);
        let event = store.read(|s| Ok(self.index.lookup_in(s, self.generation, keys)))??;
        Ok(event.and_then(|event| match event.outcome {
            EventOutcome::Invocation { receipt, .. } => Some((event.target, *receipt)),
            _ => None,
        }))
    }

    /// Shares live authority and admissions with an independent history cursor.
    pub(crate) fn for_reader(&self) -> Self {
        Self {
            roles: self.roles.clone(),
            generation: self.generation,
            index: ReceiptIndex::default(),
            clock_lead_ms: self.clock_lead_ms,
            pending: self.pending.clone(),
            reader: None,
        }
    }

    fn query_snapshot(
        &mut self,
        s: &binding::Snapshot<'_>,
        key: Retry,
        authority: &crate::lifecycle::chain::Verified,
    ) -> HostResult<crate::protocol::SettledState> {
        use crate::protocol::SettledState;
        let pending = self
            .pending
            .lock()
            .expect("outcome admissions")
            .contains(&key);
        if let Some(event) = self.index.lookup(s, self.generation, key)? {
            let EventOutcome::Invocation { mut receipt, .. } = event.outcome else {
                return Err(binding::Error::Format("Missing invocation receipt").into());
            };
            self.deliver_snapshot(s, key, authority, &event.target, &mut receipt)?;
            return Ok(SettledState::Found((*receipt).into()));
        }
        Ok(if pending {
            SettledState::Admitted
        } else {
            SettledState::NotRecorded {
                trimmed_before_ms: self.trimmed_before_ms(),
            }
        })
    }

    /// Distinguishes a miss from an ordinary invocation before searching private journals.
    pub(crate) fn missing_before(
        &mut self,
        s: &binding::Snapshot<'_>,
        key: Retry,
    ) -> HostResult<Option<i64>> {
        if self
            .pending
            .lock()
            .expect("outcome admissions")
            .contains(&key)
            || self.index.lookup(s, self.generation, key)?.is_some()
        {
            return Ok(None);
        }
        Ok(Some(self.trimmed_before_ms()))
    }

    fn trimmed_before_ms(&self) -> i64 {
        if self.index.floor <= 1 {
            0
        } else {
            // CALL-18 speaks in client creation times, which may lead
            // the server clock by the configured admission tolerance.
            self.index
                .retained_from_ms
                .saturating_add_unsigned(self.clock_lead_ms)
                .saturating_add(1)
        }
    }

    pub(crate) fn deliver_snapshot<R: call::Redact>(
        &self,
        s: &binding::Snapshot<'_>,
        key: Retry,
        authority: &crate::lifecycle::chain::Verified,
        target_bytes: &[u8],
        receipt: &mut call::Outcome<R>,
    ) -> HostResult<std::ops::RangeInclusive<u64>> {
        let instance = target_bytes
            .first_chunk()
            .ok_or(binding::Error::Format("Invalid event target"))?;
        if target_bytes
            == (commonfabric_core_store::events::EventTarget {
                instance: *instance,
                handler: EDIT,
                owning_row: None,
            })
            .encode()
        {
            hide_version(receipt);
        }
        receipt.event = Some(key.event.to_vec());
        check_delivery(
            s,
            &self.roles,
            (authority.access_principal(), Some(authority)),
            *instance,
            receipt,
            None,
        )
    }

    pub(crate) fn deliver<R: call::Redact>(
        &mut self,
        authority: &crate::lifecycle::chain::Verified,
        instance: [u8; 32],
        receipt: &mut call::Outcome<R>,
    ) -> HostResult<()> {
        let reader = self
            .reader
            .as_mut()
            .ok_or("Missing dedicated receipt reader")?;
        reader
            .read(|s| {
                Ok(check_delivery(
                    s,
                    &self.roles,
                    (authority.access_principal(), Some(authority)),
                    instance,
                    receipt,
                    None,
                ))
            })?
            .map(|_| ())
    }

    /// Whether nothing can hide the outcome of `event` when it is delivered.
    pub(crate) fn always_shown(&self, store: &Store, event: &EventMessage) -> HostResult<bool> {
        always_shown(store, event)
    }

    /// The calling space has already checked the target of the recorded call.
    pub(crate) fn call_always_shown(&self, store: &Store, instance: [u8; 32]) -> HostResult<bool> {
        instance_always_shown(store, Id::from_bytes(instance))
    }

    pub(crate) fn deliver_in<R: call::Redact>(
        &self,
        store: &Store,
        authority: &crate::lifecycle::chain::Verified,
        instance: [u8; 32],
        receipt: &mut call::Outcome<R>,
        plans: Option<&SpacePlans>,
    ) -> HostResult<()> {
        store
            .read(|s| {
                Ok(check_delivery(
                    s,
                    &self.roles,
                    (authority.access_principal(), Some(authority)),
                    instance,
                    receipt,
                    plans,
                ))
            })?
            .map(|_| ())
    }

    /// Filters a receipt for a person whose event ran without their session, or for
    /// a limited session that made the event.
    pub(crate) fn deliver_to<R: call::Redact>(
        &self,
        store: &Store,
        (actor, session): (PrincipalId, Option<&crate::lifecycle::chain::Verified>),
        target: &[u8],
        receipt: &mut call::Outcome<R>,
    ) -> HostResult<()> {
        let instance = *target
            .first_chunk()
            .ok_or(binding::Error::Format("Invalid event target"))?;
        store
            .read(|s| {
                Ok(check_delivery(
                    s,
                    &self.roles,
                    (actor, session),
                    instance,
                    receipt,
                    None,
                ))
            })?
            .map(|_| ())
    }
}

/// Only the checked field stream may disclose a text version. The logged
/// receipt retains it for reconnecting authors.
pub(crate) fn hide_version<R: call::Redact>(receipt: &mut call::Outcome<R>) {
    if let Disposition::Committed { result, .. } = &mut receipt.disposition {
        *result = Shown::Value(Stored::Unit);
    }
}

/// Resolves the verified executable plan that declares `key.relation` for a row of
/// `instance`. Prefer the plan that the instance runs when it belongs to
/// `key.lineage`, then scan the distinct installed plans of that lineage so bundled
/// patterns sharing a lineage (for example Planner and Poll) never shadow each
/// other's relations.
pub(crate) fn plan_for_row(
    snapshot: &binding::Snapshot<'_>,
    key: RelationKey,
    instance: Id,
) -> binding::Result<Option<(PlanHash, ExecutablePlan)>> {
    let found = row_plan(snapshot, key, instance, None)?;
    Ok(found.map(|(hash, plan)| (hash, plan.into_owned())))
}

fn row_plan(
    snapshot: &binding::Snapshot<'_>,
    key: RelationKey,
    instance: Id,
    plans: Option<&SpacePlans>,
) -> binding::Result<Option<(PlanHash, Declared)>> {
    use std::ops::ControlFlow::{self, Break, Continue};
    let load = |hash: PlanHash| -> binding::Result<ControlFlow<Option<(PlanHash, Declared)>>> {
        let Some(bytes) = snapshot.plan_bytes(hash)? else {
            return Ok(Continue(()));
        };
        // Match the snapshot bytes as well as the store key before sharing
        // the verified executable with receipt visibility checks.
        let plan = match plans {
            Some(plans) => plans.declared_in_snapshot(hash, &bytes),
            None => declared(hash, &bytes),
        };
        Ok(match plan {
            // This build cannot tell what the plan declares. Another plan can
            // declare the relation with looser labels.
            None => Break(None),
            Some(plan)
                if plan.header.lineage == key.lineage
                    && plan.relations.contains_key(&key.relation) =>
            {
                Break(Some((hash, plan)))
            }
            Some(_) => Continue(()),
        })
    };
    if let Some(installed) = snapshot.instance(instance)?
        && installed.lineage == key.lineage
        && let Break(found) = load(installed.plan)?
    {
        return Ok(found);
    }
    for hash in snapshot.instance_plans(key.lineage)? {
        if let Break(found) = load(hash)? {
            return Ok(found);
        }
    }
    Ok(None)
}

/// The authenticated viewer and session constraints for a direct row read.
pub(crate) struct RowAccess<'a> {
    pub actor: PrincipalId,
    pub role: Role,
    pub authority: Option<&'a crate::lifecycle::chain::Verified>,
}

impl RowAccess<'_> {
    /// Returns the observable label for a row or one stored field, as a page of the
    /// instance that has the row gives it. Only the selected value can supply evidence
    /// for its integrity requirement.
    pub(crate) fn effective(
        &self,
        snapshot: &binding::Snapshot<'_>,
        labels: &mut LabelStore,
        (key, instance): (RelationKey, Option<Id>),
        row: &Row,
        (hash, plan): (PlanHash, &ExecutablePlan),
        field: Option<FieldId>,
    ) -> Option<Label> {
        use commonfabric_core_exec::space_instance::{RowViewer, sender_may_read_row};
        use commonfabric_core_kernel::{Clearance, make_principal};
        use commonfabric_core_store::labels::LabelPosition;

        let now = crate::lifecycle::now() / 1000;
        if plan.header.lineage != key.lineage
            || row.expiry.is_some_and(|t| t.0 < 0 || (t.0 as u64) < now)
        {
            return None;
        }
        let relation = plan.relations.get(&key.relation)?;
        let name = subject(self.actor);
        let facts = [Atom::User(name.clone())];
        let principal = make_principal(now, &facts);
        let mut label = Label::default();
        let mut stored = |position| {
            let timed = labels.row_label(snapshot, key, row, position).ok()?;
            let shape = labels.dictionary().resolve(&timed).ok()?;
            shape.exchange_units().is_empty().then(|| Label {
                confidentiality: shape.confidentiality().to_vec(),
                integrity: shape.integrity().to_vec(),
            })
        };
        let mut floor = vec![];
        let column = match field {
            Some(id) => Some(relation.fields.get(&id)?),
            None => None,
        };
        for position in [
            LabelPosition::RowExistence,
            LabelPosition::RowDeclared,
            LabelPosition::RowLink,
        ] {
            let component = stored(position)?;
            if position == LabelPosition::RowExistence {
                label.integrity = component.integrity;
            }
            label.confidentiality.extend(component.confidentiality);
        }
        if let Some((id, column)) = field.zip(column) {
            let value = stored(if row.field_labels.contains_key(&id.0) {
                LabelPosition::Field(id.0)
            } else {
                LabelPosition::RowDerived
            })?;
            label.integrity = value.integrity;
            label.confidentiality.extend(value.confidentiality);
            if row.reference_labels.contains_key(&id.0) {
                label
                    .confidentiality
                    .extend(stored(LabelPosition::RefLink(id.0))?.confidentiality);
            }
            if let Some(policy) = column.ty.requires_integrity {
                floor = integrity_floor(&plan.policies.get(&policy)?.integrity, &name).ok()?;
                if floor.is_empty() {
                    return None;
                }
            }
        }
        // Somebody who may read no field of a list cannot look up its rows either.
        let content = relation
            .policies
            .declared_floor
            .filter(|_| column.is_none());
        let rules = relation.reader_rules(column).chain(content);
        let rules = rules.map(|id| plan.policies.get(&id));
        let rules = rules.collect::<Option<Vec<_>>>()?;
        let (roles, ends) = Self::roles(snapshot, labels, instance, (hash, plan), &rules)?;
        let roles = inputs::people(roles);
        let end = ends.values().min().map(|&end| u64::try_from(end));
        let end = end.transpose().ok()?;
        let mut lasting = roles.clone();
        lasting.extend(ends.into_keys().map(|role| (role, vec![])));
        let limit = self.authority.and_then(|a| a.limit_as(self.actor));
        let clearance = Clearance::new(&principal, &floor, labels.position(), limit.as_ref());
        let role = self.authority.map_or(self.role, |a| self.role.min(a.cap()));
        let allowed = |roles, end: Option<u64>| {
            let mut label = label.clone();
            for rule in &rules {
                let readers = audience(rule, &name, roles).ok()?;
                label.confidentiality.extend(readers.confidentiality);
            }
            let end = end.map(|end| vec![Atom::Expires(end)]);
            label.confidentiality.extend(end);
            let shape = FactoredLabel::try_from(label.clone()).ok()?;
            let viewer = RowViewer {
                user: &name,
                clearance: &clearance,
            };
            sender_may_read_row(role, viewer, &shape).then_some(label)
        };
        // Who needs a role that ends can read the row until then, and the label says so.
        // Everybody else can read it without that role.
        allowed(&lasting, None).or_else(|| allowed(&roles, Some(end?)))
    }

    /// The people of the roles that these rules name in the instance, and the last
    /// second of each role that expires.
    fn roles(
        snapshot: &binding::Snapshot<'_>,
        labels: &mut LabelStore,
        instance: Option<Id>,
        (hash, plan): (PlanHash, &ExecutablePlan),
        rules: &[&PolicyDef],
    ) -> Option<(inputs::Roles, BTreeMap<InputId, i64>)> {
        use commonfabric_core_exec::space_instance::following::executable_bytes;

        if !rules.iter().any(|rule| inputs::names_role(rule)) {
            return Some(Default::default());
        }
        let instance = snapshot.instance(instance?).ok()??;
        // Only the plan that an instance runs says who has its roles now.
        if instance.plan != hash {
            return None;
        }
        let bindings = snapshot.bindings(instance.id).ok()?;
        let plan_of = |hash| {
            let bytes = executable_bytes(snapshot, hash)?;
            Ok(bytes.and_then(|bytes| declared(hash, &bytes)))
        };
        let roles = inputs::instance_roles(
            snapshot,
            labels,
            (instance.id, &bindings),
            (hash, plan),
            rules,
            plan_of,
            |_| {},
        );
        roles.ok()
    }
}

/// What an outcome tells of the event's own handler and of a verb that it called.
/// The caller may know it only if they may know both.
pub(crate) fn joined(
    own: Option<ObservationLabel>,
    called: Option<ObservationLabel>,
) -> Option<ObservationLabel> {
    let mut own = own?;
    own.with_call(&called?);
    Some(own)
}

/// What the caller learns with an outcome that has this label. `None` if they
/// may not know it.
pub(crate) fn observed(
    labels: &mut commonfabric_core_kernel::LabelDictionary,
    viewer: &commonfabric_core_kernel::Clearance,
    label: &commonfabric_core_kernel::TimedLabel,
) -> Option<ObservationLabel> {
    let shown = labels.can_access_id(viewer, label) == Ok(true);
    let label = shown.then(|| labels.resolve(label).ok())??;
    let label = crate::directory::application::portable(label)?;
    Some(ObservationLabel { id: 0, label })
}

/// What a session with a limit is told of an event, whose handler reads all that the
/// person may read (CALL-15, CALL-16). A session without a limit has none.
pub(crate) fn told(
    policy: &BrowserPolicy,
    limit: Option<ReadLimit>,
    session: &BrowserSession,
    labels: &commonfabric_core_kernel::LabelDictionary,
) -> Result<Option<commonfabric_core_kernel::Clearance>, commonfabric_core_exec::Refusal> {
    if limit.is_none() {
        return Ok(None);
    }
    let mut limited = policy.clone();
    limited.access.limit = limit;
    let (_, display) = limited.session(session, 0, labels)?;
    Ok(Some(display))
}

/// Whether nothing can hide the outcome of an event from its sender when it is
/// delivered (CALL-16).
fn always_shown(store: &Store, event: &EventMessage) -> HostResult<bool> {
    let instance = Id::from_bytes(event.instance.as_slice().try_into()?);
    Ok(event.outcome_target().is_some() && instance_always_shown(store, instance)?)
}

fn instance_always_shown(store: &Store, instance: Id) -> HostResult<bool> {
    Ok(store.read(|s| s.instance_label(instance))?.is_none())
}

/// Applies the current instance and row ceilings to the observations that
/// survived execution. A removed reference cannot confer a name on a session.
fn check_delivery<R: call::Redact>(
    snapshot: &binding::Snapshot<'_>,
    roles: &SpaceRoles,
    (actor, authority): (PrincipalId, Option<&crate::lifecycle::chain::Verified>),
    instance: [u8; 32],
    receipt: &mut call::Outcome<R>,
    plans: Option<&SpacePlans>,
) -> HostResult<std::ops::RangeInclusive<u64>> {
    let observation = receipt.observation.take();
    let mut labels = LabelStore::load(snapshot)?;
    let now = crate::lifecycle::now() / 1000;
    // A branch lookup can wait for the writer after this snapshot closes.
    // Carry the interval over which these time checks remain valid.
    let through = std::cell::Cell::new(u64::MAX);
    let limit = |last: u64| {
        if last >= now {
            through.set(through.get().min(last));
        }
    };
    let observe = |clauses: &[commonfabric_core_kernel::Clause]| {
        for atom in clauses.iter().flatten() {
            if let Atom::Expires(last) = atom {
                limit(*last);
            }
        }
    };
    let policy = BrowserPolicy {
        access: commonfabric_core_exec::cfc::Stored {
            limit: authority.and_then(|authority| authority.limit_as(actor)),
            ..Default::default()
        },
        time: now,
        position: labels.position(),
        ..Default::default()
    };
    let (_, viewer) = checked(policy.session(
        &BrowserSession {
            principal: subject(actor),
            id: vec![],
        },
        0,
        labels.dictionary(),
    ))?;
    let instance = Id::from_bytes(instance);
    let Some(installed) = snapshot.instance(instance)? else {
        receipt.withhold();
        return Ok(now..=through.get());
    };
    let allows = |label: &FactoredLabel| {
        observe(label.confidentiality());
        for unit in label.exchange_units() {
            for clauses in unit.components() {
                observe(clauses);
            }
        }
        viewer.allows(label)
    };
    // An outcome with no label is governed by the space (D38, CALL-16).
    if !authority.is_none_or(|authority| authority.admits_space(roles))
        || snapshot.instance_label(instance)?.is_some_and(|class| {
            !labels
                .label(class)
                .and_then(|label| labels.dictionary().resolve(label).ok())
                .is_some_and(allows)
        })
    {
        receipt.withhold();
        return Ok(now..=through.get());
    }
    let decision = observation.as_ref().and_then(|o| o.disposition_label());
    let label = observation
        .as_ref()
        .map(|o| o.label.clone())
        .unwrap_or_default();
    // A grant to read a Home gives no role for the sender's event
    // (IDENT-24). Each part of the receipt goes to the sender.
    let readable =
        |label: &Label| FactoredLabel::try_from(label.clone()).is_ok_and(|shape| allows(&shape));
    // Even the class can disclose the result of a private comparison.
    if !readable(decision.as_ref().unwrap_or(&label)) {
        receipt.withhold();
        return Ok(now..=through.get());
    }
    let show_result = decision.is_none() || readable(&label);
    // An ID alone stands for the row that has it, in whichever relation.
    let mut visible_in = |id: &[u8; 32], relation: Option<RelationKey>| -> HostResult<bool> {
        for key in snapshot.relations() {
            if relation.is_some_and(|relation| relation != key) {
                continue;
            }
            let Some(row) = snapshot.get(key, id)? else {
                continue;
            };
            if row.partition != 0
                && ((row.owner != actor.0
                    && row.owner
                        != commonfabric_core_ir::bundle::content_hash(
                            &[*instance.as_bytes(), actor.0].concat(),
                        ))
                    || row.partition != partition(actor))
            {
                return Ok(false);
            }
            // A shared row names its instance as the owner. A person's own row and a
            // row of a configured installation belong to the event's instance.
            let owner = Id::from_bytes(row.owner);
            let owned = row.partition == 0 && snapshot.instance(owner)?.is_some();
            let place = if owned { owner } else { instance };
            let Some((hash, plan)) = row_plan(snapshot, key, place, plans)? else {
                return Ok(false);
            };
            let Some(viewer_role) = role(actor, roles) else {
                return Ok(false);
            };
            let access = RowAccess {
                actor,
                role: viewer_role,
                authority,
            };
            return Ok(access
                .effective(
                    snapshot,
                    &mut labels,
                    (key, Some(place)),
                    &row,
                    (hash, &plan),
                    None,
                )
                .is_some_and(|label| {
                    observe(&label.confidentiality);
                    if let Some(expiry) = row.expiry {
                        limit(expiry.0 as u64);
                    }
                    true
                }));
        }
        Ok(false)
    };
    // CALL-31. A caller who may not read the row does not learn that the event
    // lost a value there. One row per field is enough to name it.
    let mut kept = BTreeSet::new();
    let mut not_kept = vec![];
    for lost in std::mem::take(&mut receipt.not_kept) {
        if let NotKept::Field {
            plan,
            relation,
            field,
            row,
        } = &lost
            && !kept.contains(&(*plan, *relation, *field))
            && visible_in(
                row,
                Some(RelationKey {
                    lineage: installed.lineage,
                    relation: RelationId(*relation),
                }),
            )?
        {
            kept.insert((*plan, *relation, *field));
            not_kept.push(lost);
        }
    }
    receipt.not_kept = not_kept;
    let mut visible = |id: &[u8; 32]| visible_in(id, None);
    match &mut receipt.disposition {
        Disposition::Committed { minted, result, .. } => {
            let mut keep = Vec::new();
            for row in std::mem::take(minted) {
                if visible(&row.id)? {
                    keep.push(row);
                }
            }
            *minted = keep;
            if let Shown::Value(value) = result
                && (!show_result || !references_visible(value, &mut visible)?)
            {
                *result = Shown::Withheld;
            }
        }
        Disposition::Refused { reason } if matches!(reason.detail(), Some(call::Detail::Row(id)) if !visible(id)?) =>
        {
            *reason = reason.without_detail();
        }
        _ => {}
    }
    if let Some(authority) = authority {
        let shown = match receipt.disposition {
            Disposition::Committed {
                result: Shown::Value(_),
                ..
            } => label,
            _ => decision.unwrap_or(label),
        };
        authority.bind_observation(receipt, shown);
    }
    Ok(now..=through.get())
}

fn references_visible(
    value: &Stored,
    visible: &mut impl FnMut(&[u8; 32]) -> HostResult<bool>,
) -> HostResult<bool> {
    match value {
        Stored::Ref(id) => return visible(id),
        Stored::Record(fields) => {
            for item in fields.values() {
                if !references_visible(item, visible)? {
                    return Ok(false);
                }
            }
        }
        Stored::Array(items) => {
            for item in items.iter().flatten() {
                if !references_visible(item, visible)? {
                    return Ok(false);
                }
            }
        }
        Stored::Union(_, Some(inner)) => return references_visible(inner, visible),
        _ => {}
    }
    Ok(true)
}
