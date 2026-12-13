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
    space_instance::{
        ChangeCause, PrincipalId, Role, SPACE_VERBS, SPACE_VIEWS, SpaceVerbId, Subject,
    },
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::Id,
    plan::{LineageId, PlanHash, ViewId, WorkCounts},
};
use commonfabric_core_store::schema::Value;

use super::create::Live;
use crate::protocol::{Dictionaries, Positions, ReadOptions, SubscribeMessage, ViewWindow};

const LINEAGE: LineageId = LineageId(*b"commonfabric-space-instance-v001");

pub(super) fn plan() -> PlanHash {
    PlanHash(content_hash(
        b"cf-space/v1:me,space,members,changes;grant,revoke,leave,delete",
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

pub(super) fn describe(request_id: u32, role: Role) -> Described {
    let mut exports = Vec::new();
    for (index, name) in SPACE_VIEWS.iter().enumerate() {
        let id = index as u32 + 1;
        let Some(cols) = columns(id) else {
            continue;
        };
        if !role.can_read() || (id > 2 && !role.is_owner()) {
            continue;
        }
        let mut e = export(id, name, ExportKind::View);
        e.rows = Some(fields(cols));
        exports.push(e);
    }
    for (name, verb) in SPACE_VERBS {
        if !matches!(
            verb,
            SpaceVerbId::Grant | SpaceVerbId::Revoke | SpaceVerbId::Leave | SpaceVerbId::Delete
        ) {
            continue;
        }
        if !role.can_read() && verb != SpaceVerbId::Leave {
            continue;
        }
        let mut e = export(verb as u32, name, ExportKind::Verb);
        e.event = Some(fields(match verb {
            SpaceVerbId::Grant => &[("subject", "bytes"), ("role", "enum")],
            SpaceVerbId::Revoke => &[("subject", "bytes")],
            SpaceVerbId::Delete => &[("space", "bytes")],
            _ => &[],
        }));
        e.result = Some(Type::Scalar("unit".into()));
        e.callable = Some(if verb == SpaceVerbId::Leave || role.is_owner() {
            Callable::AtCommit
        } else {
            Callable::DoesNotMeet
        });
        if verb != SpaceVerbId::Leave {
            e.requirements = vec!["owner".into(), "review".into()];
        }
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

impl Live {
    pub(super) fn resolve(&self, role: Role, address: &Address) -> Option<Resolved> {
        let mut entity = self.instance;
        let kind = match address.entity() {
            None => Kind::Space,
            Some(Entity::Root | Entity::Row(_))
                if role.can_read()
                    && self.root.is_some_and(|r| match address.entity() {
                        Some(Entity::Row(id)) => r.id.as_bytes() == id,
                        _ => true,
                    })
                    && address.tokens().is_empty() =>
            {
                let root = self.root?;
                entity = *root.id.as_bytes();
                Kind::Instance {
                    lineage: root.lineage,
                    plan: root.plan,
                }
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
                        let e = describe(1, role)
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
    pub request: u32,
    view: u32,
    pub window: ViewWindow,
    projection: Option<Vec<u32>>,
    image: Image,
}

impl Demand {
    pub fn new(m: &SubscribeMessage, options: &ReadOptions) -> Option<Self> {
        let width = columns(m.view)?.len() as u32;
        if !matches!(m.parameters.as_slice(), [] | [0, 0, 0, 0])
            || options
                .projection
                .as_ref()
                .is_some_and(|ids| ids.iter().any(|id| !(1..=width).contains(id)))
        {
            return None;
        }
        Some(Self {
            request: m.request_id,
            view: m.view,
            window: m.window.clone(),
            projection: options.projection.clone(),
            image: Image::new(),
        })
    }

    /// Checks the live relation before computing even an empty delta.
    pub fn release(
        &mut self,
        live: &Live,
        actor: PrincipalId,
        sub: u32,
        tables: &mut Dictionaries,
        delta: bool,
    ) -> Option<Vec<u8>> {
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
                    vec![Some(role(me.role)), Some(Value::Bool(me.from_own_entry))],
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
