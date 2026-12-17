//! A socket's identifiers are scoped by the space that sent them. A hit
//! establishes identity only. Event execution still checks current clearance.

use std::collections::BTreeSet;

use commonfabric_core_abi::{
    Core,
    resolve::{Kind, Resolved},
};
use commonfabric_core_exec::{Datum, Reference, RowKey, Value};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::binding::Store;

use super::{Identifier, Resolver, Target};
use crate::protocol::{EventMessage, ReasonClass};

#[derive(Default)]
pub struct SessionIds {
    known: BTreeSet<(Identifier, Identifier)>,
    order: std::collections::VecDeque<(Identifier, Identifier)>,
}

impl SessionIds {
    /// Records a released identifier only on the session that received it.
    pub fn sent(&mut self, space: Identifier, id: Identifier) {
        // Eviction fails closed. A fresh delivery restores the identifier.
        const MAX_IDENTIFIERS: usize = 65_536;
        let key = (space, id);
        if self.known.insert(key) {
            self.order.push_back(key);
            if self.order.len() > MAX_IDENTIFIERS {
                self.known.remove(&self.order.pop_front().unwrap());
            }
        }
    }

    pub fn resolved(&mut self, result: &Resolved) {
        if let Resolved::Found {
            space,
            entity,
            kind,
            ..
        } = result
        {
            self.sent(*space, *entity);
            if let Kind::OwnedRow { instance } = kind {
                self.sent(*space, *instance);
            }
        }
    }

    pub fn contains(&self, space: Identifier, id: Identifier) -> bool {
        self.known.contains(&(space, id))
    }

    /// Provisional owners are validated against predecessor receipts by the
    /// executor. A literal identifier always needs a prior delivery.
    pub fn permits(&self, event: &EventMessage) -> bool {
        self.permits_arguments(event, false)
    }

    fn permits_arguments(&self, event: &EventMessage, installed: bool) -> bool {
        let Ok(space) = Identifier::try_from(event.space.as_slice()) else {
            return false;
        };
        let known =
            |bytes: &[u8]| Identifier::try_from(bytes).is_ok_and(|id| self.contains(space, id));
        if (!installed && !known(&event.instance))
            || event
                .owning_row
                .as_deref()
                .is_some_and(|id| id.len() == 32 && !known(id))
        {
            return false;
        }
        let label = LabelDictionary::new().public();
        let Some(inputs) = commonfabric_core_abi::Core::session_inputs(
            &event.session_values,
            &label,
            &Default::default(),
        ) else {
            return false;
        };
        if !inputs
            .iter()
            .all(|((row, _), v)| self.contains(space, *row.id.as_bytes()) && self.known(space, v))
        {
            return false;
        }
        if event.arguments.is_empty() {
            return true;
        }
        Core::pending_arguments(&event.arguments, &label)
            .is_some_and(|args| self.known(space, &args))
    }

    fn known(&self, space: Identifier, value: &Datum) -> bool {
        let check = |v| self.known(space, v);
        match &*value.value {
            Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => {
                self.contains(space, *row.id.as_bytes())
            }
            Value::Reference(Reference::ExternalInstance(target)) => {
                target.0 != space && self.contains(target.0, *target.1.as_bytes())
            }
            Value::Reference(Reference::Handle(id)) => self.contains(space, *id.as_bytes()),
            Value::Record(fields) => fields.values().all(check),
            Value::Array(items) | Value::Set(items) => items.iter().all(check),
            Value::Some(item) | Value::Union { payload: item, .. } => check(item),
            Value::Map(entries) => entries.iter().all(|(k, v)| check(k) && check(v)),
            _ => true,
        }
    }
}

