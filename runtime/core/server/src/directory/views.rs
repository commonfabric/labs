//! The reserved instance uses the ordinary structural description, row
//! projection and edit order. The member list is readable at reader clearance.

use commonfabric_core_abi::{
    describe::{Callable, Described, Export, ExportKind, Field, Type},
    resolve::{Kind, Resolved},
    space::projection,
};
use commonfabric_core_address::{Address, Entity};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    client::views::{self, Image, Output, Row},
    space_instance::{
        ChangeCause, RUNTIME_UPDATE_STATEMENTS, Role, SPACE_VERBS, SPACE_VIEWS, SpaceVerbId,
        Subject, following, requests,
    },
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::Id,
    plan::{LineageId, PlanHash, SubPlanTarget, ViewId, WorkCounts},
};
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_store::schema::Value;

use super::create::Live;
use crate::http::socket::Request;
use crate::plans::verified::PlanAsset;
use crate::protocol::{Dictionaries, Positions, ReadOptions, SubscribeMessage, ViewWindow};

pub(super) const LINEAGE: LineageId = LineageId(*b"commonfabric-space-instance-v001");

pub(super) fn plan() -> PlanHash {
    PlanHash(content_hash(
        b"cf-space/v1:me,space,members,changes,invitation,invitations,redemptions,lineages,instances,history,branches,names,row,delegations,publications,releases,follows,requests,runtimeUpdateStatements;grant,revoke,leave,delete,invite,recover,withdraw,redeem,instantiate,bind,remove,forget,branch,merge,discard,undo,name,unname,record-delegation,revoke-delegation,publish,retract,deprecate,hand-over,follow,unfollow,apply,claim-request,renew-request,report-request,settle-request,cancel-request,remove-request,runtime-updates",
    ))
}

fn fields(columns: &[(&str, &str)]) -> Type {
    Type::Record(
        columns
            .iter()
            .enumerate()
            .map(|(i, &(name, ty))| Field {
                id: i as u32 + 1,
                name: name.trim_end_matches('?').into(),
                optional: name.ends_with('?'),
                label: "public".into(),
                ty: if ty == "array" {
                    Type::Array(Box::new(Type::Scalar("bytes".into())))
                } else {
                    Type::Scalar(ty.into())
                },
            })
            .collect(),
    )
}

fn columns(view: u32) -> Option<&'static [(&'static str, &'static str)]> {
    Some(match view {
        1 => &[
            ("role", "enum"),
            ("fromOwnEntry", "bool"),
            ("entryId?", "bytes"),
        ],
        12 => &[("name", "text"), ("entity", "bytes")],
        13 => &[("row", "record")],
        14 => &[
            ("id", "bytes"),
            ("delegate", "bytes"),
            ("delegation", "bytes"),
            ("revoked", "bool"),
        ],
        2 => &[
            ("space", "bytes"),
            ("root?", "bytes"),
            ("createdAtMs", "int"),
            ("generation", "int"),
        ],
        3 => &[("subject", "bytes"), ("role", "enum"), ("entryId", "bytes")],
        4 => &[
            ("at", "int"),
            ("by", "bytes"),
            ("subject", "bytes"),
            ("before?", "enum"),
            ("after?", "enum"),
            ("cause", "enum"),
            ("evidenceDigest?", "bytes"),
            ("surface?", "enum"),
            ("pattern?", "bytes"),
        ],
        5 => &[
            ("note", "bytes"),
            ("role", "enum"),
            ("expiresAtMs", "int"),
            ("issuer", "bytes"),
            ("rootLineage?", "bytes"),
            ("spaceName?", "bytes"),
            ("inviterName?", "bytes"),
        ],
        6 => &[
            ("id", "bytes"),
            ("state", "enum"),
            ("remainingUses", "int"),
            ("role", "enum"),
            ("addressee?", "bytes"),
            ("note", "bytes"),
            ("expiresAtMs", "int"),
            ("issuer", "bytes"),
            ("createdAt", "int"),
            ("withdrawnAt?", "int"),
            ("spaceName?", "bytes"),
            ("inviterName?", "bytes"),
        ],
        7 => &[
            ("invitation", "bytes"),
            ("principal", "bytes"),
            ("role", "enum"),
            ("position", "int"),
            ("redeemedAtMs", "int"),
        ],
        8 => &[
            ("lineage", "bytes"),
            ("planHash", "bytes"),
            ("revision", "int"),
            ("hasBundle", "bool"),
            ("bundleId?", "bytes"),
            ("succession", "bytes"),
            ("lockHash?", "bytes"),
            ("subplans?", "bytes"),
            ("reachDifference?", "text"),
            ("neverRelax?", "bool"),
        ],
        9 => &[
            ("instance", "bytes"),
            ("lineage", "bytes"),
            ("owningRow?", "bytes"),
            ("createdBy", "bytes"),
            ("createdAt", "int"),
            ("root", "bool"),
            ("delegate?", "bytes"),
        ],
        10 => &[("position", "int"), ("timeMs", "int")],
        11 => &[
            ("branch", "bytes"),
            ("base", "int"),
            ("createdBy", "bytes"),
            ("events", "int"),
            ("effects", "int"),
        ],
        18 => requests::VIEW.2,
        19 => &[("lineage", "bytes"), ("neverRelax", "bool")],
        _ => following::VIEWS.iter().find(|v| v.0 == view)?.2,
    })
}

fn structural_export(id: u32, name: &str, kind: ExportKind) -> Export {
    Export {
        id,
        name: name.into(),
        kind,
        description: None,
        parameters: vec![],
        rows: None,
        event: None,
        result: None,
        effects: vec![],
        requirements: vec![],
        needs_person: false,
        callable: None,
        work: WorkCounts {
            rows_returned: kind == ExportKind::View,
            changes_since_read: false,
            relations_scanned: Default::default(),
            reference_hops: 0,
            other_spaces: 0,
            first_result_round_trips: 1,
        },
    }
}

fn export(id: u32, name: &str, kind: ExportKind) -> Export {
    let mut export = structural_export(id, name, kind);
    export.description = Some(
        match name {
            "me" => "Your effective role and personal membership entry.",
            "names" => "The current names and their permanent targets.",
            "row" => "Read the visible fields of a previously received row.",
            "name" => "Bind a name to a readable target.",
            "unname" => "Release a name.",
            "invite" => "Issue the reviewed invitation.",
            "redeem" => "Join using an invitation.",
            "recover" => "Restore retained state to this point.",
            "undo" => "Reverse the changes still owned by an event.",
            "merge" => "Replay the branch inputs in order.",
            _ => return export,
        }
        .into(),
    );
    export
}

/// SPACE-21: What is read from `members` is labeled with the space, as data
/// written with no label is — public when `everyone` has `reader` or higher,
/// and confidential to the space's readers otherwise.
pub(super) fn members_label(live: &Live) -> Label {
    let mut readers = Vec::new();
    for (subject, role) in live.core.queue_roles() {
        if role.can_read() {
            match subject {
                Subject::Group(_) => {}
                Subject::Everyone => return Label::default(),
                Subject::Principal(id) => {
                    readers.push(Atom::User(crate::auth::did(&id.0)));
                }
            }
        }
    }
    Label {
        confidentiality: vec![readers],
        integrity: vec![],
    }
}

