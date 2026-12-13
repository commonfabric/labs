//! The reserved instance uses the ordinary structural description, row
//! projection and edit order. No installed plan sees membership data.

use commonfabric_core_abi::{
    describe::{Callable, Described, Export, ExportKind, Field, Type},
    resolve::{Kind, Resolved},
    space::projection,
};
use commonfabric_core_address::{Address, Entity};
use commonfabric_core_exec::{
    client::views::{self, Image, Output, Row},
    space_instance::{ChangeCause, Role, SPACE_VERBS, SPACE_VIEWS, SpaceVerbId, Subject},
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::Id,
    plan::{LineageId, PlanHash, ViewId, WorkCounts},
};
use commonfabric_core_store::schema::Value;

use super::create::Live;
use crate::protocol::{Dictionaries, Positions, ReadOptions, SubscribeMessage, ViewWindow};

pub(super) const LINEAGE: LineageId = LineageId(*b"commonfabric-space-instance-v001");

pub(super) fn plan() -> PlanHash {
    PlanHash(content_hash(
        b"cf-space/v1:me,space,members,changes,invitation,invitations,redemptions,lineages,instances,history,branches;grant,revoke,leave,delete,invite,recover,withdraw,redeem,instantiate,bind,remove,forget,branch,merge,discard,undo",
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
                ty: Type::Scalar(ty.into()),
            })
            .collect(),
    )
}

fn columns(view: u32) -> Option<&'static [(&'static str, &'static str)]> {
    Some(match view {
        1 => &[("role", "enum"), ("fromOwnEntry", "bool")],
        2 => &[
            ("space", "bytes"),
            ("root?", "bytes"),
            ("createdAtMs", "int"),
            ("generation", "int"),
        ],
        3 => &[("subject", "bytes"), ("role", "enum"), ("changedAt", "int")],
        4 => &[
            ("at", "int"),
            ("by", "bytes"),
            ("subject", "bytes"),
            ("before?", "enum"),
            ("after?", "enum"),
            ("cause", "enum"),
            ("evidenceDigest?", "bytes"),
            ("surface?", "enum"),
        ],
        5 => &[
            ("note", "bytes"),
            ("role", "enum"),
            ("expiresAtMs", "int"),
            ("issuer", "bytes"),
            ("rootLineage?", "bytes"),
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
        ],
        9 => &[
            ("instance", "bytes"),
            ("lineage", "bytes"),
            ("owningRow?", "bytes"),
            ("createdBy", "bytes"),
            ("createdAt", "int"),
            ("root", "bool"),
        ],
        10 => &[("position", "int"), ("timeMs", "int")],
        11 => &[
            ("branch", "bytes"),
            ("base", "int"),
            ("createdBy", "bytes"),
            ("events", "int"),
            ("effects", "int"),
        ],
        _ => return None,
    })
}

