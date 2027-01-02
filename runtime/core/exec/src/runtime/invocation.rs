//! Checks authenticated event arguments and separates the observations in a receipt.

use super::{Change, Datum, Destination, Run, RunFault};
use crate::{Refusal, cfc, client, eval::Evaluator};
use commonfabric_core_ir::plan::{HandlerId, Scope};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use commonfabric_core_store::schema::outcome::{
    Disposition, Minted, Positions, Reason, ReasonClass, Shown,
};

fn refuse(class: ReasonClass) -> Disposition {
    match Reason::from_class(class) {
        Some(reason) => Disposition::Refused { reason },
        None => Disposition::Fault,
    }
}

impl Refusal {
    /// Only an invocation exposes the reason to the person who ran it.
    pub fn disposition(self) -> Disposition {
        match self {
            Self::Missing => refuse(ReasonClass::NotFound),
            Self::InvalidInput => refuse(ReasonClass::Invalid),
            Self::Limit => refuse(ReasonClass::Budget),
            Self::Observed(reason) => Disposition::Refused { reason: *reason },
            Self::Denied(denied) => Disposition::Refused {
                reason: Reason::label(denied, None),
            },
            Self::Fault(cause) => {
                eprintln!("Cannot execute the handler: {cause:?}");
                Disposition::Fault
            }
            Self::Unsupported => refuse(ReasonClass::Unsupported(
                commonfabric_core_store::schema::outcome::Unsupported::Call,
            )),
            Self::Evidence => refuse(ReasonClass::Evidence),
            Self::Handler => refuse(ReasonClass::Handler),
            Self::Unavailable => refuse(ReasonClass::Unavailable),
        }
    }
}

impl Evaluator<'_> {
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
        self.invoke_observing(handler, args, ingress, labels, budget, viewer, |_, _| {})
    }

    /// The receipt needs the dependencies of a failed trace as well as a
    /// successful one. Observe it before converting a fault to a reason.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn invoke_observing(
        &self,
        handler: HandlerId,
        args: Vec<Datum>,
        ingress: u64,
        labels: &mut LabelDictionary,
        budget: u64,
        viewer: &Clearance,
        observe: impl FnOnce(&Run, &mut LabelDictionary),
    ) -> Result<(Run, Disposition), Disposition> {
        let plan = self.plan().executable();
        let definition = plan
            .handlers
            .get(&handler)
            .ok_or_else(|| refuse(ReasonClass::NotFound))?;
        if args.first().is_some_and(|arg| !self.may_name(arg, labels))
            || self.session_inputs.is_some_and(|inputs| {
                let mut inputs = inputs.values();
                inputs.any(|input| !self.finds(input, self.gone, labels))
            })
        {
            return Err(refuse(ReasonClass::NotFound));
        }
        // State arguments are supplied by the installation. A caller cannot
        // invoke a library with another principal's private binding.
        for input in args.iter().skip(1) {
            if let Err(refusal) = cfc::require_read(input, self.session.clearance(), labels) {
                if let Refusal::Denied(denied) = &refusal
                    && !labels
                        .can_access_id(viewer, denied.value())
                        .map_err(|fault| Refusal::from(fault).disposition())?
                {
                    return Err(Disposition::Undisclosed);
                }
                return Err(refusal.disposition());
            }
        }
        let run = self
            .trace_handler(handler, args, ingress, labels, budget)
            .map_err(Refusal::disposition)?;
        observe(&run, labels);
        let disclosed = labels
            .can_access_id(viewer, &run.branch_label)
            .map_err(|fault| Refusal::from(fault).disposition())?;
        let result = match &run.result {
            Ok(value) => value,
            Err(error) => {
                if !disclosed {
                    return Err(Disposition::Undisclosed);
                }
                if !labels
                    .can_access_id(viewer, &error.label)
                    .map_err(|fault| Refusal::from(fault).disposition())?
                {
                    return Err(Disposition::Undisclosed);
                }
                if let Some(reason) = &error.reason {
                    return Err(Disposition::Refused {
                        reason: reason.clone(),
                    });
                }
                return Err(match &error.fault {
                    RunFault::FailedAssertion(message) => Disposition::Refused {
                        reason: Reason::message(message.to_utf16()),
                    },
                    RunFault::MissingRow => refuse(ReasonClass::NotFound),
                    RunFault::ReadRefused => Refusal::Unavailable.disposition(),
                    fault if fault.is_computation() => refuse(ReasonClass::Handler),
                    RunFault::FuelExhausted | RunFault::CallDepth | RunFault::ResourceLimit => {
                        match run.bound {
                            Some((limit, value)) => Disposition::Refused {
                                reason: Reason::limited(limit, value),
                            },
                            None => refuse(ReasonClass::Budget),
                        }
                    }
                    RunFault::WriteRefused(_) => refuse(ReasonClass::Evidence),
                    fault => {
                        eprintln!("Handler execution failed: {fault:?}");
                        Disposition::Fault
                    }
                });
            }
        };
        // Admission uses the authenticated execution clearance. The caller's
        // display clearance is a separate check on each part of the receipt.
        if let Err(error) = cfc::event_admitted(&run, self.session.clearance(), labels) {
            return Err(if disclosed {
                error.disposition()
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
                .map_err(|error| {
                    if disclosed {
                        error.disposition()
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
