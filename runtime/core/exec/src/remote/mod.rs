//! A bound stage carries values and canonical evidence across dictionaries.

#![cfg(any(feature = "server", not(target_arch = "wasm32")))]

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{FactoredLabel, LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::Value as Stored;

use crate::{Datum, Reference, Value, client};

#[cfg(not(target_arch = "wasm32"))]
mod source;
mod wire;
#[cfg(not(target_arch = "wasm32"))]
pub use source::{LeasePolicy, Stage, Subscription};

/// A missing source remains distinguishable from an explicit denial.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Refusal,
    /// Refused because of this limit.
    Limit(&'static str),
    Unavailable(Missing),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Missing {
    Binding,
    Lease,
    Unreachable,
    Generation,
    Gap,
    Obsolete,
}

pub type Outcome<T> = Result<T, Failure>;
pub type Key = [u8; 32];
pub type Evidence = Arc<FactoredLabel>;

/// A clearance handle is resolved by the authenticated session at the source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteStageRequest {
    pub source_space: Key,
    pub generation: u64,
    pub export_view: ViewId,
    pub parameters: BTreeMap<ParameterId, RemoteField>,
    pub projected_fields: BTreeSet<FieldId>,
    pub window: u32,
    pub viewer_clearance: Key,
}

/// Nested values carry their individual labels in pre-order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteField {
    pub value: Option<Stored>,
    pub labels: Vec<Evidence>,
    pub references: BTreeMap<Key, RelationId>,
    pub wrapped: bool,
}

/// Keeps the row's authorship and reference evidence separate from its fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteRow {
    pub id: Id,
    pub owner: Key,
    pub issuer: Option<Key>,
    pub header: [Evidence; 5],
    pub label: Evidence,
    pub references: BTreeMap<FieldId, [Evidence; 3]>,
    pub fields: BTreeMap<FieldId, RemoteField>,
}

/// The existence label applies even when a successful query returns no rows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteStageResponse {
    pub source_space: Key,
    pub resource: Key,
    pub projection: Key,
    pub viewer_clearance: Key,
    pub rows: Vec<RemoteRow>,
    pub labels: Evidence,
    pub source_position: u64,
    pub generation: u64,
}

impl RemoteRow {
    pub(crate) fn evidence(&self) -> impl Iterator<Item = &Evidence> {
        self.header
            .iter()
            .chain([&self.label])
            .chain(self.references.values().flatten())
            .chain(self.fields.values().flat_map(|field| &field.labels))
    }
}

fn resolve(labels: &LabelDictionary, handle: &TimedLabel) -> Outcome<Evidence> {
    use commonfabric_core_kernel::{IntegrityAtom, Label};
    let label = labels.resolve(handle).map_err(|_| Failure::Refusal)?;
    // Only the originating deployment can attest a direct control copy.
    let local = |atom: &IntegrityAtom| {
        matches!(atom,
        IntegrityAtom::ExternalIngest(commonfabric_core_kernel::ExternalIngest::Channel { channel, .. })
            if channel == crate::runtime::DIRECT_EVENT)
    };
    if label.integrity().iter().any(local) {
        let mut integrity = label.integrity().to_vec();
        integrity.retain(|atom| !local(atom));
        let plain = Label {
            confidentiality: label.confidentiality().to_vec(),
            integrity,
        };
        return FactoredLabel::new(plain, label.exchange_units().to_vec())
            .map(Arc::new)
            .map_err(|_| Failure::Refusal);
    }
    Ok(Arc::new(label.clone()))
}

