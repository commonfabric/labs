//! Reads at the space writer's durable head. All misses share the same
//! externally visible result, including expired and inaccessible targets.

use super::*;
use crate::{
    auth::did,
    lifecycle::now,
    protocol::{ReadOptions, SubscribeMessage},
    resolve::{Resolver, space_instance},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{Atom, Clearance, Label, make_principal};
use commonfabric_core_store::{
    binding::Store,
    labels::{LabelPosition, LabelStore},
    schema::Value,
};
use std::collections::BTreeMap;

pub const ROW: u32 = 13;

/// The result contains no storage metadata, versions, indexes or owner keys.
#[derive(Debug, PartialEq, Eq)]
pub struct ReferencedRow {
    pub plan_hash: PlanHash,
    pub ty: Type,
    pub id: [u8; 32],
    pub existence: Label,
    pub fields: BTreeMap<u32, (Value, Label)>,
}

pub(crate) fn clearance(actor: PrincipalId, labels: &LabelStore) -> Clearance {
    Clearance::new(
        &make_principal(now() / 1000, &[Atom::User(did(&actor.0))]),
        &[],
        labels.position(),
    )
}

pub(crate) fn visible(store: &Store, actor: PrincipalId, labels: &LabelStore, id: Id) -> bool {
    match store
        .reader()
        .and_then(|mut r| r.read(|s| s.instance_label(id)))
    {
        Ok(None) => true,
        Ok(Some(class)) => labels
            .label(class)
            .and_then(|l| labels.dictionary().resolve(l).ok())
            .is_some_and(|l| clearance(actor, labels).allows(l)),
        Err(_) => false,
    }
}

impl Resolver<'_> {
    /// Resolves the current executable and its existence independently of the
    /// session's history. The plan permission belongs to this same writer turn.
    pub fn describe(
        &self,
        store: &Store,
        ids: &SessionIds,
        request: &Describe,
        may_receive: impl FnOnce(PlanHash) -> bool,
    ) -> Option<Described> {
        let roles = self.roles.clone().with_members(store.members());
        let access = role(self.actor, &roles)?;
        if self.space != request.space || !ids.contains(self.space, request.instance) {
            return None;
        }
        let id = Id::from_bytes(request.instance);
        let mut reader = store.reader().ok()?;
        let instance = reader.read(|s| s.instance(id)).ok()??;
        if !may_receive(instance.plan)
            || !visible(store, self.actor, &LabelStore::open(store).ok()?, id)
        {
            return None;
        }
        let bytes = reader.read(|s| s.plan_bytes(instance.plan)).ok()??;
        let plan = decode_executable(&bytes).ok()?;
        if plan.header.lineage != instance.lineage || executable_hash(&plan).ok()? != instance.plan
        {
            return None;
        }
        let files = store
            .source_bundle(instance.plan)
            .ok()?
            .and_then(|s| s.files);
        describe_plan(
            request,
            access,
            instance.plan,
            &plan,
            files.as_ref().map(|files| files.lock.as_slice()),
        )
    }

    /// The fixed row query takes one binary identifier through the normal
    /// parameter codec. Its scope comes only from this session's identifiers.
    pub fn read_row(
        &self,
        store: &Store,
        ids: &SessionIds,
        request: &SubscribeMessage,
        options: &ReadOptions,
    ) -> Option<ReferencedRow> {
        if request.space != self.space
            || request.view != ROW
            || !options.once
            || request.window.count == 0
            || !request.window.cursor.is_empty()
        {
            return None;
        }
        let params = commonfabric_core_abi::view_parameters(&request.parameters)?;
        let [Literal::Bytes { value }] = params.as_slice() else {
            return None;
        };
        let mut row = self.row(
            store,
            ids,
            request.instance.as_slice().try_into().ok()?,
            value.0.as_slice().try_into().ok()?,
        )?;
        if let Some(fields) = &options.projection {
            let Type::Record(schema) = &row.ty else {
                return None;
            };
            let allowed = schema
                .iter()
                .map(|field| field.id)
                .collect::<std::collections::BTreeSet<_>>();
            let selected = fields
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>();
            if !selected.is_subset(&allowed) {
                return None;
            }
            row.fields.retain(|id, _| selected.contains(id));
        }
        Some(row)
    }

    /// DATA-61. Only the reserved space instance accepts a reference, and
    /// the authenticated session must already hold both identifiers.
    pub fn row(
        &self,
        store: &Store,
        ids: &SessionIds,
        instance: [u8; 32],
        reference: [u8; 32],
    ) -> Option<ReferencedRow> {
        let roles = self.roles.clone().with_members(store.members());
        let access = role(self.actor, &roles)?;
        if !ids.contains(self.space, reference)
            || !ids.contains(self.space, instance)
            || space_instance(store).ok()?.as_bytes() != &instance
        {
            return None;
        }
        let mut labels = LabelStore::open(store).ok()?;
        let clearance = clearance(self.actor, &labels);
        let mut reader = store.reader().ok()?;
        let (key, row, hash) = reader
            .read(|snapshot| {
                for key in snapshot.relations() {
                    if let Some(row) = snapshot.get(key, &reference)?
                        && let Some(hash) = snapshot.instance_plan(key.lineage)?
                    {
                        return Ok(Some((key, row, hash)));
                    }
                }
                Ok(None)
            })
            .ok()??;
        let bytes = reader.read(|s| s.plan_bytes(hash)).ok()??;
        let plan = decode_executable(&bytes).ok()?;
        if executable_hash(&plan).ok()? != hash
            || plan.header.lineage != key.lineage
            || row.expiry.is_some_and(|t| t.0 <= (now() / 1000) as i64)
        {
            return None;
        }
        let def = plan.relations.get(&key.relation)?;
        match def.scope {
            Scope::PerSpace
                if row.partition == 0 && self.active_owner(store, row.owner).ok()? => {}
            Scope::PerUser
                if self.owns_user_row(store, key, row.owner).ok()?
                    && row.partition
                        == u32::from_le_bytes(self.actor.0[..4].try_into().ok()?).max(1) => {}
            _ => return None,
        }
        let mut read = |position| {
            let timed = reader
                .read(|s| Ok(labels.row_label(s, key, &row, position)))
                .ok()?
                .ok()?;
            let shape = labels.dictionary().resolve(&timed).ok()?;
            if !clearance.allows(shape) || !shape.exchange_units().is_empty() {
                return None;
            }
            Some(Label {
                confidentiality: shape.confidentiality().to_vec(),
                integrity: shape.integrity().to_vec(),
            })
        };
        let existence = read(LabelPosition::RowExistence)?;
        if access == Role::Sender
            && !existence
                .confidentiality
                .iter()
                .any(|clause| clause.contains(&Atom::User(did(&self.actor.0))))
        {
            return None;
        }
        read(LabelPosition::RowLink)?;
        let mut fields = BTreeMap::new();
        for (&id, field) in &def.fields {
            let label = read(if row.field_labels.contains_key(&id.0) {
                LabelPosition::Field(id.0)
            } else {
                LabelPosition::RowDerived
            })?;
            if row.reference_labels.contains_key(&id.0) {
                read(LabelPosition::RefLink(id.0))?;
            }
            // Nested overrides must pass the same checks before a containing
            // value can be released.
            if field.nested_path.is_none()
                && let Some(value) = row.fields.get(&id.0)
            {
                fields.insert(id.0, (value.clone(), label));
            }
        }
        let ty = Schema {
            plan: &plan,
            remaining: 65536,
        }
        .ty(def.row_type, 0)?;
        Some(ReferencedRow {
            plan_hash: hash,
            ty,
            id: row.id,
            existence,
            fields,
        })
    }
}

