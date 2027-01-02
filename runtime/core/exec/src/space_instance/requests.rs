//! The requests that a person's own harness carries out, as the space instance
//! shows them to that person and to a session that acts for them. The host
//! checks the session's delegation, the limits and the labels before a step.

use commonfabric_core_ir::agent::AgentFailure;
use commonfabric_core_kernel::Label;
use commonfabric_core_store::{
    LabelClassId,
    binding::{self, Error},
    events::EventTarget,
    labels::{self, LabelStore},
    log::EventOutcome,
    outbox::{Outbox, Request, RequestId, State},
    schema::{
        Value,
        outcome::{Detail, Disposition, Outcome, Reason, Shown},
    },
    sequencer::{EventOverlay, Sequencer},
};

pub use commonfabric_core_store::{
    schema::admin::Columns,
    space::leases::{Lease, Phase, Report, Step},
};

use super::{PrincipalId, SpaceInstance, following::Event, not_found};

/// Permanent handler numbers, after those of releases and follows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum RequestVerb {
    Claim = 28,
    Renew,
    Report,
    Settle,
    Cancel,
    Remove,
}

const REQUEST: Columns = &[("requestId", "bytes")];
const LEASE: Columns = &[("requestId", "bytes"), ("leaseMs?", "int")];

pub const VERBS: &[(&str, RequestVerb, Columns)] = &[
    ("claim-request", RequestVerb::Claim, LEASE),
    ("renew-request", RequestVerb::Renew, LEASE),
    (
        "report-request",
        RequestVerb::Report,
        &[("requestId", "bytes"), ("message", "text")],
    ),
    (
        "settle-request",
        RequestVerb::Settle,
        &[
            ("requestId", "bytes"),
            ("result", "text"),
            ("stopClass?", "text"),
        ],
    ),
    ("cancel-request", RequestVerb::Cancel, REQUEST),
    ("remove-request", RequestVerb::Remove, REQUEST),
];

/// The view of these requests, with its permanent number and its columns.
pub const VIEW: (u32, &str, Columns) = (
    18,
    "requests",
    &[
        ("requestId", "bytes"),
        ("state?", "text"),
        ("instance?", "bytes"),
        ("askedAtMs?", "int"),
        ("expiresAtMs?", "int"),
        ("promptParts?", "text"),
        ("inputs?", "text"),
        ("tools?", "text"),
        ("profile?", "text"),
        ("resultSchema?", "text"),
        ("readCeiling?", "text"),
        ("progress?", "bool"),
        ("claims?", "int"),
        ("claimant?", "bytes"),
        ("claimedAtMs?", "int"),
        ("leaseUntilMs?", "int"),
        ("milestone?", "text"),
        ("milestoneNumber?", "int"),
        ("milestoneAtMs?", "int"),
        ("result?", "text"),
        ("space?", "text"),
        ("hops?", "int"),
    ],
);

/// The time that a claim or a renewal takes if the harness names none.
pub const DEFAULT_LEASE_MS: i64 = 30_000;
pub const LONGEST_LEASE_MS: i64 = 300_000;

/// The arguments of a verb, before the host adds the harness and the label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Claim(i64),
    Renew(i64),
    Report(String),
    Settle(Vec<u8>),
    Cancel,
    Remove,
}

/// The lease and the outbox store a single byte string under one label.
/// No UTF-8 worker text starts with 0xff, even if it names a class.
fn failed(class: AgentFailure, message: &str) -> Vec<u8> {
    [
        b"\xff".as_slice(),
        class.name().as_bytes(),
        b"\n",
        message.as_bytes(),
    ]
    .concat()
}

/// Only a settlement with a separate class can write this representation.
pub fn failure(bytes: &[u8]) -> Option<(AgentFailure, &str)> {
    let text = std::str::from_utf8(bytes.strip_prefix(&[0xff])?).ok()?;
    let (name, message) = text.split_once('\n')?;
    Some((AgentFailure::named(name)?, message))
}

impl Command {
    /// Reads the declared arguments. Anything else is invalid.
    pub fn parse(
        verb: RequestVerb,
        args: &std::collections::BTreeMap<u32, Value>,
    ) -> Option<(RequestId, Self)> {
        let Value::Bytes(id) = args.get(&1)? else {
            return None;
        };
        let id = id.as_slice().try_into().ok()?;
        let argument = args.get(&2);
        let class = args.get(&3);
        if args.len() != 1 + usize::from(argument.is_some()) + usize::from(class.is_some())
            || (class.is_some() && verb != RequestVerb::Settle)
        {
            return None;
        }
        let lease = || match argument {
            None => Some(DEFAULT_LEASE_MS),
            Some(Value::Int(ms)) if (1..=LONGEST_LEASE_MS).contains(ms) => Some(*ms),
            _ => None,
        };
        let command = match (verb, argument) {
            (RequestVerb::Claim, _) => Self::Claim(lease()?),
            (RequestVerb::Renew, _) => Self::Renew(lease()?),
            (RequestVerb::Report, Some(Value::Text(text))) => {
                Self::Report(String::from_utf8(text.clone()).ok()?)
            }
            // A stored text can hold unpaired surrogates, which no JSON has.
            (RequestVerb::Settle, Some(Value::Text(text))) => {
                let message = std::str::from_utf8(text).ok()?;
                Self::Settle(match class {
                    None => text.clone(),
                    Some(Value::Text(name)) => failed(
                        AgentFailure::named(std::str::from_utf8(name).ok()?)?,
                        message,
                    ),
                    _ => return None,
                })
            }
            (RequestVerb::Cancel, None) => Self::Cancel,
            (RequestVerb::Remove, None) => Self::Remove,
            _ => return None,
        };
        Some((id, command))
    }