/// The label of what the space governs because it has none of its own (D38).
/// A viewer who is no reader, such as a `sender`, is told only that it may
/// see what it is shown (SHARE-15).
pub(super) fn space_label(live: &Live, peer: &super::Peer) -> Label {
    if peer.read_access(live).is_some_and(Role::can_read) {
        return members_label(live);
    }
    Label {
        confidentiality: vec![vec![Atom::User(peer.verified.issuer().to_string())]],
        integrity: vec![],
    }
}

pub(super) fn describe(request_id: u32, role: Role, peer: &super::Peer, live: &Live) -> Described {
    let space = live.core.space_id();
    let home = peer.session.principal.0 == space && peer.verified.owner_metadata();
    // A read delegation alone covers rows, and of the space's own views only
    // `row` and the two that need no role.
    let direct = peer.direct_read(live).is_some();
    let mut exports = Vec::new();
    for (index, name) in SPACE_VIEWS.iter().enumerate() {
        let id = index as u32 + 1;
        let Some(cols) = columns(id) else {
            continue;
        };
        if id == 14 && !home
            || !direct && !matches!(id, 5 | 13 | 16)
            || !role.can_read() && !matches!(id, 1 | 13)
            || (id == 3 && !peer.verified.admits_label(&members_label(live)))
            || (matches!(id, 4 | 6..=11) && (!role.is_owner() || !peer.verified.owner_metadata()))
            || (id == 5 && (peer.session.acts_for || !peer.verified.owner_metadata()))
        {
            continue;
        }
        let mut e = export(id, name, ExportKind::View);
        if id == 5 {
            e.kind = ExportKind::Query;
            if let Type::Record(params) = fields(&[("id", "bytes"), ("secret?", "bytes")]) {
                e.parameters = params;
            }
        }
        if id == 13 {
            e.kind = ExportKind::Query;
            if let Type::Record(params) = fields(&[("reference", "bytes")]) {
                e.parameters = params;
            }
        }
        e.rows = Some(fields(cols));
        exports.push(e);
    }
    for (name, verb) in SPACE_VERBS {
        use SpaceVerbId::*;
        if matches!(verb, RecordDelegation | RevokeDelegation) && !home
            || !role.can_read() && (!matches!(verb, Leave | Redeem) || !peer.permits(verb))
        {
            continue;
        }
        let mut e = export(verb as u32, name, ExportKind::Verb);
        e.needs_person = verb.reviewed();
        e.event = Some(fields(match verb {
            Grant => &[("subject", "bytes"), ("role", "enum")],
            Revoke => &[("subject", "bytes")],
            Delete => &[("space", "bytes"), ("onlyIfUnshared?", "bool")],
            Invite => &[
                ("id", "bytes"),
                ("role", "enum"),
                ("addressee?", "bytes"),
                ("uses", "int"),
                ("expiresAtMs", "int"),
                ("note", "bytes"),
                ("secret?", "bytes"),
                ("spaceName?", "bytes"),
                ("inviterName?", "bytes"),
            ],
            Withdraw => &[("id", "bytes")],
            Redeem => &[("id", "bytes"), ("secret?", "bytes")],
            Instantiate => &[
                ("lineage", "bytes"),
                ("bindings", "record"),
                ("root", "bool"),
                ("initial?", "bytes"),
                ("purpose?", "enum"),
            ],
            Bind => &[
                ("instance", "bytes"),
                ("input", "int"),
                ("binding", "value"),
            ],
            Remove => &[("instance", "bytes")],
            Forget => &[("lineage", "bytes")],
            RuntimeUpdates => &[("lineage", "bytes"), ("neverRelax", "bool")],
            Recover | Branch => &[("position", "bytes")],
            Merge | Discard => &[("branch", "bytes")],
            Undo => &[("event", "bytes"), ("sender?", "bytes")],
            Leave => &[],
            Name => &[("name", "text"), ("entity", "bytes")],
            Unname => &[("name", "text")],
            RecordDelegation => &[("delegation", "bytes")],
            RevokeDelegation => &[("revocation", "bytes")],
        }));
        e.result = Some(match verb {
            Redeem => fields(&[("role", "enum"), ("root?", "ref")]),
            Undo => fields(&[
                ("batch", "bytes"),
                ("restored", "array"),
                ("skipped", "array"),
            ]),
            Recover => fields(&[
                ("batch", "bytes"),
                ("restored", "int"),
                ("removed", "int"),
                ("expired", "array"),
                ("target", "bytes"),
            ]),
            Branch | Instantiate => Type::Scalar("bytes".into()),
            _ => Type::Scalar("unit".into()),
        });
        let required = required_role(verb);
        if required == Role::Owner {
            e.requirements.push("owner".into());
        }
        if required == Role::Writer {
            e.requirements.push("writer".into());
        }
        if commonfabric_core_abi::space::reviewed_verb(verb as u32).is_some() {
            e.requirements.push("review".into());
        }
        e.callable = Some(if role >= required && peer.permits(verb) {
            Callable::AtCommit
        } else {
            Callable::DoesNotMeet
        });
        exports.push(e);
    }
    for &(id, name, cols) in following::VIEWS {
        if id != 16 && !(role.is_owner() && peer.verified.owner_metadata()) {
            continue;
        }
        let mut e = export(id, name, ExportKind::View);
        if id == 16
            && let Type::Record(params) = fields(&[("lineage", "bytes")])
        {
            e.parameters = params;
        }
        e.rows = Some(fields(cols));
        exports.push(e);
    }
    if direct && role.can_read() {
        if peer.verified.admits_label(&members_label(live)) {
            let (id, name) = RUNTIME_UPDATE_STATEMENTS;
            let mut view = export(id, name, ExportKind::View);
            view.rows = Some(fields(
                columns(id).expect("runtime update statement columns"),
            ));
            exports.push(view);
        }
        // Everybody has their own requests here, and only those.
        let (id, name, cols) = requests::VIEW;
        let mut view = export(id, name, ExportKind::View);
        if let Type::Record(params) = fields(&[("all?", "bool"), ("includeRemoved?", "bool")]) {
            view.parameters = params;
        }
        view.rows = Some(fields(cols));
        exports.push(view);
        for &(name, verb, cols) in requests::VERBS {
            let mut e = export(verb as u32, name, ExportKind::Verb);
            e.event = Some(fields(cols));
            // The request, so that a later look at the outcome finds its labels.
            e.result = Some(Type::Scalar("bytes".into()));
            e.callable = Some(if peer.verified.permits(LINEAGE.0, name) {
                Callable::AtCommit
            } else {
                Callable::DoesNotMeet
            });
            exports.push(e);
        }
    }
    if role.can_read() {
        for &(name, verb, cols) in following::VERBS {
            let mut e = export(verb as u32, name, ExportKind::Verb);
            e.event = Some(fields(cols));
            e.result = Some(if verb == following::Verb::Follow {
                Type::Optional(Box::new(Type::Scalar("bytes".into())))
            } else {
                Type::Scalar("unit".into())
            });
            e.requirements.push("owner".into());
            e.callable = Some(if role.is_owner() && peer.permits_follow(name) {
                Callable::AtCommit
            } else {
                Callable::DoesNotMeet
            });
            exports.push(e);
        }
    }
    Described {
        origins: None,
        existence: None,
        seq: 1,
        request_id,
        lineage: LINEAGE,
        plan_hash: plan(),
        system: false,
        indexes: vec![],
        exports,
    }
}

pub(super) fn required_role(verb: SpaceVerbId) -> Role {
    use SpaceVerbId::*;
    match verb {
        Leave | Redeem => Role::Sender,
        Instantiate | Bind | Remove | Undo | Name => Role::Writer,
        Unname => Role::Reader,
        _ => Role::Owner,
    }
}