impl Resolver<'_> {
    /// Decodes a handler record using the installed declaration. A literal
    /// reference needs prior delivery. Text never updates session history.
    pub fn event_arguments(
        &self,
        store: &Store,
        ids: &SessionIds,
        event: &EventMessage,
    ) -> Result<Datum, ReasonClass> {
        self.checked_arguments(store, ids, event, false)
    }
    pub(crate) fn checked_arguments(
        &self,
        store: &Store,
        ids: &SessionIds,
        event: &EventMessage,
        installed: bool,
    ) -> Result<Datum, ReasonClass> {
        use ReasonClass::{Invalid, NotFound, Unavailable};
        if self.access(store).is_none()
            || event.space != self.space
            || !ids.permits_arguments(event, installed)
        {
            return Err(NotFound);
        }
        let id = Id::from_bytes(event.instance.as_slice().try_into().map_err(|_| Invalid)?);
        let Some(Target::Instance(instance)) = self.target(store, id).map_err(|_| Unavailable)?
        else {
            return Err(NotFound);
        };
        if event.plan.is_some_and(|hash| hash != instance.plan.0) {
            return Err(Invalid);
        }
        let plan = super::Declarations::load(store, instance.plan).map_err(|_| Unavailable)?;
        let ty = plan
            .plan
            .handlers
            .get(&HandlerId(event.handler))
            .ok_or(NotFound)?
            .argument_row_type;
        let value = Core::pending_arguments(&event.arguments, &LabelDictionary::new().public())
            .ok_or(Invalid)?;
        self.argument(store, &plan.plan, ty, &value)
    }

    /// Resolves strings only where the verified handler declares a reference.
    /// The handler receives the permanent identifier even for a mutable name.
    fn argument(
        &self,
        store: &Store,
        plan: &ExecutablePlan,
        ty: TypeId,
        value: &Datum,
    ) -> Result<Datum, ReasonClass> {
        use ReasonClass::{Invalid, NotFound, Unavailable};
        let child = |ty, v: &Datum| self.argument(store, plan, ty, v);
        let converted = match (plan.types.get(ty.0 as usize).ok_or(Invalid)?, &*value.value) {
            (TypeDef::Row { fields }, Value::Record(record)) => {
                let mut out = record.clone();
                for (&id, v) in &mut out {
                    *v = child(fields.get(&FieldId(id)).ok_or(Invalid)?.ty, v)?;
                }
                Value::Record(out)
            }
            (TypeDef::Record { fields }, Value::Record(record)) => {
                let mut out = record.clone();
                for (id, v) in &mut out {
                    *v = child(fields.get(id).ok_or(Invalid)?.ty, v)?;
                }
                Value::Record(out)
            }
            (TypeDef::Array { element }, Value::Array(items)) => Value::Array(
                items
                    .iter()
                    .map(|v| child(*element, v))
                    .collect::<Result<_, _>>()?,
            ),
            (TypeDef::Set { element }, Value::Set(items)) => Value::Set(
                items
                    .iter()
                    .map(|v| child(*element, v))
                    .collect::<Result<_, _>>()?,
            ),
            (TypeDef::Optional { value: inner }, Value::Some(v)) => Value::Some(child(*inner, v)?),
            (TypeDef::Union { cases }, Value::Union { tag, payload }) => Value::Union {
                tag: *tag,
                payload: child(*cases.get(tag).ok_or(Invalid)?, payload)?,
            },
            (TypeDef::Map { key, value }, Value::Map(items)) => Value::Map(
                items
                    .iter()
                    .map(|(k, v)| Ok((child(*key, k)?, child(*value, v)?)))
                    .collect::<Result<_, ReasonClass>>()?,
            ),
            (TypeDef::Reference { kind }, Value::Text(text)) => {
                let text = String::from_utf16(&text.to_utf16()).map_err(|_| NotFound)?;
                let (entity, target) = match self.resolve(store, &text) {
                    Resolved::Found { entity, kind, .. } => (entity, kind),
                    Resolved::NotFound => return Err(NotFound),
                    Resolved::Unavailable { .. } => return Err(Unavailable),
                };
                let id = Id::from_bytes(entity);
                let Some(Target::Row(key, _, _)) =
                    self.target(store, id).map_err(|_| Unavailable)?
                else {
                    return Err(NotFound);
                };
                if key.lineage != plan.header.lineage {
                    return Err(NotFound);
                }
                let row = RowKey {
                    relation: key.relation,
                    id,
                };
                let row_type = plan.relations.get(&key.relation).ok_or(NotFound)?.row_type;
                Value::Reference(match (kind, target) {
                    (RefKind::RowRef { row_type: t }, Kind::Row | Kind::OwnedRow { .. })
                        if *t == row_type =>
                    {
                        Reference::Row(row)
                    }
                    (
                        RefKind::FieldRef { row_type: t, field }
                        | RefKind::Writable { row_type: t, field },
                        Kind::Field { path },
                    ) if *t == row_type && path.last() == Some(field) => Reference::Field {
                        row,
                        field: *field,
                        writable: matches!(kind, RefKind::Writable { .. }),
                    },
                    _ => return Err(NotFound),
                })
            }
            _ => return Ok(value.clone()),
        };
        Ok(Datum::new(converted, value.label.clone()))
    }
}

impl SessionIds {
    fn rows(&mut self, space: Identifier, bytes: &[u8], delta: bool) {
        if let Some(ids) = commonfabric_core_abi::resolve::released_rows(bytes, delta) {
            for id in ids {
                self.sent(space, id);
            }
        }
    }

    /// The socket records only deliveries selected for transmission, after
    /// backpressure has discarded superseded frames.
    pub(crate) fn delivery(&mut self, space: Identifier, message: &crate::protocol::ServerMessage) {
        use crate::protocol::{Disposition, Outcome, ServerMessage, Shown, call};
        let mut mounted = |table: &[u8], delta| {
            if let Some(ids) = commonfabric_core_abi::resolve::released_mounts(table, delta) {
                for id in ids {
                    self.sent(space, id);
                }
            }
        };
        match message {
            ServerMessage::First(m) => {
                mounted(&m.dictionaries.identifiers, false);
                for rows in [&m.rows, &m.support_rows] {
                    self.rows(space, rows, false);
                }
                if let Some((actual, instance)) =
                    commonfabric_core_abi::resolve::first_target(&m.dictionaries.identifiers)
                    && actual == space
                {
                    self.sent(space, instance);
                }
            }
            ServerMessage::Frame(m) => {
                mounted(&m.dictionaries.identifiers, true);
                for delta in &m.deltas {
                    self.rows(space, &delta.delta, true);
                }
                for reply in &m.replies {
                    if let Outcome::Receipt(receipt) = &reply.kind
                        && let Disposition::Committed { minted, result, .. } = &receipt.disposition
                    {
                        for row in minted {
                            self.sent(space, row.id);
                        }
                        if let Shown::Value(call::Value::Ref(id)) = result {
                            self.sent(space, *id);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