fn export(id: u32, name: &str, kind: ExportKind) -> Export {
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

pub(super) fn describe(request_id: u32, role: Role, peer: &super::Peer) -> Described {
    let mut exports = Vec::new();
    for (index, name) in SPACE_VIEWS.iter().enumerate() {
        let id = index as u32 + 1;
        let Some(cols) = columns(id) else {
            continue;
        };
        if !role.can_read()
            || (id > 2 && id != 5 && (!role.is_owner() || !peer.verified.owner_metadata()))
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
        e.rows = Some(fields(cols));
        exports.push(e);
    }
    for (name, verb) in SPACE_VERBS {
        use SpaceVerbId::*;
        if !role.can_read() && verb != Leave {
            continue;
        }
        let mut e = export(verb as u32, name, ExportKind::Verb);
        e.event = Some(fields(match verb {
            Grant => &[("subject", "bytes"), ("role", "enum")],
            Revoke => &[("subject", "bytes")],
            Delete => &[("space", "bytes")],
            Invite => &[
                ("id", "bytes"),
                ("role", "enum"),
                ("addressee?", "bytes"),
                ("uses", "int"),
                ("expiresAtMs", "int"),
                ("note", "bytes"),
                ("secret?", "bytes"),
            ],
            Withdraw => &[("id", "bytes")],
            Redeem => &[("id", "bytes"), ("secret?", "bytes")],
            Instantiate => &[
                ("lineage", "bytes"),
                ("bindings", "record"),
                ("root", "bool"),
            ],
            Bind => &[
                ("instance", "bytes"),
                ("input", "int"),
                ("binding", "value"),
            ],
            Remove => &[("instance", "bytes")],
            Forget => &[("lineage", "bytes")],
            Recover | Branch => &[("position", "bytes")],
            Merge | Discard => &[("branch", "bytes")],
            Undo => &[("event", "bytes"), ("sender?", "bytes")],
            Leave => &[],
        }));
        e.result = Some(match verb {
            Redeem => fields(&[("role", "enum"), ("root?", "ref")]),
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
    Described {
        seq: 1,
        request_id,
        lineage: LINEAGE,
        plan_hash: plan(),
        exports,
    }
}

pub(super) fn required_role(verb: SpaceVerbId) -> Role {
    use SpaceVerbId::*;
    match verb {
        Leave | Redeem => Role::Sender,
        Instantiate | Bind | Remove | Undo => Role::Writer,
        _ => Role::Owner,
    }
}

pub(super) struct InstancePlan {
    pub hash: PlanHash,
    pub plan: commonfabric_core_ir::plan::ExecutablePlan,
    pub lock: Option<Vec<u8>>,
    pub branch: Option<(
        commonfabric_core_exec::space_instance::BranchView,
        super::branch::Image,
    )>,
}

impl InstancePlan {
    pub fn describe(
        &self,
        m: &crate::protocol::Describe,
        access: Role,
        peer: &super::Peer,
    ) -> Option<Described> {
        let mut description =
            crate::describe::describe_plan(m, access, self.hash, &self.plan, self.lock.as_deref())?;
        for export in &mut description.exports {
            if export.callable.is_some()
                && (peer.verified.bounded()
                    || !peer
                        .verified
                        .permits(self.plan.header.lineage.0, &export.name))
            {
                export.callable = Some(Callable::DoesNotMeet);
            }
        }
        Some(description)
    }
}

impl Live {
    pub(super) fn instance_plan(
        &self,
        peer: &super::Peer,
        id: [u8; 32],
        branch: Option<u64>,
    ) -> Option<InstancePlan> {
        let id = Id::from_bytes(id);
        peer.access(self)?;
        if !self.core.live_instance(id) {
            return None;
        }
        let mut reader = self.reader.borrow_mut();
        let row = reader.read(|s| s.instance(id)).ok()??;
        if let Some(class) = reader.read(|s| s.instance_label(id)).ok()? {
            let labels = reader
                .read(|s| Ok(commonfabric_core_store::labels::LabelStore::load(s)))
                .ok()?
                .ok()?;
            let l = labels.dictionary().resolve(labels.label(class)?).ok()?;
            if !crate::describe::clearance(peer.session.principal, &labels).allows(l)
                || !l.exchange_units().is_empty()
                || !peer
                    .verified
                    .admits_label(&commonfabric_core_kernel::Label {
                        confidentiality: l.confidentiality().to_vec(),
                        integrity: l.integrity().to_vec(),
                    })
            {
                return None;
            }
        } else if !peer.verified.admits_label(&Default::default()) {
            return None;
        }
        let mut hash = row.plan;
        let mut lock = None;
        let mut bytes = None;
        let mut snapshot = None;
        if let Some(branch) = branch {
            let view = self.branch(peer, branch)?;
            let image = super::branch::Image::load(self, view).ok()?;
            if image.removed.contains(id.as_bytes())
                || !self
                    .core
                    .instances(peer.session.principal)
                    .ok()?
                    .iter()
                    .any(|i| i.instance_id == id && i.created_at_position <= view.base_batch)
            {
                return None;
            }
            let v = image.version(row.lineage)?;
            hash = PlanHash(v.hash);
            bytes = v.executable.clone();
            lock = v.lock.clone();
            snapshot = Some((view, image));
        }
        let bytes = bytes.or_else(|| reader.read(|s| s.plan_bytes(hash)).ok().flatten())?;
        let plan = commonfabric_core_ir::plan::decode_executable(&bytes).ok()?;
        if plan.header.lineage != row.lineage
            || commonfabric_core_ir::plan::executable_hash(&plan).ok()? != hash
        {
            return None;
        }
        if branch.is_none() {
            lock = reader
                .read(|s| s.source_bundle(hash))
                .ok()?
                .and_then(|v| v.files)
                .map(|f| f.lock);
        }
        Some(InstancePlan {
            hash,
            plan,
            lock,
            branch: snapshot,
        })
    }

    pub(super) fn resolve(
        &self,
        role: Role,
        address: &Address,
        peer: &super::Peer,
        branch: Option<u64>,
    ) -> Option<Resolved> {
        let mut entity = self.instance;
        let kind = match address.entity() {
            None => Kind::Space,
            Some(target @ (Entity::Root | Entity::Row(_))) if target != &Entity::Row(entity) => {
                entity = match target {
                    Entity::Root => *self
                        .reader
                        .borrow_mut()
                        .read(|s| s.root_instance())
                        .ok()??
                        .id
                        .as_bytes(),
                    Entity::Row(id) => *id,
                    _ => return None,
                };
                let p = self.instance_plan(peer, entity, branch)?;
                let kind = crate::resolve::instance_kind(&p.plan, p.hash, address.tokens())?.0;
                if let Kind::Export { export, what } = kind
                    && !role.can_read()
                {
                    let m = crate::protocol::Describe {
                        request_id: 1,
                        space: self.core.space_id(),
                        instance: entity,
                    };
                    if !p
                        .describe(&m, role, peer)?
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
                        let e = describe(1, role, peer)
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

fn subject(s: Subject) -> Value {
    Value::Bytes(match s {
        Subject::Everyone => vec![],
        Subject::Principal(p) => p.0.to_vec(),
    })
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
    })
}

pub(super) struct Demand {
    pub(super) resumed: bool,
    pub request: u32,
    pub(super) view: u32,
    pub window: ViewWindow,
    projection: Option<Vec<u32>>,
    image: Image,
    pub branch: Option<u64>,
    pub(super) parameters: Vec<u8>,
    pub(super) application: Option<super::application::Read>,
}

impl Demand {
    pub fn new(
        live: &Live,
        peer: &super::Peer,
        m: &SubscribeMessage,
        options: &ReadOptions,
        branch: Option<u64>,
    ) -> Option<Self> {
        if m.instance != live.instance {
            if !peer.access(live)?.can_read() {
                return None;
            }
            let plan = live.instance_plan(peer, m.instance.as_slice().try_into().ok()?, branch)?;
            let mut request = m.clone();
            let read = super::application::Read::new(peer, &plan, &mut request, options)?;
            return Some(Self {
                request: m.request_id,
                resumed: m.positions.is_some(),
                parameters: m.parameters.clone(),
                branch,
                view: m.view,
                window: request.window,
                projection: None,
                image: Image::new(),
                application: Some(read),
            });
        }
        let width = columns(m.view)?.len() as u32;
        if (m.view != 5 && !matches!(m.parameters.as_slice(), [] | [0, 0, 0, 0]))
            || (m.view == 5 && !options.once)
            || options
                .projection
                .as_ref()
                .is_some_and(|ids| ids.iter().any(|id| !(1..=width).contains(id)))
        {
            return None;
        }
        Some(Self {
            request: m.request_id,
            resumed: m.positions.is_some(),
            parameters: m.parameters.clone(),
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
        let access = peer.access(live);
        if self.view != 5
            && (!access?.can_read()
                || self.view > 2 && (!access?.is_owner() || !peer.verified.owner_metadata()))
        {
            return None;
        }
        let branch = if let Some(id) = self.branch {
            Some(live.branch(peer, id)?)
        } else {
            None
        };
        let image = branch
            .map(|v| super::branch::Image::load(live, v))
            .transpose()
            .ok()?;
        if delta && !live.core.role(actor)?.can_read() {
            return None;
        }
        if self.window.count > 65536 || !matches!(self.window.cursor.len(), 0 | 32) {
            return None;
        }
        let mut output = Output::default();
        let mut seeking = !self.window.cursor.is_empty();
        let mut more = false;
        let mut add = |id: [u8; 32], values: Vec<Option<Value>>| {
            if seeking {
                seeking = self.window.cursor != id;
                return;
            }
            if output.rows.len() >= self.window.count as usize {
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
                            value: Some(value?),
                            labels: vec![Default::default()],
                            references: Default::default(),
                        },
                    ))
                })
                .collect();
            output.rows.push(Row {
                id: Id::from_bytes(id),
                label: Default::default(),
                fields,
            });
        };
        match self.view {
            1 => {
                let me = live.core.me(actor).ok()?;
                add(
                    live.instance,
                    vec![Some(role(access?)), Some(Value::Bool(me.from_own_entry))],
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
                for member in live.core.members(actor).ok()? {
                    let key = match member.subject {
                        Subject::Principal(p) => content_hash(&p.0),
                        Subject::Everyone => content_hash(b"everyone"),
                    };
                    add(
                        key,
                        vec![
                            Some(subject(member.subject)),
                            Some(role(member.role)),
                            Some(Value::Int(member.changed_at as i64)),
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
                            Some(Value::Bytes(c.by.0.to_vec())),
                            Some(subject(c.subject)),
                            c.before.map(role),
                            c.after.map(role),
                            Some(cause(c.cause)),
                            c.evidence_digest.map(|b| Value::Bytes(b.to_vec())),
                            c.surface.map(|s| Value::Enum(s as u32)),
                        ],
                    );
                }
            }
            5 => {
                let (id, secret) = commonfabric_core_abi::space::preview(&self.parameters)?;
                let v = live.core.invitation(
                    peer.session,
                    id,
                    secret,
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
                for v in image?.versions {
                    add(
                        v.lineage,
                        vec![
                            bytes(v.lineage),
                            bytes(v.hash),
                            int(v.revision),
                            Some(Value::Bool(v.bundle.is_some())),
                            v.bundle.and_then(bytes),
                            Some(Value::Bytes(v.succession)),
                        ],
                    );
                }
            }
            8 => {
                for v in live.core.lineages(actor).ok()? {
                    let mut succession = vec![];
                    for s in v.succession {
                        succession.extend(s.predecessor.0);
                        succession.extend(s.successor.0);
                        succession.push(s.same_bundle.into());
                    }
                    add(
                        v.lineage.0,
                        vec![
                            bytes(v.lineage.0),
                            bytes(v.plan_hash.0),
                            int(v.revision),
                            Some(Value::Bool(v.has_bundle)),
                            v.bundle_id.and_then(bytes),
                            Some(Value::Bytes(succession)),
                        ],
                    );
                }
            }
            9 => {
                for v in live.core.instances(actor).ok()? {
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
                    if self.branch.is_none_or(|id| id == v.branch_id) {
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
            _ => return None,
        }
        let slot = (ViewId(self.view), 0);
        let next = Image::from([(slot, output)]);
        let edits = views::diff(&self.image, &next);
        let rows = projection(
            self.view,
            edits.get(&slot).map_or(&[], Vec::as_slice),
            delta,
        )?;
        self.image = next;
        tables.identifiers.extend(sub.to_le_bytes());
        tables.identifiers.extend(live.instance);
        tables.identifiers.extend(plan().0);
        tables.identifiers.extend(self.view.to_le_bytes());
        tables.identifiers.push(more.into());
        Some(rows)
    }
}

fn bytes<const N: usize>(id: [u8; N]) -> Option<Value> {
    Some(Value::Bytes(id.to_vec()))
}
fn int(n: u64) -> Option<Value> {
    Some(Value::Int(n.try_into().ok()?))
}
