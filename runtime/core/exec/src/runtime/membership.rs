//! SPACE-21 snapshots carry only live entries. Entry IDs are expanded to the
//! same fixed-width row keys used by the directory projection.

use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, Text, TypeDef, TypeId, UnavailableReason},
};
use commonfabric_core_kernel::{KernelFault, LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::Role;
use std::rc::Rc;

use super::{Datum, Reference, Value, World};
use crate::cfc::Session;

/// The subject in a pattern's membership snapshot. Group names include the
/// space and the selection within it.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum MemberSubject {
    Group(Text),
    Principal([u8; 32]),
    Everyone,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpaceMember {
    pub id: Id,
    pub subject: MemberSubject,
    pub role: Role,
}

#[cfg(not(target_arch = "wasm32"))]
impl From<commonfabric_core_store::members::Subject> for MemberSubject {
    fn from(subject: commonfabric_core_store::members::Subject) -> Self {
        use commonfabric_core_store::members::{Group, Side, Subject};
        match subject {
            Subject::Everyone => MemberSubject::Everyone,
            Subject::Principal(p) => MemberSubject::Principal(p.0),
            Subject::Group(group) => {
                let name = match group {
                    Group::Members { space, at_least } => format!(
                        "members/{}/{}",
                        MlDsa65Did::from_digest(space),
                        at_least.name()
                    ),
                    Group::List {
                        space,
                        instance,
                        side,
                        list,
                    } => {
                        let side = match side {
                            Side::Input => "input",
                            Side::State => "state",
                            Side::Output => "output",
                        };
                        format!(
                            "list/{}/{}/{side}/{list}",
                            MlDsa65Did::from_digest(space),
                            Id::from_bytes(instance)
                        )
                    }
                };
                MemberSubject::Group(Text::from(name.as_str()))
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<commonfabric_core_store::members::MemberEntry> for SpaceMember {
    fn from(entry: commonfabric_core_store::members::MemberEntry) -> Self {
        Self {
            id: Id::from_bytes(commonfabric_core_ir::bundle::content_hash(&entry.id)),
            subject: entry.member.subject.into(),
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
    group_count: usize,
}

impl MemberSnapshot {
    /// Groups sort first. Skip them in constant time for a two-column plan.
    /// The caller can check and charge the length before projecting any row.
    pub(crate) fn for_plan(
        &self,
        plan: &ExecutablePlan,
        row: TypeId,
    ) -> impl ExactSizeIterator<Item = (Id, Datum)> {
        let groups = match &plan.types[row.0 as usize] {
            TypeDef::Record { fields } => fields.len() == 3,
            TypeDef::Row { fields } => fields.len() == 3,
            _ => false,
        };
        let start = if groups { 0 } else { self.group_count };
        self.rows[start..].iter().map(move |(id, row)| {
            if groups {
                return (*id, row.clone());
            }
            // Columns follow name order. Without group, role and subject
            // move from 1 and 2 to 0 and 1.
            let Value::Record(fields) = &*row.value else {
                unreachable!()
            };
            let pair = fields.iter().map(|(k, v)| (k - 1, v.clone())).collect();
            (*id, Datum::new(Value::Record(pair), row.label.clone()))
        })
    }

    /// The rows are in the order of the members' identities, with `everyone`
    /// last. So a change of a role moves no row, and a reader that asks for one
    /// page after the other misses none that stays (READ-21).
    pub fn new(entries: &[SpaceMember], label: TimedLabel) -> Self {
        let datum = |v| Datum::new(v, label.clone());
        let mut entries: Vec<_> = entries.iter().collect();
        entries.sort_unstable_by_key(|entry| &entry.subject);
        let mut group_count = 0;
        let rows = entries
            .into_iter()
            .map(|entry| {
                let mut fields = commonfabric_core_ir::plan::PlanTable::new();
                fields.insert(1, datum(role_value(entry.role)));
                match &entry.subject {
                    MemberSubject::Principal(subject) => {
                        fields.insert(
                            2,
                            datum(Value::Principal(Text::from(
                                MlDsa65Did::from_digest(*subject).as_str(),
                            ))),
                        );
                    }
                    MemberSubject::Group(name) => {
                        group_count += 1;
                        fields.insert(0, datum(Value::Text(name.clone())));
                    }
                    MemberSubject::Everyone => {}
                }
                (entry.id, datum(Value::Record(fields)))
            })
            .collect();
        Self {
            label,
            rows,
            group_count,
        }
    }
}

impl World {
    /// For a row that came with an export, read membership through the
    /// same instance as the export, for the same viewer.
    fn row_provider(&self, session: &Session, reference: Option<&Value>) -> Option<Value> {
        let Value::Reference(Reference::Row(key)) = reference? else {
            return None;
        };
        let read = self.references.get(key)?;
        let provider = read.provider?;
        read.get(session).ok()?;
        Some(Value::Reference(Reference::Handle(provider)))
    }

    /// LANG-125 uses the same audience as members, even when the plan
    /// requests only the role. SPACE-10 is implicit for local reads.
    pub(super) fn my_role(
        &self,
        session: &Session,
        reference: Option<&Value>,
        labels: &mut LabelDictionary,
    ) -> Result<(Option<Role>, TimedLabel), KernelFault> {
        let local = || (session.viewer_role, Some(labels.public()));
        let provider = self.row_provider(session, reference);
        let (role, audience) = match provider.as_ref().or(reference) {
            None | Some(Value::Record(_)) => local(),
            Some(Value::Reference(Reference::Row(key))) => match self.references.get(key) {
                Some(read) => (
                    read.viewer_role(session).ok(),
                    read.members.as_ref().map(|m| m.label.clone()),
                ),
                None if self.rows.contains_key(key) => local(),
                None => (None, None),
            },
            Some(Value::Reference(Reference::Handle(id))) => match self.instance_roles.get(id) {
                Some((reader, role, audience)) if session.is_reader(reader) => {
                    (*role, Some(audience.clone()))
                }
                None if self.withheld.withholds(id) => {
                    self.withheld.read_instance(id);
                    (None, None)
                }
                None if self.member_values.keys().any(|(member, _, _)| member == id) => {
                    (session.viewer_role, None)
                }
                _ => (None, None),
            },
            _ => (None, None),
        };
        let label = match (role, audience) {
            (Some(Role::Reader | Role::Writer | Role::Owner), Some(label)) => label,
            _ => session.viewer_label(labels)?,
        };
        Ok((role, label))
    }

    /// A foreign reference never falls back to the current space on denial.
    pub(crate) fn space_members(
        &self,
        session: &Session,
        reference: Option<&Value>,
        labels: &mut LabelDictionary,
    ) -> Result<MemberSnapshot, UnavailableReason> {
        use UnavailableReason::Refused;
        let provider = self.row_provider(session, reference);
        match provider.as_ref().or(reference) {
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
                if self.withheld.withholds(id) {
                    self.withheld.read_instance(id);
                    return Err(Refused);
                }
                if let Some((reader, members)) = self.instance_members.get(id) {
                    return session
                        .is_reader(reader)
                        .then(|| members.clone())
                        .ok_or(Refused);
                }
                let Some((reader, role, audience)) = self.instance_roles.get(id) else {
                    return Err(Refused);
                };
                if !session.is_reader(reader) || role.is_none_or(|role| role < Role::Reader) {
                    return Err(Refused);
                }
                let mut members = session.members.clone().ok_or(Refused)?;
                members.label = labels
                    .join_ids(&members.label, audience)
                    .map_err(|_| Refused)?;
                return Ok(members);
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
    /// SPACE-16 lets an authenticated sender read their own role even
    /// when the source refuses the roster and every export.
    pub fn project_sender(
        &mut self,
        instance: Id,
        reader: &str,
        labels: &mut LabelDictionary,
    ) -> Result<(), KernelFault> {
        use commonfabric_core_kernel::{Atom, Label};

        let viewer = labels.intern(Label {
            confidentiality: vec![vec![Atom::User(reader.into())]],
            integrity: vec![],
        })?;
        self.instance_members.remove(&instance);
        self.instance_roles
            .insert(instance, (reader.into(), Some(Role::Sender), viewer));
        Ok(())
    }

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
        let role = MemberSnapshot::source_role(store, reader)?;
        if role == Role::Sender {
            self.project_sender(instance, reader, labels)
                .map_err(|_| Refused)?;
            return Err(Refused);
        }
        let snapshot = MemberSnapshot::for_role(store, role, labels)?;
        self.instance_roles.insert(
            instance,
            (reader.into(), Some(role), snapshot.label.clone()),
        );
        self.instance_members
            .insert(instance, (reader.into(), snapshot));
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl MemberSnapshot {
    /// Outside the source space the destination has no implicit SPACE-10
    /// check. Carry the source readers as one confidentiality clause.
    pub fn project(
        store: &commonfabric_core_store::binding::Store,
        reader: &str,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Result<Self, crate::Refusal> {
        Self::for_role(store, Self::source_role(store, reader)?, labels)
    }

    fn source_role(
        store: &commonfabric_core_store::binding::Store,
        reader: &str,
    ) -> Result<Role, crate::Refusal> {
        use crate::Refusal::Refused;
        use commonfabric_core_store::{events::PrincipalId, space::AdminChange};
        let actor = PrincipalId(
            commonfabric_core_identity::parse_mldsa65_did(reader).map_err(|_| Refused)?,
        );
        let role = crate::space_instance::role(store.members(), actor).ok_or(Refused)?;
        if store
            .admin_changes(0)
            .map_err(|_| Refused)?
            .iter()
            .any(|(_, _, c)| matches!(c, AdminChange::Delete))
        {
            return Err(Refused);
        }
        Ok(role)
    }

    fn for_role(
        store: &commonfabric_core_store::binding::Store,
        role: Role,
        labels: &mut LabelDictionary,
    ) -> Result<Self, crate::Refusal> {
        use crate::Refusal::Refused;
        use commonfabric_core_kernel::{Atom, Label};
        use commonfabric_core_store::members::Subject;
        if !role.can_read() {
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
        let entries = current
            .into_iter()
            .map(|subject| store.members().entry(subject).ok_or(Refused))
            .collect::<Result<Vec<_>, _>>()?;
        let mut readers = vec![];
        let mut everyone = false;
        for entry in &entries {
            if entry.member.role.can_read() {
                match entry.member.subject {
                    Subject::Everyone => everyone = true,
                    Subject::Group(_) => {}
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        availability::{Reason, Unavailable},
        client::{BrowserPolicy, BrowserSession},
        runtime::{ReferenceRead, RowKey},
    };
    use commonfabric_core_ir::plan::RelationId;
    use commonfabric_core_kernel::{Atom, Label};

    fn session(role: Option<Role>, labels: &LabelDictionary) -> Session {
        BrowserPolicy {
            viewer_role: role,
            ..Default::default()
        }
        .session(
            &BrowserSession {
                principal: "Ada".into(),
                id: vec![],
            },
            0,
            labels,
        )
        .unwrap()
        .0
    }

    fn audience(labels: &mut LabelDictionary, users: &[&str]) -> TimedLabel {
        labels
            .intern(Label {
                confidentiality: vec![
                    users
                        .iter()
                        .map(|user| Atom::User((*user).into()))
                        .collect(),
                ],
                integrity: vec![],
            })
            .unwrap()
    }

    #[test]
    fn only_readers_can_use_their_role_in_a_shared_write_without_loading_members() {
        let mut labels = LabelDictionary::new();
        let space = labels.public();
        let viewer = audience(&mut labels, &["Ada"]);
        for (role, shared) in [
            (None, false),
            (Some(Role::Sender), false),
            (Some(Role::Reader), true),
            (Some(Role::Writer), true),
            (Some(Role::Owner), true),
        ] {
            let session = session(role, &labels);
            let (actual, label) = World::default()
                .my_role(&session, None, &mut labels)
                .unwrap();
            assert_eq!(actual, role);
            assert_eq!(&label, if shared { &space } else { &viewer });
            assert_eq!(labels.can_write_ids(&label, &space), Ok(shared));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_returned_row_uses_the_membership_of_its_provider() {
        let mut labels = LabelDictionary::new();
        let viewer = session(Some(Role::Owner), &labels);
        let source = audience(&mut labels, &["Ada", "Bob"]);
        let id = Id::from_bytes([3; 32]);
        let key = RowKey {
            relation: RelationId(1),
            id: Id::from_bytes([4; 32]),
        };
        let row = crate::Row {
            existence: source.clone(),
            fields: Default::default(),
        };
        let mut world = World::default();
        crate::eval::member::receive(
            &mut world,
            &viewer,
            id,
            [(key.clone(), row)].into(),
            &mut labels,
        )
        .unwrap();
        let reference = Value::Reference(Reference::Row(key));
        for reader in ["Ada", "Bob"] {
            world
                .instance_roles
                .insert(id, (reader.into(), Some(Role::Reader), source.clone()));
            world.instance_members.insert(
                id,
                (reader.into(), MemberSnapshot::new(&[], source.clone())),
            );
            let (role, mark) = world
                .my_role(&viewer, Some(&reference), &mut labels)
                .unwrap();
            let members = world.space_members(&viewer, Some(&reference), &mut labels);
            if reader == "Ada" {
                assert_eq!(role, Some(Role::Reader));
                assert_eq!(mark, source);
                assert_eq!(members.unwrap().label, source);
            } else {
                assert_eq!(role, None);
                assert!(matches!(members, Err(UnavailableReason::Refused)));
            }
        }
    }

    #[test]
    fn foreign_roles_require_the_source_audience_and_the_authenticated_viewer() {
        let mut labels = LabelDictionary::new();
        let session = session(Some(Role::Owner), &labels);
        let viewer = audience(&mut labels, &["Ada"]);
        let source = audience(&mut labels, &["Ada", "Bob"]);
        let local = labels.public();
        let id = Id::from_bytes([1; 32]);
        let key = RowKey {
            relation: RelationId(1),
            id,
        };
        let row = Value::Reference(Reference::Row(key.clone()));
        let handle = Value::Reference(Reference::Handle(id));
        let mut world = World::default();
        for (reader, role, expected, label) in [
            ("Ada", Some(Role::Reader), Some(Role::Reader), &source),
            ("Ada", Some(Role::Sender), Some(Role::Sender), &viewer),
            ("Ada", None, None, &viewer),
            ("Bob", Some(Role::Writer), None, &viewer),
        ] {
            let mut read = ReferenceRead::new(
                reader.into(),
                Err(Unavailable {
                    reason: Reason::Refused,
                    label: local.clone(),
                }),
            );
            read.role = role;
            world.references.insert(key.clone(), read);
            let (_, missing) = world.my_role(&session, Some(&row), &mut labels).unwrap();
            assert_eq!(missing, viewer);
            world.references.get_mut(&key).unwrap().members =
                Some(MemberSnapshot::new(&[], source.clone()));
            world
                .instance_roles
                .insert(id, (reader.into(), role, source.clone()));
            for reference in [&row, &handle] {
                let (actual, mark) = world
                    .my_role(&session, Some(reference), &mut labels)
                    .unwrap();
                assert_eq!(actual, expected);
                assert_eq!(&mark, label);
                assert_eq!(labels.can_write_ids(&mark, &local), Ok(false));
            }
        }
    }
}