    /// Whether the step is one of the harness that holds the request, and not
    /// one of the person who asked.
    pub fn works(&self) -> bool {
        !matches!(self, Self::Cancel | Self::Remove)
    }

    /// Whether the step stores a text of the run, which needs its label.
    pub fn writes(&self) -> bool {
        matches!(self, Self::Report(_) | Self::Settle(_))
    }

    /// `label` is the class of all that runs wrote for the request, with the
    /// text of this step.
    pub fn step(self, by: PrincipalId, label: LabelClassId) -> Step {
        match self {
            Self::Claim(for_ms) => Step::Claim { by, for_ms },
            Self::Renew(for_ms) => Step::Renew { by, for_ms },
            Self::Report(message) => Step::Report { by, message, label },
            Self::Settle(result) => Step::Settle { by, result, label },
            Self::Cancel => Step::Cancel,
            Self::Remove => Step::Remove,
        }
    }
}

/// A request with what was done for it.
pub struct PersonRequest {
    pub request: Request,
    pub lease: Lease,
}

impl PersonRequest {
    /// The name of the state in the column `state`.
    pub fn state(&self, now_ms: i64) -> &'static str {
        match self.lease.phase {
            Phase::Settled => "settled",
            Phase::Canceled => "canceled",
            Phase::Removed => "removed",
            _ if self.request.canceled || self.request.state == State::Canceled => "canceled",
            _ if self.request.expires_at_ms <= now_ms || self.request.state == State::Expired => {
                "expired"
            }
            Phase::Claimed if now_ms < self.lease.until_ms => "claimed",
            _ => "waiting",
        }
    }
}

/// The request whose state an outcome of a verb tells.
pub fn told<R: commonfabric_core_store::schema::outcome::Redact>(
    outcome: &Disposition<R>,
) -> Option<RequestId> {
    match outcome {
        Disposition::Committed {
            result: Shown::Value(Value::Bytes(id)),
            ..
        } => id.as_slice().try_into().ok(),
        Disposition::Refused { reason } => match reason.detail() {
            Some(Detail::Row(id)) => Some(*id),
            _ => None,
        },
        _ => None,
    }
}

impl SpaceInstance {
    /// The requests of the person who looks, also where they may only read the
    /// space. The host checks every label before it shows one.
    pub fn person_requests(&self, person: PrincipalId) -> binding::Result<Vec<PersonRequest>> {
        if !self.reads(person) {
            return Ok(vec![]);
        }
        let leases = self.store.read(|s| s.leases(person))?;
        leases
            .into_iter()
            .map(|(id, lease)| {
                let request =
                    Outbox::lookup(&self.store, id)?.ok_or(Error::Format("Missing request"))?;
                Ok(PersonRequest { request, lease })
            })
            .collect()
    }

    /// Whether the person has a role that can read the space.
    fn reads(&self, person: PrincipalId) -> bool {
        self.role(person).is_some_and(|role| role.can_read())
    }

    /// The request `id`, if this person made it and a harness could carry it
    /// out. One that the person removed has only its labels left.
    pub fn person_request(
        &self,
        person: PrincipalId,
        id: RequestId,
    ) -> binding::Result<Option<PersonRequest>> {
        if !self.reads(person) {
            return Ok(None);
        }
        let lease = self.store.read(|s| s.lease(person, id))?;
        Ok(match lease {
            Some(lease) => {
                Outbox::lookup(&self.store, id)?.map(|request| PersonRequest { request, lease })
            }
            None => None,
        })
    }

    /// Finds or stores the class of a label.
    pub fn intern_label(&mut self, label: Label) -> Result<LabelClassId, labels::Error> {
        LabelStore::open(&self.store)?.write(&mut self.store, |tx| tx.intern_class(label))
    }

