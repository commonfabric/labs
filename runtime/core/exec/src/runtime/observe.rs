//! Clearance-filtered observations of a trusted trace.

use commonfabric_core_kernel::{Clearance, LabelDictionary};

use super::{Change, CollectionEdit, Datum, PolicyError, Reference, Run, RunFault, Value};

/// A readable observation or the uniform refusal shared by results and faults.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Visible<T> {
    Readable(T),
    Refused,
}

/// The caller-visible payload of a value or a staged change. Nested refusals
/// preserve readable shape, and dictionary-local label identifiers stay opaque.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projected(String);

/// The delivery record after projecting through an observer's kernel clearance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisibleRun {
    pub outcome: Visible<Result<Projected, RunFault>>,
    pub changes: Vec<Projected>,
    pub fuel: Visible<u64>,
}

impl VisibleRun {
    /// Produces deterministic comparison bytes for an oracle replay.
    pub fn comparison_bytes(&self) -> Vec<u8> {
        format!("{self:?}").into_bytes()
    }
}

impl Run {
    /// Reports whether the handler stored a file whose bytes belong to a
    /// space other than `space`. EFFECT-56 refuses such an event. The host
    /// checks this before it stages anything the run changed.
    pub fn stores_foreign_file(&self, space: &[u8; 32]) -> bool {
        self.changes.iter().any(|entry| match &entry.change {
            Change::Set(_, _, value) => value.value.holds_foreign_file(space),
            Change::Create(_, row) => row
                .fields
                .values()
                .any(|value| value.value.holds_foreign_file(space)),
            _ => false,
        })
    }

    /// Projects a trusted run record for a caller, sink, or other viewer.
    pub fn visible_to(
        &self,
        viewer: &Clearance,
        labels: &mut LabelDictionary,
    ) -> Result<VisibleRun, PolicyError> {
        let mut projection = Projection { labels, viewer };
        let outcome = match &self.result {
            Ok(value) => match projection.value(value)? {
                Visible::Readable(value) => Visible::Readable(Ok(value)),
                Visible::Refused => Visible::Refused,
            },
            Err(fault) if projection.labels.can_access_id(viewer, &fault.label)? => {
                Visible::Readable(Err(fault.fault.clone()))
            }
            Err(_) => Visible::Refused,
        };
        let mut changes = Vec::new();
        for entry in &self.changes {
            if projection.labels.can_access_id(viewer, &entry.label)? {
                changes.push(projection.change(&entry.change)?);
            }
        }
        let fuel = if projection.labels.can_access_id(viewer, &self.fuel_label)? {
            Visible::Readable(self.fuel_used)
        } else {
            Visible::Refused
        };
        Ok(VisibleRun {
            outcome,
            changes,
            fuel,
        })
    }
}

struct Projection<'a> {
    labels: &'a mut LabelDictionary,
    viewer: &'a Clearance,
}

impl Projection<'_> {
    /// Checks each compound shape or leaf before exposing its data.
    fn value(&mut self, value: &Datum) -> Result<Visible<Projected>, PolicyError> {
        if !self.labels.can_access_id(self.viewer, &value.label)? {
            return Ok(Visible::Refused);
        }
        let body = match &*value.value {
            Value::Record(fields) => format!("Record{:?}", self.fields(fields.iter())?),
            Value::Object(fields) => format!(
                "Object{:?}",
                self.fields(fields.iter().map(|(key, value)| (key, value)))?
            ),
            Value::Array(values) => format!("Array{:?}", self.values(values)?),
            Value::Set(values) => format!("Set{:?}", self.values(values)?),
            Value::Map(entries) => {
                let entries = entries
                    .iter()
                    .map(|(key, value)| Ok((self.value(key)?, self.value(value)?)))
                    .collect::<Result<Vec<_>, PolicyError>>()?;
                format!("Map{entries:?}")
            }
            Value::Some(value) => format!("Some({:?})", self.value(value)?),
            Value::Union { tag, payload } => format!("Union({tag}, {:?})", self.value(payload)?),
            Value::Reference(Reference::Pattern { use_id, bindings }) => {
                format!("Pattern({use_id:?}, {:?})", self.fields(bindings.iter())?)
            }
            leaf => format!("{leaf:?}"),
        };
        Ok(Visible::Readable(Projected(body)))
    }

    fn values(&mut self, values: &[Datum]) -> Result<Vec<Visible<Projected>>, PolicyError> {
        values.iter().map(|value| self.value(value)).collect()
    }

    fn fields<'a, K: 'a>(
        &mut self,
        fields: impl Iterator<Item = (&'a K, &'a Datum)>,
    ) -> Result<Vec<(&'a K, Visible<Projected>)>, PolicyError> {
        fields
            .map(|(key, value)| Ok((key, self.value(value)?)))
            .collect()
    }

    fn change(&mut self, change: &Change) -> Result<Projected, PolicyError> {
        let body = match change {
            Change::Set(row, field, value) => {
                format!("Set({row:?}, {field:?}, {:?})", self.value(value)?)
            }
            Change::Create(key, row) => {
                format!("Create({key:?}, {:?})", self.fields(row.fields.iter())?)
            }
            Change::MoveAfter(key, anchor) => format!("MoveAfter({key:?}, {anchor:?})"),
            Change::Remove(key) => format!("Remove({key:?})"),
            Change::Send(target, value) => format!("Send({target:?}, {:?})", self.value(value)?),
            Change::Enqueue(target, value) => {
                format!("Enqueue({target:?}, {:?})", self.value(value)?)
            }
            Change::SendMember(member, interface, verb, event) => format!(
                "SendMember({:?}, {interface:?}, {verb:?}, {:?})",
                self.value(member)?,
                self.value(event)?
            ),
            Change::SendVerb(reference, event) => format!(
                "SendVerb({:?}, {:?})",
                self.value(reference)?,
                self.value(event)?
            ),
            Change::Collection(change) => self.collection(change)?,
            Change::CreateInstance { target, instance } => format!(
                "CreateInstance({:?}, {:?})",
                self.value(target)?,
                self.value(instance)?
            ),
        };
        Ok(Projected(body))
    }

    fn collection(&mut self, change: &CollectionEdit) -> Result<String, PolicyError> {
        Ok(match change {
            CollectionEdit::Append {
                collection,
                value,
                occurrence,
            } => format!(
                "Append({:?}, {:?}, {:?})",
                self.value(collection)?,
                self.value(value)?,
                self.value(occurrence)?
            ),
            CollectionEdit::Insert {
                collection,
                value,
                before,
                occurrence,
            } => format!(
                "Insert({:?}, {:?}, {:?}, {:?})",
                self.value(collection)?,
                self.value(value)?,
                self.value(before)?,
                self.value(occurrence)?
            ),
            CollectionEdit::Move {
                collection,
                occurrence,
                before,
            } => format!(
                "Move({:?}, {:?}, {:?})",
                self.value(collection)?,
                self.value(occurrence)?,
                before.as_ref().map(|value| self.value(value)).transpose()?
            ),
            CollectionEdit::Remove {
                collection,
                occurrence,
            } => format!(
                "RemoveOccurrence({:?}, {:?})",
                self.value(collection)?,
                self.value(occurrence)?
            ),
        })
    }
}
