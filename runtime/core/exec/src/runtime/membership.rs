//! SPACE-21 snapshots carry only live entries. Entry IDs are expanded to the
//! same fixed-width row keys used by the directory projection.

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{
    identity::Id,
    plan::{Text, UnavailableReason},
};
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_store::schema::Role;
use std::rc::Rc;

use super::{Datum, Reference, Value, World};
use crate::cfc::Session;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpaceMember {
    pub id: Id,
    pub subject: Option<[u8; 32]>,
    pub role: Role,
}

#[cfg(not(target_arch = "wasm32"))]
impl From<commonfabric_core_store::members::MemberEntry> for SpaceMember {
    fn from(entry: commonfabric_core_store::members::MemberEntry) -> Self {
        use commonfabric_core_store::members::Subject;
        Self {
            id: Id::from_bytes(commonfabric_core_ir::bundle::content_hash(&entry.id)),
            subject: match entry.member.subject {
                Subject::Everyone => None,
                Subject::Principal(p) => Some(p.0),
            },
            role: entry.member.role,
        }
    }
}

pub(crate) fn role_value(role: Role) -> Value {
    Value::Enum(match role {
        Role::Owner => 0,
        Role::Reader => 1,
        Role::Sender => 2,
        Role::Writer => 3,
    })
}

#[derive(Clone)]
pub struct MemberSnapshot {
    pub label: TimedLabel,
    pub rows: Rc<[(Id, Datum)]>,
}

impl MemberSnapshot {
    pub fn new(entries: &[SpaceMember], label: TimedLabel) -> Self {
        let datum = |v| Datum::new(v, label.clone());
        let rows = entries
            .iter()
            .map(|entry| {
                let mut fields = commonfabric_core_ir::plan::PlanTable::new();
                fields.insert(0, datum(role_value(entry.role)));
                if let Some(subject) = entry.subject {
                    fields.insert(
                        1,
                        datum(Value::Principal(Text::from(
                            MlDsa65Did::from_digest(subject).as_str(),
                        ))),
                    );
                }
                (entry.id, datum(Value::Record(fields)))
            })
            .collect();
        Self { label, rows }
    }
}

impl World {
    /// A foreign reference never falls back to the current space on denial.
    pub(crate) fn space_members(
        &self,
        session: &Session,
        reference: Option<&Value>,
    ) -> Result<MemberSnapshot, UnavailableReason> {
        use UnavailableReason::Refused;
        match reference {
            Some(Value::Reference(Reference::Row(key))) => {
                if let Some(read) = self.references.get(key) {
                    if read.viewer_role(session).is_ok_and(|r| r >= Role::Reader) {
                        return read.members.clone().ok_or(Refused);
                    }
                    return Err(read.get(session).err().unwrap_or(Refused));
                }
                if !self.rows.contains_key(key) {
                    return Err(Refused);
                }
            }
            Some(Value::Reference(Reference::Handle(id))) => {
                if let Some((reader, members)) = self.instance_members.get(id) {
                    return session
                        .is_reader(reader)
                        .then(|| members.clone())
                        .ok_or(Refused);
                }
                if !self.instance_roles.get(id).is_some_and(|(reader, role)| {
                    session.is_reader(reader) && *role >= Role::Reader
                }) {
                    return Err(Refused);
                }
            }
            None | Some(Value::Record(_)) => {}
            Some(Value::Reason(reason)) => return Err(*reason),
            _ => return Err(Refused),
        }
        session.members.clone().ok_or(Refused)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl World {
    /// Refreshes a foreign handle at the source's durable head. An absent
    /// instance or a lost role must also discard an earlier projection.
    pub fn project_instance_members(
        &mut self,
        source: &commonfabric_core_store::two_commit::Space<'_>,
        instance: Id,
        reader: &str,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Result<(), crate::Refusal> {
        use crate::Refusal::Refused;
        self.instance_members.remove(&instance);
        self.instance_roles.remove(&instance);
        let store = source.store();
        if store
            .space_genesis()
            .map_err(|_| Refused)?
            .is_some_and(|g| g.space_id != source.id())
            || store
                .read(|s| s.instance(instance))
                .map_err(|_| Refused)?
                .is_none()
        {
            return Err(Refused);
        }
        let snapshot = MemberSnapshot::project(store, reader, labels)?;
        self.instance_members
            .insert(instance, (reader.into(), snapshot));
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl MemberSnapshot {
    /// Outside the source space the destination has no implicit SPACE-10
    /// check. Carry the source readers as one confidentiality clause.
    pub(crate) fn project(
        store: &commonfabric_core_store::binding::Store,
        reader: &str,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Result<Self, crate::Refusal> {
        use crate::Refusal::Refused;
        use commonfabric_core_kernel::{Atom, Label};
        use commonfabric_core_store::{events::PrincipalId, members::Subject, space::AdminChange};
        let actor = PrincipalId(
            commonfabric_core_identity::parse_mldsa65_did(reader).map_err(|_| Refused)?,
        );
        if !store.members().me(actor).is_some_and(|m| m.role.can_read())
            || store
                .admin_changes(0)
                .map_err(|_| Refused)?
                .iter()
                .any(|(_, _, c)| matches!(c, AdminChange::Delete))
        {
            return Err(Refused);
        }
        let mut current = std::collections::BTreeSet::new();
        for change in store.member_changes().map_err(|_| Refused)? {
            if change.after.is_some() {
                current.insert(change.subject);
            } else {
                current.remove(&change.subject);
            }
        }
        let mut entries = current
            .into_iter()
            .map(|subject| store.members().entry(subject).ok_or(Refused))
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_unstable_by_key(|entry| entry.member.changed_at);
        let mut readers = vec![];
        let mut everyone = false;
        for entry in &entries {
            if entry.member.role.can_read() {
                match entry.member.subject {
                    Subject::Everyone => everyone = true,
                    Subject::Principal(id) => {
                        readers.push(Atom::User(MlDsa65Did::from_digest(id.0).to_string()))
                    }
                }
            }
        }
        let label = if everyone {
            labels.public()
        } else {
            labels
                .intern(Label {
                    confidentiality: vec![readers],
                    integrity: vec![],
                })
                .map_err(|_| Refused)?
        };
        let entries = entries
            .into_iter()
            .map(SpaceMember::from)
            .collect::<Vec<_>>();
        Ok(Self::new(&entries, label))
    }
}