pub(super) struct InstancePlan {
    pub existence: commonfabric_core_kernel::Label,
    pub ui: Option<super::application::Ui>,
    pub hash: PlanHash,
    pub plan: std::sync::Arc<PlanAsset>,
    pub lock: Option<Vec<u8>>,
    pub branch: Option<(
        commonfabric_core_exec::space_instance::BranchView,
        super::branch::Image,
    )>,
}

/// The code that an instance names, before this build has checked it.
struct Located {
    row: commonfabric_core_store::instances::Instance,
    existence: Label,
    hash: PlanHash,
    bytes: Vec<u8>,
    lock: Option<Vec<u8>>,
    /// Whether another pattern created the instance, so that it has a plan of
    /// its own.
    linked: bool,
    branch: Option<(
        commonfabric_core_exec::space_instance::BranchView,
        super::branch::Image,
    )>,
}

impl Located {
    /// Verifies the plan with its imports. A branch brings the ones that the
    /// store may lack.
    fn plan(&self, live: &Live) -> crate::HostResult<Option<std::sync::Arc<PlanAsset>>> {
        let version = self.branch.as_ref().filter(|_| !self.linked);
        let version = version.and_then(|(_, image)| image.version(self.row.lineage));
        let (plans, store) = (&live.application.plans, live.core.store());
        match version.and_then(|version| version.binding_plan().1) {
            Some(private) => plans.private(store, self.hash, private),
            None => plans.plan(store, self.hash, &self.bytes),
        }
    }
}

/// The instance that a subscription, an event or a description names.
pub(super) fn target_of(request: &Request) -> Option<[u8; 32]> {
    use crate::protocol::ClientMessage;
    match request {
        Request::View(ClientMessage::Subscribe(m), _) => m.instance.as_slice().try_into().ok(),
        Request::View(ClientMessage::Event(m), _) => m.instance.as_slice().try_into().ok(),
        Request::Describe(m) => Some(m.instance),
        _ => None,
    }
}

impl InstancePlan {
    /// Returns the plan if it can run by itself. A plan that links another one
    /// runs with the imports of its installation.
    pub(super) fn checked(&self) -> Option<std::sync::Arc<PlanAsset>> {
        let linked = self
            .plan
            .sub_plans
            .values()
            .any(|sub| matches!(sub.target, SubPlanTarget::Plan { .. }));
        (!linked).then(|| self.plan.clone())
    }

    /// The lock that names the fields of the page and of its parts. `None` if
    /// the space holds no lock for the plan.
    pub(super) fn part_lock(
        &self,
        store: &commonfabric_core_store::binding::Store,
    ) -> crate::HostResult<Option<PlanLock>> {
        let Some(bytes) = &self.lock else {
            return crate::exec_core::install::installed_lock(store, self.hash);
        };
        let lock = PlanLock::parse(std::str::from_utf8(bytes)?);
        Ok(Some(lock.map_err(|_| "Invalid installed lock")?))
    }

    pub fn describe(
        &self,
        m: &crate::protocol::Describe,
        access: Role,
        peer: &super::Peer,
        core: &commonfabric_core_exec::space_instance::SpaceInstance,
        names: &mut crate::describe::Names,
    ) -> Option<Described> {
        let mut description = crate::describe::describe_plan(
            m,
            access,
            self.hash,
            &self.plan,
            self.lock.as_deref(),
            names,
        )?;
        for export in &mut description.exports {
            if export.callable.is_some()
                && (!super::follow::permits(
                    Some(core),
                    &peer.verified,
                    &self.plan,
                    commonfabric_core_ir::plan::VerbId(export.id),
                ))
            {
                export.callable = Some(Callable::DoesNotMeet);
            }
        }
        if access == Role::Sender {
            description
                .exports
                .retain(|e| e.callable != Some(Callable::DoesNotMeet));
        }
        Some(description)
    }
}

impl Live {
    /// Checks live access to the current instance, including its existence label.
    pub(super) fn visible_instance(
        &self,
        peer: &super::Peer,
        id: Id,
        branch: Option<u64>,
    ) -> Option<(commonfabric_core_store::instances::Instance, Label)> {
        self.try_visible_instance(peer, id, branch).ok().flatten()
    }

    /// A missing instance or a known denial gives no row. A failed read leaves
    /// it unknown whether opening the instance would be visible to others.
    pub(super) fn try_visible_instance(
        &self,
        peer: &super::Peer,
        id: Id,
        branch: Option<u64>,
    ) -> crate::HostResult<Option<(commonfabric_core_store::instances::Instance, Label)>> {
        if !self.core.live_instance(id) {
            return Ok(None);
        }
        self.try_readable_instance(peer, id, branch)
    }

    /// Whether a session may read what carries this label: with its own access if
    /// `direct`, or for the person that it reads for.
    pub(super) fn admits(
        &self,
        peer: &super::Peer,
        direct: bool,
        label: &commonfabric_core_kernel::FactoredLabel,
        labels: &commonfabric_core_store::labels::LabelStore,
        reader: Option<commonfabric_core_store::events::PrincipalId>,
    ) -> bool {
        let allows = |person| {
            let limit = if person == peer.session.principal {
                peer.limit(self)
            } else {
                let members =
                    commonfabric_core_exec::roles::SpaceRoles::new(self.core.store().members());
                peer.verified
                    .reading_as(person, self.core.space_id(), &members)
                    .limit
            };
            crate::describe::clearance(person, labels, limit.as_ref()).allows(label)
        };
        direct && allows(peer.session.principal) || reader.is_some_and(allows)
    }