    /// Settles one verb whose limits the host has checked. The outcome names
    /// the request, because it says something about its state, and the host
    /// checks who may know that.
    pub fn step_request(
        &mut self,
        event: Event<'_>,
        verb: RequestVerb,
        digest: [u8; 32],
        id: RequestId,
        step: Step,
        marker: Option<(commonfabric_core_store::schema::RelationKey, binding::Row)>,
    ) -> binding::Result<Outcome> {
        const REFUSED: &str = "Refused step of a request";
        let actor = event.session.principal;
        if !event.permitted || !self.reads(actor) {
            return Ok(not_found(event.key));
        }
        let Some(instance) = self
            .call
            .as_ref()
            .filter(|c| c.key == event.key)
            .filter(|c| (16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&c.key.len()))
            .map(|c| c.instance)
        else {
            let mut out = not_found(event.key);
            out.disposition = Disposition::Refused {
                reason: Reason::invalid(),
            };
            return Ok(out);
        };
        let target = EventTarget {
            instance,
            handler: verb as u32,
            owning_row: None,
        };
        if let Some(out) = self.store.space_receipt(actor, target, event.key)? {
            return Ok(out);
        }
        let call =
            self.handler_invocation(actor, verb as u32, Some(event.key), digest, event.now_ms)?;
        // Put the marker in the same batch as the lease. The sequencer
        // captures the prior row so that subscribers see each progress update.
        let mut seq = Sequencer::open(&mut self.store, Default::default())?;
        let now_ms = event.now_ms.max(seq.coarse_time_ms());
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        if let Some((relation, mut row)) = marker
            && let Some(before) = seq.store().read(|s| s.lease(actor, id))?
            && let Some(lease) = before.after(&step, now_ms)
        {
            let Some(Value::Record(fields)) = row.fields.get_mut(&11) else {
                return Err(Error::Format("Missing agent result"));
            };
            match lease.report {
                Some(report) => {
                    let progress = Value::Record(
                        [
                            (0, Value::text(&report.message.as_str().into())),
                            (1, Value::number(lease.reports as f64)),
                            (2, Value::number(report.at_ms as f64 / 1000.0)),
                        ]
                        .into(),
                    );
                    fields.insert(2, progress);
                }
                None => {
                    fields.remove(&2);
                }
            }
            if let Some(class) = lease.label {
                row.field_labels.insert(11, class);
            }
            overlay.upserts.push((relation, row));
        }
        let result = call.submit_overlay(&mut seq, None, overlay, |tx| {
            if tx.step_lease(id, step)? {
                Ok(Value::Bytes(id.to_vec()))
            } else {
                Err(Error::Format(REFUSED))
            }
        });
        if !matches!(result, Err(Error::Format(REFUSED))) {
            return self.fence_unknown(result);
        }
        let refusal = Some(Reason::row(id));
        let result = call.submit_in(&mut self.store, None, refusal, None, |_| unreachable!());
        self.fence_unknown(result)
    }

    /// Stops all later turns if nobody knows whether this one committed.
    fn fence_unknown(&mut self, result: binding::Result<Outcome>) -> binding::Result<Outcome> {
        if matches!(result, Err(Error::CommitOutcomeIndeterminate)) {
            self.fenced = true;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verb_takes_only_its_declared_arguments() {
        let id = Value::Bytes(vec![4; 32]);
        let text = |s: &str| Value::text(&s.into());
        let parse = |verb, second: Option<Value>| {
            let args = [Some(id.clone()), second];
            let args = args.into_iter().enumerate();
            let args = args.filter_map(|(i, v)| Some((i as u32 + 1, v?)));
            Command::parse(verb, &args.collect()).map(|(_, command)| command)
        };
        use RequestVerb::*;
        assert_eq!(parse(Claim, None), Some(Command::Claim(30_000)));
        let longest = Some(Value::Int(300_000));
        assert_eq!(parse(Renew, longest), Some(Command::Renew(300_000)));
        for wrong in [0, -1, 300_001] {
            assert_eq!(parse(Claim, Some(Value::Int(wrong))), None);
        }
        let report = parse(Report, Some(text("half")));
        assert_eq!(report, Some(Command::Report("half".into())));
        let settle = parse(Settle, Some(text("{}")));
        assert_eq!(settle, Some(Command::Settle(b"{}".to_vec())));
        let message = "!limit\nNo model.";
        let mut args = std::collections::BTreeMap::from([
            (1, id.clone()),
            (2, text(message)),
            (3, text("gateway")),
        ]);
        let Some((_, Command::Settle(result))) = Command::parse(Settle, &args) else {
            panic!("missing settlement")
        };
        assert_eq!(failure(&result), Some((AgentFailure::Gateway, message)));
        assert_eq!(failure(message.as_bytes()), None);
        assert_eq!(Command::parse(Report, &args), None);
        args.insert(3, text("unknown"));
        assert_eq!(Command::parse(Settle, &args), None);
        args.insert(3, Value::Int(1));
        assert_eq!(Command::parse(Settle, &args), None);
        for (verb, second) in [
            (Report, None),
            (Settle, Some(Value::Int(1))),
            (Settle, Some(Value::Text(vec![0xed, 0xa0, 0x80]))),
            (Cancel, Some(text("why"))),
            (Remove, Some(Value::Int(1))),
        ] {
            assert_eq!(parse(verb, second), None);
        }
        let short = [(1, Value::Bytes(vec![4; 31]))];
        assert_eq!(Command::parse(Cancel, &short.into()), None);
        let named = [(1, id.clone()), (3, Value::Int(1))];
        assert_eq!(Command::parse(Cancel, &named.into()), None);
    }
}