impl RemoteField {
    /// Encodes the declared durable type and retains evidence for every component.
    pub fn pack(
        plan: &ExecutablePlan,
        ty: &FieldType,
        datum: &Datum,
        labels: &LabelDictionary,
    ) -> Outcome<Self> {
        fn collect(
            field: &mut RemoteField,
            value: &Datum,
            labels: &LabelDictionary,
            depth: u8,
        ) -> Outcome<()> {
            if depth >= 32 {
                return Err(Failure::Refusal);
            }
            field.labels.push(resolve(labels, &value.label)?);
            if let Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) =
                &*value.value
            {
                field.references.insert(*row.id.as_bytes(), row.relation);
            }
            for child in value.children() {
                collect(field, child, labels, depth + 1)?;
            }
            Ok(())
        }
        let mut field = Self {
            wrapped: ty.optional
                && matches!(*datum.value, Value::Some(_))
                && !matches!(
                    plan.types.get(ty.ty.0 as usize),
                    Some(TypeDef::Optional { .. })
                ),
            value: if *datum.value == Value::Undefined {
                None
            } else {
                Some(client::encode_field(plan, ty.ty, datum).map_err(|_| Failure::Refusal)?)
            },
            labels: vec![],
            references: BTreeMap::new(),
        };
        collect(&mut field, datum, labels, 0)?;
        Ok(field)
    }

    /// Restores the type and interns all components in the destination dictionary.
    pub fn restore(
        &self,
        plan: &ExecutablePlan,
        ty: &FieldType,
        labels: &mut LabelDictionary,
    ) -> Outcome<Datum> {
        use commonfabric_core_kernel::Label;
        // The view decoder verifies the value shape and component count. Install
        // the full factored expressions before exposing any of the decoded data.
        let field = client::views::Field {
            wrapped: self.wrapped,
            reason: None,
            value: self.value.clone(),
            references: self
                .references
                .iter()
                .map(|(&id, &relation)| (id, relation))
                .collect(),
            labels: vec![Label::default(); self.labels.len()],
        };
        let mut value = field
            .restore(plan, ty, labels)
            .map_err(|_| Failure::Refusal)?;
        fn stamp(
            value: &mut Datum,
            evidence: &mut std::slice::Iter<'_, Evidence>,
            labels: &mut LabelDictionary,
        ) -> Outcome<()> {
            value.label = labels
                .intern((**evidence.next().ok_or(Failure::Refusal)?).clone())
                .map_err(|_| Failure::Refusal)?;
            let mut child = |item: &mut Datum| stamp(item, evidence, labels);
            match std::rc::Rc::make_mut(&mut value.value) {
                Value::Some(item) | Value::Union { payload: item, .. } => child(item)?,
                Value::Array(items) => items.iter_mut().try_for_each(child)?,
                Value::Record(fields) => fields.values_mut().try_for_each(child)?,
                _ => {}
            }
            Ok(())
        }
        stamp(&mut value, &mut self.labels.iter(), labels)?;
        Ok(value)
    }
}

/// Encodes failures separately from successful projections, including empty ones.
pub fn encode_reply(reply: Outcome<RemoteStageResponse>) -> Outcome<Vec<u8>> {
    use Failure::*;
    use Missing::*;
    let code = match reply {
        Ok(image) => return image.encode(),
        Err(Refusal | Limit(_)) => 0,
        Err(Unavailable(reason)) => match reason {
            Binding => 1,
            Lease => 3,
            Unreachable => 4,
            Generation => 5,
            Gap => 6,
            Obsolete => 7,
        },
    };
    Ok(vec![b'C', b'R', b'E', b'R', 1, code])
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteStageRequest {
    /// Checks the returned projection against this request after authenticated I/O.
    pub fn exchange(
        &self,
        send: impl FnOnce(&[u8]) -> std::io::Result<Vec<u8>>,
    ) -> Outcome<RemoteStageResponse> {
        use Failure::*;
        use Missing::*;
        let bytes = self.encode()?;
        let reply = send(&bytes).map_err(|_| Unavailable(Unreachable))?;
        if let [b'C', b'R', b'E', b'R', 1, code] = reply.as_slice() {
            return Err(Unavailable(match code {
                1 => Binding,
                3 => Lease,
                4 => Unreachable,
                5 => Generation,
                6 => Gap,
                7 => Obsolete,
                _ => return Err(Refusal),
            }));
        }
        let image = RemoteStageResponse::decode(&reply)?;
        if image.generation != self.generation {
            return Err(Unavailable(Generation));
        }
        let mut ids = BTreeSet::new();
        if image.source_space != self.source_space
            || image.viewer_clearance != self.viewer_clearance
            || image.projection != commonfabric_core_ir::bundle::content_hash(&bytes)
            || image.rows.len() > self.window as usize
            || image.rows.iter().any(|row| {
                !ids.insert(row.id)
                    || !row.fields.keys().eq(self.projected_fields.iter())
                    || row.references.keys().any(|id| !row.fields.contains_key(id))
                    || row.fields.values().any(|f| f.labels.is_empty())
            })
        {
            return Err(Refusal);
        }
        Ok(image)
    }
}