    /// The person of this session, who follows the delegated exports of an
    /// instance.
    pub(super) fn path_reader<'a>(
        &'a self,
        peer: &'a super::Peer,
        branch: Option<u64>,
    ) -> crate::resolve::PathReader<'a> {
        // A policy that names the current person means the one whose access this
        // read uses. A session that may not read here itself reads for another
        // person, and only with the access of that person.
        let reads = peer.direct_read(self).is_some_and(|role| role.can_read());
        let grant = peer.reader(self).filter(|_| branch.is_none());
        let person = grant.filter(|_| !reads);
        let direct = person.is_none() && peer.access(self).is_some();
        let admits = |direct, reader| {
            Box::new(
                move |label: &Label, labels: &commonfabric_core_store::labels::LabelStore| {
                    label
                        .clone()
                        .try_into()
                        .is_ok_and(|shape| self.admits(peer, direct, &shape, labels, reader))
                },
            )
        };
        let path = crate::resolve::PathReader::new(
            crate::auth::did(&person.unwrap_or(peer.session.principal).0),
            admits(direct, person),
        )
        .with_plans(&self.application.plans);
        match grant.filter(|_| reads) {
            Some(owner) => path.with_grant(crate::auth::did(&owner.0), admits(false, grant)),
            None => path,
        }
    }

    /// Checks current authority and existence labels on a retained instance.
    pub(super) fn readable_instance(
        &self,
        peer: &super::Peer,
        id: Id,
        branch: Option<u64>,
    ) -> Option<(commonfabric_core_store::instances::Instance, Label)> {
        self.try_readable_instance(peer, id, branch).ok().flatten()
    }

    fn try_readable_instance(
        &self,
        peer: &super::Peer,
        id: Id,
        branch: Option<u64>,
    ) -> crate::HostResult<Option<(commonfabric_core_store::instances::Instance, Label)>> {
        // A write reaches an instance its session may not read. Each release
        // tests the session's bound on reads with `read_access`.
        let direct = peer.access(self).is_some();
        if !direct && peer.reader(self).is_none() {
            return Ok(None);
        }
        let Some((row, labeled)) = self.reader.borrow_mut().read(|s| {
            let Some(row) = s.instance(id)? else {
                return Ok(None);
            };
            let labeled = s
                .instance_label(id)?
                .map(|class| (class, commonfabric_core_store::labels::LabelStore::load(s)));
            Ok(Some((row, labeled)))
        })?
        else {
            return Ok(None);
        };
        let existence = if let Some((class, labels)) = labeled {
            let labels = labels?;
            let handle = labels.label(class).ok_or("missing instance label class")?;
            let l = labels.dictionary().resolve(handle)?;
            let label = commonfabric_core_kernel::Label {
                confidentiality: l.confidentiality().to_vec(),
                integrity: l.integrity().to_vec(),
            };
            if !l.exchange_units().is_empty()
                || !self.admits(
                    peer,
                    direct,
                    l,
                    &labels,
                    peer.reader(self).filter(|_| branch.is_none()),
                )
            {
                return Ok(None);
            }
            label
        } else {
            Default::default()
        };
        Ok(Some((row, existence)))
    }

    /// Reconstructs an audit-only provider from the member at the signed render batch.
    pub(super) fn historical_member(
        &self,
        peer: &super::Peer,
        member: commonfabric_core_exec::members::Member,
        asset: &std::sync::Arc<PlanAsset>,
    ) -> Option<InstancePlan> {
        let (row, existence) = self.readable_instance(peer, member.instance, None)?;
        let bytes = self.core.executable_bytes(member.plan).ok()??;
        if asset.bytes != bytes
            || asset.header.lineage != row.lineage
            || asset.verified().hash() != member.plan
        {
            return None;
        }
        Some(InstancePlan {
            existence,
            ui: None,
            hash: member.plan,
            plan: asset.clone(),
            lock: None,
            branch: None,
        })
    }

    /// Inspects the current executable for routing. Reuse a verified engine plan
    /// only while its complete stored bytes still match this installation.
    pub(super) fn inspect_plan<T>(
        &self,
        peer: &super::Peer,
        id: [u8; 32],
        inspect: impl FnOnce(PlanHash, &PlanAsset) -> T,
    ) -> Option<T> {
        let (row, _) = self.visible_instance(peer, Id::from_bytes(id), None)?;
        self.inspect_row_plan(&row, inspect)
    }

    /// Inspects the plan of a row whose visibility the caller has checked.
    pub(super) fn inspect_row_plan<T>(
        &self,
        row: &commonfabric_core_store::instances::Instance,
        inspect: impl FnOnce(PlanHash, &PlanAsset) -> T,
    ) -> Option<T> {
        let bytes = self.core.executable_bytes(row.plan).ok()??;
        let decoded;
        let retained;
        let plan: &PlanAsset = if let Some(plan) = self
            .engine
            .as_ref()
            .and_then(|engine| engine.plan(row.plan, &bytes))
        {
            retained = plan;
            &retained
        } else {
            decoded = self
                .application
                .plans
                .plan(self.core.store(), row.plan, &bytes)
                .ok()??;
            &decoded
        };
        (plan.header.lineage == row.lineage).then(|| inspect(row.plan, plan))
    }

    pub(super) fn instance_plan(
        &self,
        peer: &super::Peer,
        id: [u8; 32],
        branch: Option<u64>,
    ) -> Option<InstancePlan> {
        self.instance_with_asset(peer, id, branch, |_| None)
    }

    /// Finds an instance that `peer` may see and whose plan this build refuses
    /// to run, with that plan. If the branch itself does not decode, its version
    /// is unknown, and the plan is the one on main.
    pub(super) fn withheld(
        &self,
        peer: &super::Peer,
        id: [u8; 32],
        branch: Option<u64>,
    ) -> Option<commonfabric_core_store::instances::Instance> {
        let found = match self.located(peer, id, branch)? {
            Ok(found) => found,
            Err(row) => return Some(row),
        };
        let plans = &self.application.plans;
        if plans.refusal(found.hash).is_none() {
            found.plan(self).ok()?;
        }
        plans.refusal(found.hash)?;
        Some(commonfabric_core_store::instances::Instance {
            plan: found.hash,
            ..found.row
        })
    }

    /// Refuses a request that found nothing to run. Someone who may see the
    /// instance learns that it is unavailable. For anyone else it does not
    /// exist.
    pub(super) fn refuse(&self, peer: &super::Peer, request: &Request, branch: Option<u64>) {
        match target_of(request).and_then(|id| self.withheld(peer, id, branch)) {
            Some(_) => peer.refuse_unavailable(request),
            None => peer.refuse(request),
        }
    }

    /// A member reuses the consumer's verified imports after the same visibility,
    /// version and lineage checks as a direct request.
    pub(super) fn instance_with_asset<'a>(
        &self,
        peer: &super::Peer,
        id: [u8; 32],
        branch: Option<u64>,
        asset: impl FnOnce(PlanHash) -> Option<&'a std::sync::Arc<PlanAsset>>,
    ) -> Option<InstancePlan> {
        let found = self.located(peer, id, branch)?.ok()?;
        let plan = if let Some(asset) = asset(found.hash) {
            if found.hash != asset.verified().hash() || asset.bytes != found.bytes {
                return None;
            }
            asset.clone()
        } else {
            found.plan(self).ok()??
        };
        let Located {
            row,
            existence,
            hash,
            mut lock,
            linked,
            branch: snapshot,
            ..
        } = found;
        if plan.header.lineage != row.lineage {
            return None;
        }
        // The image of a branch has no lock for a version that came with a release.
        if branch.is_none() || linked || lock.is_none() {
            lock = self.core.instance_lock(row.lineage, hash).ok().flatten();
        }
        Some(InstancePlan {
            existence,
            ui: None,
            hash,
            plan,
            lock,
            branch: snapshot,
        })
    }

    /// Finds the plan that an instance runs for `peer`, on main or on a branch.
    /// Returns only the instance if this build does not decode a version that
    /// was saved on the branch, or the one on main.
    fn located(
        &self,
        peer: &super::Peer,
        id: [u8; 32],
        branch: Option<u64>,
    ) -> Option<Result<Located, commonfabric_core_store::instances::Instance>> {
        use crate::protocol::ReasonClass;
        use commonfabric_core_exec::space_instance::AdminError;
        let id = Id::from_bytes(id);
        let (row, existence) = if branch.is_some() {
            self.readable_instance(peer, id, branch)?
        } else {
            self.visible_instance(peer, id, None)?
        };
        let mut hash = row.plan;
        let mut lock = None;
        let mut bytes = None;
        let mut linked = false;
        let mut snapshot = None;
        if let Some(branch) = branch {
            let view = self.private_branch(peer, branch)?;
            let image = match super::branch::Image::load(self, view) {
                Ok(image) => image,
                Err(AdminError::Refused(ReasonClass::Unavailable)) => return Some(Err(row)),
                Err(_) => return None,
            };
            if !image.holds(self, &view, id) {
                return None;
            }
            let endpoint = self.reader.borrow_mut().read(|s| s.binding_endpoint(id));
            (_, linked) = endpoint.ok()??;
            if linked {
                // A later save can have moved the instance on the main line.
                let base = view.base_batch;
                let earlier = self
                    .reader
                    .borrow_mut()
                    .read(|s| s.plan_before_move(id, base));
                hash = earlier.ok()?.unwrap_or(hash);
            } else {
                let v = image.version(row.lineage)?;
                hash = PlanHash(v.hash);
                bytes = v.executable.clone();
                lock = v.lock.clone();
                // The labels of the version on the main line apply here too
                // (LIFE-100), so the page is unavailable without them.
                if hash != row.plan {
                    let bytes = self.core.executable_bytes(row.plan).ok().flatten();
                    let plans = &self.application.plans;
                    let declared = bytes.and_then(|b| plans.declared_in_snapshot(row.plan, &b));
                    if declared.is_none() {
                        return Some(Err(row));
                    }
                }
            }
            snapshot = Some((view, image));
        }
        let bytes = bytes.or_else(|| self.core.executable_bytes(hash).ok().flatten())?;
        Some(Ok(Located {
            row,
            existence,
            hash,
            bytes,
            lock,
            linked,
            branch: snapshot,
        }))
    }

    pub(super) fn resolve(
        &self,
        role: Role,
        address: &Address,
        peer: &super::Peer,
        branch: Option<u64>,
    ) -> Option<Resolved> {
        if branch.is_none()
            && matches!(address.entity(), Some(Entity::Name(_) | Entity::Row(_)))
            && address.entity() != Some(&Entity::Row(self.instance))
        {
            let roles = commonfabric_core_exec::roles::SpaceRoles::new(self.core.store().members());
            let resolver = crate::resolve::Resolver {
                verified: Some(&peer.verified),
                authority: &peer.authority,
                space: self.core.space_id(),
                actor: peer.session.principal,
                roles: &roles,
            };
            // RULING-PENDING(IDENT-26) Resolve private names only in
            // the issuer's authenticated context, including the read ceiling.
            let mut target = address.clone();
            if let Some(Entity::Name(name)) = address.entity()
                && peer.verified.owner_metadata()
                && role.can_read()
                && let Some((id, class)) = self
                    .core
                    .store()
                    .read(|s| s.private_binding(peer.session.principal, name))
                    .ok()?
            {
                let labels =
                    commonfabric_core_store::labels::LabelStore::open(self.core.store()).ok()?;
                private_label(peer, &labels, class)?;
                target = Address::new(
                    address.authority().clone(),
                    address.space().map(str::to_owned),
                    Some(Entity::Row(*id.as_bytes())),
                    address.tokens().to_vec(),
                )
                .ok()?;
            }
            let resolved = resolver.resolve(self.core.store(), &target.to_string());
            match &resolved {
                Resolved::Found {
                    kind: Kind::Row | Kind::OwnedRow { .. } | Kind::Field { .. },
                    ..
                } => return Some(resolved),
                Resolved::Found { entity, kind, .. } => {
                    let Some(p) = self.instance_plan(peer, *entity, None) else {
                        let row = self.withheld(peer, *entity, None)?;
                        return self.found(address, *entity, unavailable(&row));
                    };
                    if let Kind::Export { export, what } = kind {
                        let m = crate::protocol::Describe {
                            request_id: 1,
                            space: self.core.space_id(),
                            instance: *entity,
                        };
                        if !p
                            .describe(
                                &m,
                                role,
                                peer,
                                &self.core,
                                &mut crate::describe::Names::numeric(),
                            )?
                            .exports
                            .iter()
                            .any(|e| e.id == *export && e.kind == *what)
                        {
                            return None;
                        }
                    }
                    return Some(resolved);
                }
                Resolved::Unavailable { .. } => {
                    // No name can be looked up in a plan that does not decode.
                    let instance = Address::new(
                        target.authority().clone(),
                        target.space().map(str::to_owned),
                        target.entity().cloned(),
                        vec![],
                    )
                    .ok()?;
                    if !target.tokens().is_empty()
                        && let Resolved::Found { entity, .. } =
                            resolver.resolve(self.core.store(), &instance.to_string())
                        && let Some(row) = self.withheld(peer, entity, None)
                    {
                        return self.found(address, entity, unavailable(&row));
                    }
                    return Some(resolved);
                }
                _ if matches!(address.entity(), Some(Entity::Name(_))) => return None,
                _ => {}
            }
        }
        let mut entity = self.instance;
        let kind = match address.entity() {
            None => Kind::Space,
            Some(target @ (Entity::Root | Entity::Row(_))) if target != &Entity::Row(entity) => {
                let installed;
                (entity, installed) = match target {
                    Entity::Root => {
                        // Resolve the designation and its visibility at one read mark.
                        commonfabric_core_store::binding::Reader::with_snapshot(
                            &self.reader,
                            crate::lifecycle::now() / 1000,
                            || {
                                let root = self
                                    .reader
                                    .borrow_mut()
                                    .read(|s| s.root_instance())
                                    .ok()??;
                                let id = *root.id.as_bytes();
                                Some((id, self.instance_plan(peer, id, branch)))
                            },
                        )
                        .ok()??
                    }
                    Entity::Row(id) => (*id, self.instance_plan(peer, *id, branch)),
                    _ => return None,
                };
                let Some(mut p) = installed else {
                    let row = self.withheld(peer, entity, branch)?;
                    return self.found(address, entity, unavailable(&row));
                };
                let kind = if let [name] = address.tokens() {
                    let reader = self.path_reader(peer, branch);
                    let mut path = crate::resolve::ExportPath::new(&reader);
                    loop {
                        let locks = crate::resolve::lock::retained(
                            self.core.store(),
                            p.hash,
                            p.plan.header.lineage,
                        )
                        .ok()?;
                        if let Some((kind, _)) =
                            crate::resolve::lock::export(&p.plan, &locks, name).ok()?
                        {
                            break kind;
                        }
                        entity = path
                            .next(self.core.store(), entity, p.hash, &p.plan)
                            .ok()??;
                        p = self.instance_plan(peer, entity, branch)?;
                    }
                } else {
                    crate::resolve::instance_kind(&p.plan, p.hash, address.tokens())?.0
                };
                if let Kind::Export { export, what } = kind
                    && !role.can_read()
                {
                    let m = crate::protocol::Describe {
                        request_id: 1,
                        space: self.core.space_id(),
                        instance: entity,
                    };
                    if !p
                        .describe(
                            &m,
                            role,
                            peer,
                            &self.core,
                            &mut crate::describe::Names::numeric(),
                        )?
                        .exports
                        .iter()
                        .any(|e| e.id == export && e.kind == what)
                    {
                        return None;
                    }
                }
                kind
            }
            Some(Entity::SpaceInstance | Entity::Row(_)) => {
                if matches!(address.entity(), Some(Entity::Row(id)) if *id != entity) {
                    return None;
                }
                match address.tokens() {
                    [] => Kind::Instance {
                        lineage: LINEAGE,
                        plan: plan(),
                    },
                    [name] => {
                        let e = describe(1, role, peer, self)
                            .exports
                            .into_iter()
                            .find(|e| e.name == *name)?;
                        Kind::Export {
                            export: e.id,
                            what: e.kind,
                        }
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        self.found(address, entity, kind)
    }

    fn found(&self, address: &Address, entity: [u8; 32], kind: Kind) -> Option<Resolved> {
        let canonical = if address.entity().is_none() {
            address.to_string()
        } else {
            Address::new(
                address.authority().clone(),
                Some(address.space()?.into()),
                Some(Entity::Row(entity)),
                address.tokens().to_vec(),
            )
            .ok()?
            .to_string()
        };
        Some(Resolved::Found {
            kind,
            space: self.core.space_id(),
            entity,
            canonical,
        })
    }

    pub(super) fn positions(&self) -> Positions {
        Positions {
            space: self.position,
            user: None,
        }
    }
}

/// An address of an instance whose plan does not run here names the instance,
/// so that the reader can ask why it is unavailable.
fn unavailable(row: &commonfabric_core_store::instances::Instance) -> Kind {
    Kind::Instance {
        lineage: row.lineage,
        plan: row.plan,
    }
}

fn subject(s: Subject) -> Value {
    Value::Bytes(s.key().into_owned())
}

fn role(r: Role) -> Value {
    Value::Enum(r as u32)
}

fn cause(c: ChangeCause) -> Value {
    Value::Enum(match c {
        ChangeCause::Genesis => 0,
        ChangeCause::Grant => 1,
        ChangeCause::Revoke => 2,
        ChangeCause::Leave => 3,
        ChangeCause::Redemption(_) => 4,
        ChangeCause::Projection => 5,
    })
}

pub(super) struct Demand {
    pub request: u32,
    pub(super) view: u32,
    pub window: ViewWindow,
    projection: Option<Vec<u32>>,
    image: Image,
    pub branch: Option<u64>,
    presented: Option<commonfabric_core_exec::space_instance::Presentation>,
    row: Option<crate::describe::ReferencedRow>,
    /// Whether the last release of the view `requests` changed nothing.
    pub(super) unchanged: bool,
    more: bool,
    pub(super) parameters: Vec<u8>,
    pub(super) application: Option<super::application::Subscription>,
}

impl Demand {
    pub fn new(
        live: &Live,
        peer: &super::Peer,
        m: &SubscribeMessage,
        options: &ReadOptions,
        branch: Option<u64>,
        presented: Option<commonfabric_core_exec::space_instance::Presentation>,
    ) -> Option<Self> {
        if m.instance != live.instance {
            if !peer.read_access(live)?.can_read() {
                return None;
            }
            let plan = live.instance_plan(peer, m.instance.as_slice().try_into().ok()?, branch)?;
            let mut request = m.clone();
            let read = live
                .with_space_engine(|engine| {
                    Ok(super::application::Subscription::new(
                        engine,
                        peer,
                        plan,
                        &mut request,
                        options,
                    ))
                })
                .ok()??;
            return Some(Self {
                request: m.request_id,
                parameters: m.parameters.clone(),
                presented,
                row: None,
                unchanged: false,
                more: false,
                branch,
                view: m.view,
                window: request.window,
                projection: None,
                image: Image::new(),
                application: Some(read),
            });
        }
        let row = if m.view == crate::describe::ROW {
            if branch.is_some() {
                return None;
            }
            let roles = commonfabric_core_exec::roles::SpaceRoles::new(live.core.store().members());
            let resolver = crate::resolve::Resolver {
                verified: Some(&peer.verified),
                authority: &peer.authority,
                space: live.core.space_id(),
                actor: peer.session.principal,
                roles: &roles,
            };
            let ids = peer.ids.lock().ok()?;
            let store = live.core.store();
            let runs = |plan| live.application.plans.imports(store, plan).is_ok();
            let direct = resolver.read_row(store, runs, &ids, m, options);
            match direct {
                Some(row) => Some(row),
                None => {
                    let resolver = crate::resolve::Resolver {
                        verified: Some(&peer.verified),
                        actor: peer.reader(live)?,
                        ..resolver
                    };
                    Some(resolver.read_row(store, runs, &ids, m, options)?)
                }
            }
        } else {
            None
        };
        let width = columns(m.view)?.len() as u32;
        if (!matches!(m.view, 5 | 13 | 16 | 18)
            && !matches!(m.parameters.as_slice(), [] | [0, 0, 0, 0]))
            || (matches!(m.view, 5 | 13) && !options.once)
            || options
                .projection
                .as_ref()
                .is_some_and(|ids| m.view != 13 && ids.iter().any(|id| !(1..=width).contains(id)))
        {
            return None;
        }
        Some(Self {
            request: m.request_id,
            parameters: m.parameters.clone(),
            presented,
            row,
            unchanged: false,
            more: false,
            branch,
            view: m.view,
            window: m.window.clone(),
            projection: options.projection.clone(),
            application: None,
            image: Image::new(),
        })
    }

    pub fn positions(&self, fallback: Positions) -> Positions {
        self.application
            .as_ref()
            .map_or(fallback, |read| read.positions)
    }

    /// The bound the last refused release reached, where the session may be
    /// told it.
    pub fn limit(&self) -> Option<(crate::protocol::call::Limit, u64)> {
        self.application.as_ref()?.limit
    }

    /// The space that the last refused release needed and could not read.
    pub fn unread(&self) -> Option<super::SpaceId> {
        self.application.as_ref()?.unread.get()
    }

    /// Checks the live relation before computing even an empty delta.
    pub fn release(
        &mut self,
        live: &Live,
        peer: &super::Peer,
        sub: u32,
        tables: &mut Dictionaries,
        delta: bool,
    ) -> Option<Vec<u8>> {
        if let Some(mut read) = self.application.take() {
            let result = read.release(live, peer, self, sub, tables, delta);
            self.application = Some(read);
            return result;
        }
        let actor = peer.session.principal;
        let access = if self.row.is_some() {
            peer.read_access(live)
        } else {
            peer.direct_read(live)
        };
        if !matches!(self.view, 5 | 16)
            && (!access?.can_read() && !matches!(self.view, 1 | 13)
                || (matches!(self.view, 3 | 19)
                    && !peer.verified.admits_label(&members_label(live)))
                || matches!(self.view, 4 | 6..=11 | 15 | 17)
                    && (!access?.is_owner() || !peer.verified.owner_metadata()))
        {
            return None;
        }
        let branch = if let Some(id) = self.branch {
            Some(live.private_branch(peer, id)?)
        } else {
            None
        };
        let image = branch
            .map(|v| super::branch::Image::load(live, v))
            .transpose()
            .ok()?;
        if delta && !matches!(self.view, 1 | 16) && !live.core.role(actor)?.can_read() {
            return None;
        }
        if self.window.count > 65536 || !matches!(self.window.cursor.len(), 0 | 32) {
            return None;
        }
        if let Some(mut row) = self.row.take() {
            if delta {
                return None;
            }
            row.existence = peer.verified.redact(row.existence);
            for (_, label) in row.fields.values_mut() {
                *label = peer.verified.redact(std::mem::take(label));
            }
            let bytes = row.encode()?;
            tables.identifiers.extend(sub.to_le_bytes());
            tables.identifiers.extend(live.instance);
            tables.identifiers.extend(row.plan_hash.0);
            tables.identifiers.extend(self.view.to_le_bytes());
            tables.identifiers.push(0);
            return Some(bytes);
        }
        let mut existence = std::collections::BTreeMap::new();
        // The labels of the columns of a row, where they differ.
        let mut columns = std::collections::BTreeMap::<_, Vec<Label>>::new();
        let mut output = Output::default();
        let mut seeking = !self.window.cursor.is_empty();
        let mut more = false;
        let mut size = 0;
        let mut add = |id: [u8; 32], values: Vec<Option<Value>>| {
            if seeking {
                seeking = self.window.cursor != id;
                return;
            }
            if more || output.rows.len() >= self.window.count as usize {
                more = true;
                return;
            }
            let fields = values
                .into_iter()
                .enumerate()
                .filter_map(|(i, value)| {
                    let id = i as u32 + 1;
                    if self.projection.as_ref().is_some_and(|p| !p.contains(&id)) {
                        return None;
                    }
                    Some((
                        id,
                        views::Field {
                            wrapped: false,
                            reason: None,
                            value: Some(value?),
                            labels: vec![Default::default()],
                            references: Default::default(),
                        },
                    ))
                })
                .collect();
            let row = Row {
                id: Id::from_bytes(id),
                label: Default::default(),
                fields,
            };
            // A page ends early where its texts could exceed a frame.
            size += row.fields.values().map(length).sum::<usize>();
            more = !output.rows.is_empty() && size > PAGE_BYTES;
            if !more {
                output.rows.push(row);
            }
        };
        match self.view {
            19 => {
                let label = peer.verified.redact(members_label(live));
                for lineage in live.core.runtime_update_statements(actor).ok()? {
                    existence.insert(lineage.0, label.clone());
                    add(lineage.0, vec![bytes(lineage.0), Some(Value::Bool(true))]);
                }
            }
            18 if branch.is_none() => {
                let rows = match self.parameters.as_slice() {
                    [] | [0, 0, 0, 0] => super::requests::shown(live, peer),
                    args => {
                        use commonfabric_core_protocol::argument::{Argument, encode_parameters};
                        let flag = Argument::Bool;
                        if args == encode_parameters(&[flag(true), flag(true)])? {
                            super::requests::all(live, peer, true)
                        } else if args == encode_parameters(&[flag(true)])?
                            || args == encode_parameters(&[flag(true), flag(false)])?
                        {
                            super::requests::all(live, peer, false)
                        } else if args == encode_parameters(&[flag(false)])?
                            || args == encode_parameters(&[flag(false), flag(false)])?
                        {
                            super::requests::shown(live, peer)
                        } else {
                            return None;
                        }
                    }
                };
                for row in rows.ok()? {
                    let (values, labels) = row.fields.into_iter().unzip();
                    add(row.id, values);
                    existence.insert(row.id, row.existence);
                    columns.insert(row.id, labels);
                }
            }
            15 if branch.is_none() => {
                for row in live.core.publications(actor).ok()? {
                    add(row.publication.lineage, row.fields());
                }
            }
            16 if branch.is_none() => {
                if !peer.verified.covers(&live.core.space_id()) {
                    return None;
                }
                let (count, value) = self.parameters.split_at_checked(4)?;
                let args = commonfabric_core_abi::space::read_arguments(
                    &[count, &1u32.to_le_bytes(), value].concat(),
                )?;
                let Value::Bytes(id) = args.get(&1)? else {
                    return None;
                };
                if args.len() != 1 {
                    return None;
                }
                let lineage = LineageId(id.as_slice().try_into().ok()?);
                let member = peer.direct_read(live).is_some_and(Role::can_read)
                    && peer.verified.owner_metadata();
                if !member
                    && !live.core.store().list_publications().ok()?.iter().any(|p| {
                        p.lineage == lineage.0 && p.audience == following::Audience::Everyone
                    })
                {
                    return None;
                }
                for (i, r) in live.core.releases(actor, lineage).ok()?.iter().enumerate() {
                    let mut id = content_hash(&r.bytes);
                    id[..8].copy_from_slice(&(i as u64).to_be_bytes());
                    add(id, following::release_fields(r));
                }
            }
            17 if branch.is_none() => {
                for row in live
                    .core
                    .follows_with(actor, |f| live.stages.get(&f.follow_id).cloned())
                    .ok()?
                {
                    add(
                        row.lineage.map_or_else(
                            || content_hash(&row.origin.position.to_le_bytes()),
                            |f| f.follow_id,
                        ),
                        row.fields(),
                    );
                }
            }
            14 => {
                if actor.0 != live.core.space_id()
                    || !peer.verified.owner_metadata()
                    || branch.is_some()
                {
                    return None;
                }
                let store = live.core.store();
                for link in store.delegations(actor).ok()? {
                    add(
                        content_hash(&link.id),
                        vec![
                            Some(Value::Bytes(link.id.to_vec())),
                            Some(Value::Bytes(link.delegate.digest().to_vec())),
                            Some(Value::Bytes(link.encode().ok()?)),
                            Some(Value::Bool(
                                peer.verified.revoked(&link)
                                    || store.delegation_revoked(&link).ok()?,
                            )),
                        ],
                    );
                }
            }
            1 => {
                let me = live.core.me(actor).ok()?;
                add(
                    live.instance,
                    vec![
                        Some(role(access?)),
                        Some(Value::Bool(me.from_own_entry)),
                        me.entry_id.and_then(bytes),
                    ],
                );
            }
            2 => {
                let space = live.core.space(actor).ok()?;
                add(
                    live.instance,
                    vec![
                        Some(Value::Bytes(space.space_id.to_vec())),
                        space.root_lineage.map(|l| Value::Bytes(l.0.to_vec())),
                        Some(Value::Int(space.created_at_ms)),
                        Some(Value::Int(space.generation.try_into().ok()?)),
                    ],
                );
            }
            3 => {
                // A row keeps its place when its role changes (READ-21).
                let mut members = live.core.members(actor).ok()?;
                members.sort_by_cached_key(|member| {
                    commonfabric_core_exec::runtime::MemberSubject::from(member.subject)
                });
                for member in members {
                    let entry = live.core.store().members().entry(member.subject)?;
                    let key = content_hash(&entry.id);
                    add(
                        key,
                        vec![
                            Some(subject(member.subject)),
                            Some(role(member.role)),
                            bytes(entry.id),
                        ],
                    );
                }
            }
            4 => {
                for c in live.core.changes(actor).ok()? {
                    add(
                        content_hash(&c.at.to_le_bytes()),
                        vec![
                            Some(Value::Int(c.at as i64)),
                            c.by.map(|actor| Value::Bytes(actor.0.to_vec())),
                            Some(subject(c.subject)),
                            c.before.map(role),
                            c.after.map(role),
                            Some(cause(c.cause)),
                            c.evidence_digest.map(|b| Value::Bytes(b.to_vec())),
                            c.surface.map(|s| Value::Enum(s as u32)),
                            c.pattern.map(|hash| Value::Bytes(hash.to_vec())),
                        ],
                    );
                }
            }
            5 => {
                let id = self.parameters.as_slice().try_into().ok()?;
                let v = live.core.preview(
                    peer.session,
                    id,
                    self.presented,
                    crate::lifecycle::now() as i64,
                )?;
                add(
                    content_hash(&id),
                    vec![
                        Some(Value::Bytes(v.note.into_bytes())),
                        Some(role(v.role)),
                        Some(Value::Int(v.expires_at_ms)),
                        bytes(v.issuer.0),
                        v.root_lineage.and_then(bytes),
                        v.space_name.map(|name| Value::Bytes(name.into_bytes())),
                        v.inviter_name.map(|name| Value::Bytes(name.into_bytes())),
                    ],
                );
            }
            6 => {
                for v in live
                    .core
                    .invitations(actor, crate::lifecycle::now() as i64)
                    .ok()?
                {
                    add(
                        content_hash(&v.id),
                        vec![
                            bytes(v.id),
                            Some(Value::Enum(v.state as u32)),
                            Some(Value::Int(v.remaining_uses.into())),
                            Some(role(v.role)),
                            v.addressee.and_then(|p| bytes(p.0)),
                            Some(Value::Bytes(v.note.into_bytes())),
                            Some(Value::Int(v.expires_at_ms)),
                            bytes(v.issuer.0),
                            int(v.created_at_position),
                            v.withdrawn_at_position.and_then(int),
                            v.space_name.map(|name| Value::Bytes(name.into_bytes())),
                            v.inviter_name.map(|name| Value::Bytes(name.into_bytes())),
                        ],
                    );
                }
            }
            7 => {
                for v in live.core.redemptions(actor).ok()? {
                    add(
                        content_hash(&v.position.to_le_bytes()),
                        vec![
                            bytes(v.invitation_id),
                            bytes(v.principal.0),
                            Some(role(v.role_granted)),
                            int(v.position),
                            Some(Value::Int(v.redeemed_at_ms)),
                        ],
                    );
                }
            }
            8 if image.is_some() => {
                let statements = live.core.runtime_update_statements(actor).ok()?;
                for v in image?.versions {
                    let mut fields = vec![
                        bytes(v.lineage),
                        bytes(v.hash),
                        int(v.revision),
                        Some(Value::Bool(v.bundle.is_some())),
                        v.bundle.and_then(bytes),
                        Some(Value::Bytes(v.succession)),
                    ];
                    if statements.contains(&LineageId(v.lineage)) {
                        fields.resize(9, None);
                        fields.push(Some(Value::Bool(true)));
                    }
                    add(v.lineage, fields);
                }
            }
            8 => {
                for v in live.core.lineages(actor).ok()? {
                    let succession = v.succession.iter().flat_map(|s| s.encode()).collect();
                    let mut fields = vec![
                        bytes(v.lineage.0),
                        bytes(v.plan_hash.0),
                        int(v.revision),
                        Some(Value::Bool(v.has_bundle)),
                        v.bundle_id.and_then(bytes),
                        Some(Value::Bytes(succession)),
                    ];
                    if let Ok(candidate) = live.core.release_candidate(actor, v.lineage) {
                        fields.extend(candidate.fields());
                    }
                    if v.never_relax {
                        // The columns of a release candidate can be absent.
                        fields.resize(9, None);
                        fields.push(Some(Value::Bool(true)));
                    }
                    add(v.lineage.0, fields);
                }
            }
            9 => {
                for v in live.core.instances(actor).ok()? {
                    // RULING-PENDING(IDENT-26) A released identifier
                    // carries the same existence class as its description.
                    let Some((_, label)) = live.visible_instance(peer, v.instance_id, self.branch)
                    else {
                        continue;
                    };
                    existence.insert(*v.instance_id.as_bytes(), peer.verified.redact(label));
                    if branch
                        .as_ref()
                        .is_some_and(|b| v.created_at_position > b.base_batch)
                    {
                        continue;
                    }
                    let id = *v.instance_id.as_bytes();
                    if image.as_ref().is_some_and(|i| i.removed.contains(&id)) {
                        continue;
                    }
                    add(
                        id,
                        vec![
                            bytes(id),
                            bytes(v.lineage.0),
                            v.owning_row.and_then(|id| bytes(*id.as_bytes())),
                            bytes(v.created_by.0),
                            int(v.created_at_position),
                            Some(Value::Bool(v.is_root)),
                            v.delegate
                                .filter(|_| v.created_by == actor)
                                .and_then(|p| bytes(p.0)),
                        ],
                    );
                }
            }
            10 => {
                for v in live.core.history(actor).ok()? {
                    if branch.as_ref().is_some_and(|b| v.position > b.base_batch) {
                        continue;
                    }
                    add(
                        content_hash(&v.position.to_le_bytes()),
                        vec![int(v.position), Some(Value::Int(v.time_ms))],
                    );
                }
            }
            11 => {
                for v in live.core.branches(actor).ok()? {
                    if v.created_by == actor && self.branch.is_none_or(|id| id == v.branch_id) {
                        add(
                            content_hash(&v.branch_id.to_le_bytes()),
                            vec![
                                bytes(v.branch_id.to_le_bytes()),
                                int(v.base_batch),
                                bytes(v.created_by.0),
                                int(v.event_count as u64),
                                int(v.recorded_effects_count as u64),
                            ],
                        );
                    }
                }
            }
            12 => {
                // RULING-PENDING(IDENT-26) Merge only this issuer's
                // visible private names into its view of public bindings.
                let (public, private) = live
                    .reader
                    .borrow_mut()
                    .read(|s| Ok((s.names(access.unwrap())?, s.private_names(actor)?)))
                    .ok()?;
                let mut names = public
                    .into_iter()
                    .collect::<std::collections::BTreeMap<_, _>>();
                if peer.verified.owner_metadata() && !private.is_empty() {
                    let classes =
                        commonfabric_core_store::labels::LabelStore::open(live.core.store())
                            .ok()?;
                    for (name, id, class) in private {
                        if let Some(label) = private_label(peer, &classes, class) {
                            existence
                                .insert(content_hash(name.as_bytes()), peer.verified.redact(label));
                            names.insert(name, id);
                        }
                    }
                }
                for (name, id) in names {
                    add(
                        content_hash(name.as_bytes()),
                        vec![
                            Some(Value::text(&name.as_str().into())),
                            bytes(*id.as_bytes()),
                        ],
                    )
                }
            }
            _ => return None,
        }
        // The row before the page is gone, so nobody knows where the page
        // begins. An empty page would say that the list ends here.
        if seeking {
            return None;
        }
        for row in &mut output.rows {
            if let Some(label) = existence.remove(row.id.as_bytes()) {
                let columns = columns.remove(row.id.as_bytes()).unwrap_or_default();
                for (id, field) in &mut row.fields {
                    let own = columns.get(*id as usize - 1);
                    field.labels = vec![own.unwrap_or(&label).clone()];
                }
                row.label = label;
            }
        }
        let slot = (ViewId(self.view), 0);
        let next = Image::from([(slot, output)]);
        let edits = views::diff(&self.image, &next);
        let rows = projection(
            self.view,
            edits.get(&slot).map_or(&[], Vec::as_slice),
            delta,
        )?;
        self.unchanged = self.view == 18
            && delta
            && self.more == more
            && edits.get(&slot).is_none_or(Vec::is_empty);
        self.more = more;
        self.image = next;
        tables.identifiers.extend(sub.to_le_bytes());
        tables.identifiers.extend(live.instance);
        tables.identifiers.extend(plan().0);
        tables.identifiers.extend(self.view.to_le_bytes());
        tables.identifiers.push(more.into());
        Some(rows)
    }
}

/// How many bytes of texts the rows of one page have, if there are two or more.
const PAGE_BYTES: usize = commonfabric_core_protocol::MAX_FRAME_BYTES / 4;

fn length(field: &views::Field) -> usize {
    match &field.value {
        Some(Value::Text(value) | Value::Bytes(value)) => value.len(),
        _ => 0,
    }
}

// RULING-PENDING(IDENT-26) Listing and lookup share the same check.
fn private_label(
    peer: &super::Peer,
    classes: &commonfabric_core_store::labels::LabelStore,
    class: u32,
) -> Option<commonfabric_core_kernel::Label> {
    let shape = classes.class_shape(class)?;
    let person = peer.session.principal;
    let limit = peer.verified.limit_as(person);
    (shape.exchange_units().is_empty()
        && crate::describe::clearance(person, classes, limit.as_ref()).allows(shape))
    .then(|| commonfabric_core_kernel::Label {
        confidentiality: shape.confidentiality().to_vec(),
        ..Default::default()
    })
}

fn bytes<const N: usize>(id: [u8; N]) -> Option<Value> {
    Some(Value::Bytes(id.to_vec()))
}
fn int(n: u64) -> Option<Value> {
    Some(Value::Int(n.try_into().ok()?))
}