impl ReferencedRow {
    /// A one-shot row has a single place and update. Keep the actual label
    /// dictionary in the projection, including a sender's personal clause.
    pub(crate) fn encode(&self) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut labels = Vec::new();
        let mut label = |out: &mut Vec<u8>, l: &Label| -> Option<()> {
            if let Some(n) = labels.iter().position(|v| v == l) {
                out.extend((n as u32).to_le_bytes());
                return Some(());
            }
            out.extend((labels.len() as u32).to_le_bytes());
            labels.push(l.clone());
            let mut body = Vec::new();
            if !l.integrity.is_empty() {
                return None;
            }
            {
                let clauses = &l.confidentiality;
                body.extend((clauses.len() as u32).to_le_bytes());
                for clause in clauses {
                    body.extend((clause.len() as u32).to_le_bytes());
                    for atom in clause {
                        let Atom::User(user) = atom else { return None };
                        body.push(0);
                        body.extend((user.encode_utf16().count() as u32).to_le_bytes());
                        body.extend(user.encode_utf16().flat_map(u16::to_le_bytes));
                    }
                }
            }
            body.extend(0u32.to_le_bytes());
            out.extend((body.len() as u32).to_le_bytes());
            out.extend(body);
            Some(())
        };
        bytes.extend([0, 1, ROW, 0, 3].into_iter().flat_map(u32::to_le_bytes));
        bytes.push(3);
        label(&mut bytes, &self.existence)?;
        bytes.push(1);
        bytes.extend(self.id);
        bytes.extend(0u32.to_le_bytes());
        bytes.push(2);
        bytes.extend(self.id);
        bytes.push(1);
        label(&mut bytes, &self.existence)?;
        bytes.extend((self.fields.len() as u32).to_le_bytes());
        for (&id, (value, l)) in &self.fields {
            bytes.extend(id.to_le_bytes());
            bytes.extend([1, 0, 1]);
            let encoded = commonfabric_core_abi::space::arguments(&[(id, value.clone())].into())?;
            bytes.extend(&encoded[8..]);
            bytes.extend(1u32.to_le_bytes());
            label(&mut bytes, l)?;
            bytes.extend(0u32.to_le_bytes());
        }
        Some(bytes)
    }
}
