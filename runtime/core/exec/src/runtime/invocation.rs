//! Checks authenticated event arguments and separates the observations in a receipt.

use super::{Change, Datum, Destination, Reference, RowKey, Run, RunFault, Value};
use crate::{Refusal, cfc, client, eval::Evaluator};
use commonfabric_core_ir::{
    identity::Id,
    plan::{HandlerId, Scope},
};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use commonfabric_core_store::schema::outcome::{
    Detail, Disposition, Minted, Positions, Reason, ReasonClass, Shown,
};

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

impl Evaluator<'_> {
    /// Requires a live row and readable existence for every nested row argument.
    pub fn may_name(&self, value: &Datum, labels: &mut LabelDictionary) -> bool {
        match &*value.value {
            Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) => {
                if !self.in_scope(key) {
                    return false;
                }
                let fetched;
                let row = match (self.world.rows.get(key), self.fetch) {
                    (None, Some(fetch)) => {
                        fetched = fetch(key, labels).ok().flatten();
                        fetched.as_ref().map(|(row, _)| row)
                    }
                    (row, _) => row,
                };
                row.is_some_and(|row| {
                    labels.can_access_id(self.session.clearance(), &row.existence) == Ok(true)
                })
            }
            _ => value.children().all(|value| self.may_name(value, labels)),
        }
    }

    /// Tests the existence of an owner supplied separately from the arguments.
    pub fn may_name_owner(&self, id: &[u8], labels: &mut LabelDictionary) -> bool {
        let named = self.world.rows.iter().any(|(key, row)| {
            key.id.as_bytes() == id
                && self.in_scope(key)
                && labels.can_access_id(self.session.clearance(), &row.existence) == Ok(true)
        });
        named || self.may_name_fetched_owner(id, labels)
    }

    /// Does `may_name_owner` for a row that the host left out of the world.
    fn may_name_fetched_owner(&self, id: &[u8], labels: &mut LabelDictionary) -> bool {
        let Ok(id) = <[u8; 32]>::try_from(id) else {
            return false;
        };
        let id = Id::from_bytes(id);
        let public = labels.public();
        self.fetch.is_some()
            && self.plan().executable().relations.keys().any(|&relation| {
                let row = Reference::Row(RowKey { relation, id });
                self.may_name(&Datum::new(Value::Reference(row), public.clone()), labels)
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
                .is_some_and(|inputs| inputs.values().any(|input| !self.may_name(input, labels)))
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
