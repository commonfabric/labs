//! Checks authenticated event arguments and separates the observations in a receipt.

use super::{Change, Datum, Destination, Reference, RowKey, Run, RunFault, Value};
use crate::{Refusal, cfc, client, eval::Evaluator};
use commonfabric_core_ir::plan::{FieldId, FieldUse, HandlerId, RelationId, Scope};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use commonfabric_core_store::schema::outcome::{
    Detail, Disposition, Minted, Positions, Reason, ReasonClass, Shown,
};
use std::collections::BTreeSet;

fn refuse(class: ReasonClass) -> Disposition {
    Disposition::Refused {
        reason: Reason::new(class),
    }
}

impl From<Refusal> for ReasonClass {
    fn from(error: Refusal) -> Self {
        match error {
            Refusal::Missing => ReasonClass::NotFound,
            Refusal::InvalidInput => ReasonClass::Invalid,
            Refusal::Limit => ReasonClass::Budget,
            Refusal::Refused => ReasonClass::Policy,
        }
    }
}

/// Gives `take` each row that the value names.
fn each_row(value: &Datum, take: &mut impl FnMut(&RowKey)) {
    if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) = &*value.value
    {
        take(key);
    }
    for value in value.children() {
        each_row(value, take);
    }
}

impl Evaluator<'_> {
    /// Whether the run keeps in the tab each reference that only the tab names,
    /// to a row that this person does not have. The row was removed, or it never
    /// was one that they may name.
    fn stays_in_tab(&self, run: &Run, labels: &mut LabelDictionary) -> bool {
        if self.world.gone.is_empty() {
            return true;
        }
        let plan = self.plan().executable();
        let columns = &plan.interface.field_scopes;
        let of_tab = |relation: RelationId, field: FieldId| {
            let scope = plan.relations.get(&relation).map(|def| def.scope);
            let column = FieldUse { relation, field };
            scope == Some(Scope::PerSession) || columns.get(&column) == Some(&Scope::PerSession)
        };
        let mut stated = BTreeSet::new();
        let mut state = |value: &Datum| {
            each_row(value, &mut |key| {
                if self.world.gone.contains_key(key) {
                    stated.insert(key.clone());
                }
            });
        };
        let inputs = self.session_inputs.into_iter().flat_map(|i| i.values());
        inputs.for_each(&mut state);
        for (&relation, definition) in &plan.relations {
            let mut fields = definition.fields.keys();
            if !fields.any(|&field| of_tab(relation, field)) {
                continue;
            }
            let rows = self.world.rows.range(RowKey::start(relation)..);
            for (_, row) in rows.take_while(|(key, _)| key.relation == relation) {
                let fields = row.fields.iter();
                let own = fields.filter(|(field, _)| of_tab(relation, **field));
                own.for_each(|(_, value)| state(value));
            }
        }
        let mut leaving = BTreeSet::new();
        let mut leave = |value: &Datum| {
            each_row(value, &mut |key| {
                if stated.contains(key) {
                    leaving.insert(key.clone());
                }
            });
        };
        for entry in &run.changes {
            match &entry.change {
                Change::Set(row, field, _) if of_tab(row.relation, *field) => {}
                Change::Create(key, row) => {
                    let fields = row.fields.iter();
                    let stored = fields.filter(|(field, _)| !of_tab(key.relation, **field));
                    stored.for_each(|(_, value)| leave(value));
                }
                change => change.clone().payloads().for_each(|value| leave(value)),
            }
        }
        // A stored field can name the same row, and the run can have it from
        // there. A field that this person may not read decides nothing, or the
        // answer would tell them what it names.
        for (key, row) in self.world.rows.iter() {
            if leaving.is_empty() {
                break;
            }
            for (&field, value) in &row.fields {
                let mut named = BTreeSet::new();
                each_row(value, &mut |key| {
                    if leaving.contains(key) {
                        named.insert(key.clone());
                    }
                });
                if !named.is_empty()
                    && !of_tab(key.relation, field)
                    && self.may_read_stored(key, field, labels)
                {
                    leaving.retain(|key| !named.contains(key));
                }
            }
        }
        leaving.is_empty()
    }

    /// Whether this person may read a stored field with everything in it.
    fn may_read_stored(&self, key: &RowKey, field: FieldId, labels: &mut LabelDictionary) -> bool {
        let clearance = self.session.clearance();
        let label = self.world.stored_label(key, field, labels);
        self.in_scope(key)
            && matches!(label, Ok(Some(label)) if labels.can_access_id(clearance, &label) == Ok(true))
            && cfc::readable(&self.world.rows[key].fields[&field], clearance, labels) == Ok(true)
    }

    /// Tests the existence of an owner supplied separately from the arguments.
    pub fn may_name_owner(&self, id: &[u8], labels: &mut LabelDictionary) -> bool {
        self.world.rows.iter().any(|(key, row)| {
            key.id.as_bytes() == id
                && self.in_scope(key)
                && labels.can_access_id(self.session.clearance(), &row.existence) == Ok(true)
        })
    }

    /// Executes once, including the VM's write checks, and checks each
    /// destination's role before allowing any staged change to leave the run.
    pub fn invoke(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
        viewer: &Clearance,
    ) -> Result<(Run, Disposition), Disposition> {
        let plan = self.plan().executable();
        let definition = plan
            .handlers
            .get(&handler)
            .ok_or_else(|| refuse(ReasonClass::NotFound))?;
        if args.first().is_some_and(|arg| !self.may_name(arg, labels))
            || self
                .session_inputs
                .is_some_and(|inputs| inputs.values().any(|input| !self.may_hold(input, labels)))
        {
            return Err(refuse(ReasonClass::NotFound));
        }
        // State arguments are supplied by the installation. A caller cannot
        // invoke a library with another principal's private binding.
        if args
            .iter()
            .skip(1)
            .any(|input| cfc::readable(input, self.session.clearance(), labels) != Ok(true))
        {
            return Err(refuse(ReasonClass::NotFound));
        }
        let run = self
            .trace_handler(handler, args, ingress, labels, budget)
            .map_err(|error| refuse(error.into()))?;
        let disclosed = labels.can_access_id(viewer, &run.branch_label) == Ok(true);
        let result = match &run.result {
            Ok(value) => value,
            Err(error) => {
                if !disclosed {
                    return Err(Disposition::Undisclosed);
                }
                if labels.can_access_id(viewer, &error.label) != Ok(true) {
                    if matches!(error.fault, RunFault::FailedAssertion(_)) {
                        return Err(refuse(ReasonClass::Handler));
                    }
                    return Err(Disposition::Undisclosed);
                }
                return Err(match &error.fault {
                    RunFault::FailedAssertion(message) => Disposition::Refused {
                        reason: Reason::detailed(Detail::Handler(message.to_utf16())),
                    },
                    RunFault::MissingRow | RunFault::ReadRefused => refuse(ReasonClass::NotFound),
                    RunFault::FuelExhausted | RunFault::CallDepth | RunFault::ResourceLimit => {
                        match run.bound {
                            Some((limit, value)) => Disposition::Refused {
                                reason: Reason::detailed(Detail::Limit { limit, value }),
                            },
                            None => refuse(ReasonClass::Budget),
                        }
                    }
                    RunFault::PolicyUnavailable | RunFault::WriteRefused(_) => {
                        refuse(ReasonClass::Policy)
                    }
                    _ => Disposition::Fault,
                });
            }
        };
        // Admission uses the authenticated execution clearance. The caller's
        // display clearance is a separate check on each part of the receipt.
        if cfc::event_admitted(&run, self.session.clearance(), labels).is_err() {
            return Err(if disclosed {
                refuse(ReasonClass::Policy)
            } else {
                Disposition::Undisclosed
            });
        }
        if !self.stays_in_tab(&run, labels) {
            return Err(if disclosed {
                refuse(ReasonClass::NotFound)
            } else {
                Disposition::Undisclosed
            });
        }
        let mut minted = vec![];
        for entry in &run.changes {
            if let Destination::Field(relation, _) | Destination::Membership(relation) =
                entry.destination
            {
                cfc::check_roles(
                    plan,
                    relation,
                    self.policies,
                    self.writer_authority.get(&relation),
                    self.session.clearance(),
                    labels,
                )
                .map_err(|_| {
                    if disclosed {
                        refuse(ReasonClass::Policy)
                    } else {
                        Disposition::Undisclosed
                    }
                })?;
            }
            if let Change::Create(key, row) = &entry.change
                && plan.relations[&key.relation].scope != Scope::PerSession
                && labels.can_access_id(viewer, &row.existence) == Ok(true)
            {
                let created = run
                    .observations
                    .allocations
                    .get(&key.id)
                    .ok_or(Disposition::Fault)?;
                minted.push(Minted {
                    site: created.site.0,
                    ordinal: created.ordinal,
                    place: created.place,
                    id: *key.id.as_bytes(),
                });
            }
        }
        let disposition = if disclosed {
            let ty = definition
                .exported_verb
                .map_or(definition.result, |id| plan.interface.verbs[&id].result);
            let result = if cfc::readable(result, viewer, labels) == Ok(true) {
                Shown::Value(
                    client::encode_result(plan, ty, result).map_err(|_| Disposition::Fault)?,
                )
            } else {
                Shown::Withheld
            };
            Disposition::Committed {
                positions: Positions::default(),
                result,
                minted,
            }
        } else {
            Disposition::Undisclosed
        };
        Ok((run, disposition))
    }
}
