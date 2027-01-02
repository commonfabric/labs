//! Reads at the space writer's durable head. All misses share the same
//! externally visible result, including expired and inaccessible targets.

use super::*;
use crate::{
    auth::did,
    lifecycle::now,
    plans::verified::declared,
    protocol::{ReadOptions, SubscribeMessage},
    resolve::{Resolver, space_instance},
};
use commonfabric_core_exec::{client::ConfirmedRow, space_instance::following};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{Atom, Clearance, Label, ReadLimit, make_principal};
use commonfabric_core_store::{binding::Store, labels::LabelStore, schema::Value};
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

/// What a person may read, within the limit of the session that reads as the person.
/// `None` is for a session without a limit and for work that no session waits for.
pub(crate) fn clearance(
    actor: PrincipalId,
    labels: &LabelStore,
    limit: Option<&ReadLimit>,
) -> Clearance {
    clearance_at(actor, labels, now() / 1000, limit)
}

pub(crate) fn clearance_at(
    actor: PrincipalId,
    labels: &LabelStore,
    time: u64,
    limit: Option<&ReadLimit>,
) -> Clearance {
    Clearance::new(
        &make_principal(time, &[Atom::User(did(&actor.0))]),
        &[],
        labels.position(),
        limit,
    )
}

pub(crate) fn visible(
    store: &Store,
    actor: PrincipalId,
    labels: &LabelStore,
    id: Id,
    limit: Option<&ReadLimit>,
) -> bool {
    store
        .read_accounted(|s| Ok(visible_in(s, actor, labels, id, limit)))
        .unwrap_or(false)
}

pub(crate) fn visible_in(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    actor: PrincipalId,
    labels: &LabelStore,
    id: Id,
    limit: Option<&ReadLimit>,
) -> bool {
    match snapshot.instance_label(id) {
        Ok(None) => true,
        Ok(Some(class)) => labels
            .label(class)
            .and_then(|l| labels.dictionary().resolve(l).ok())
            .is_some_and(|l| clearance(actor, labels, limit).allows(l)),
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
        mut may_receive: impl FnMut(PlanHash) -> bool,
    ) -> Option<Described> {
        let access = self.access(store)?;
        let limit = self.read_limit();
        if self.space != request.space || !ids.contains(self.space, request.instance) {
            return None;
        }
        describe_path(
            store,
            request,
            &self.path_reader(),
            |member, names| {
                let id = Id::from_bytes(member.instance);
                let instance = store.read(|s| s.instance(id)).ok()??;
                if !may_receive(instance.plan)
                    || !self.active_owner(store, member.instance).ok()?
                    || !visible(
                        store,
                        self.actor,
                        &LabelStore::open(store).ok()?,
                        id,
                        limit.as_ref(),
                    )
                {
                    return None;
                }
                let bytes = store
                    .read(|s| following::executable_bytes(s, instance.plan))
                    .ok()??;
                let plan = declared(instance.plan, &bytes)?;
                if plan.header.lineage != instance.lineage {
                    return None;
                }
                let lock = following::plan_lock(store, instance.plan).ok()?;
                let described =
                    describe_plan(member, access, instance.plan, &plan, lock.as_deref(), names)?;
                Some((plan, described))
            },
            Some,
        )
    }

    /// The fixed row query takes one binary identifier through the normal
    /// parameter codec. Its scope comes only from this session's identifiers.
    /// `runs` says whether the server runs a plan of this space.
    pub fn read_row(
        &self,
        store: &Store,
        runs: impl Fn(PlanHash) -> bool,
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
        // Direct row requests bypass the view evaluator. Require the same
        // verified installation before returning any data to the session.
        if !runs(row.plan_hash) {
            return None;
        }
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
        let access = crate::exec_core::RowAccess {
            actor: self.actor,
            role: self.access(store)?,
            authority: self.verified,
        };
        if !ids.contains(self.space, reference)
            || !ids.contains(self.space, instance)
            || space_instance(store).ok()?.as_bytes() != &instance
        {
            return None;
        }
        // A session that may read for a person has its own personal values, as
        // on a page.
        let person = self
            .verified
            .map_or(self.actor, |verified| verified.access_principal());
        let mut labels = LabelStore::open(store).ok()?;
        let (key, mut row, found) = store
            .read(|snapshot| {
                for key in snapshot.relations() {
                    if let Some(row) = snapshot.get(key, &reference)?
                        && let Some(plan) = crate::exec_core::plan_for_row(
                            snapshot,
                            key,
                            Id::from_bytes(row.owner),
                        )?
                    {
                        return Ok(Some((key, row, plan)));
                    }
                }
                Ok(None)
            })
            .ok()??;
        let (holder, hash, plan) = self.declared(store, key, &row, found).ok()??;
        if !plan.interface.field_scopes.is_empty() {
            row = store
                .read(|snapshot| {
                    let Some(mut row) = snapshot.get(key, &reference)? else {
                        return Ok(None);
                    };
                    let mut rows = [ConfirmedRow {
                        relation: key.relation,
                        row: row.clone().into(),
                    }];
                    crate::exec_core::columns::flags(snapshot, &plan, &person.0, &mut rows)?;
                    let [ConfirmedRow { row: own, .. }] = rows;
                    row.fields = own.fields;
                    row.field_labels = own.field_labels;
                    let links = own.reference_labels;
                    row.reference_labels
                        .retain(|field, _| links.contains_key(field));
                    Ok(Some(row))
                })
                .ok()??;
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
        let mut read = |field| {
            store
                .read(|s| {
                    Ok(access.effective(s, &mut labels, (key, holder), &row, (hash, &plan), field))
                })
                .ok()
                .flatten()
        };
        let existence = read(None)?;
        let mut fields = BTreeMap::new();
        for (&id, field) in &def.fields {
            let label = read(Some(id))?;
            // Nested overrides must pass the same checks before a containing
            // value can be released.
            if field.nested_path.is_none()
                && let Some(value) = row.fields.get(&id.0)
            {
                fields.insert(id.0, (value.clone(), label));
            }
        }
        let ty = Names::project(|names| Schema::new(&plan, names).ty(def.row_type, 0))?;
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
        use commonfabric_core_exec::client::views::{Edit, Field};
        let id = Id::from_bytes(self.id);
        let fields = self
            .fields
            .iter()
            .map(|(&key, (value, label))| {
                (
                    key,
                    Some(Field {
                        wrapped: false,
                        reason: None,
                        value: Some(value.clone()),
                        labels: vec![label.clone()],
                        references: Default::default(),
                    }),
                )
            })
            .collect();
        commonfabric_core_abi::space::projection(
            ROW,
            &[
                Edit::Existence(self.existence.clone()),
                Edit::Place { id, at: 0 },
                Edit::Update {
                    support: None,
                    id,
                    label: Some(self.existence.clone()),
                    fields,
                },
            ],
            false,
        )
    }
}
