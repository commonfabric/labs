//! The authenticated directory turn supplies the call and the exact
//! delegation scope. A follow never travels through the review journal.

use super::*;
use crate::{
    directory::{Peer, views},
    protocol::{EventMessage, Outcome, ReasonClass},
    queue::rejected,
};
use api::{Apply, Selection, Settings, Target, Verb};
use commonfabric_core_exec::space_instance::{Call, Role};
use commonfabric_core_store::{events::EventTarget, schema::Value};

enum Command<'a> {
    Publication(&'a [u8], Option<api::Audience>),
    Follow(Target, Settings, Option<Vec<u8>>),
    Standing(api::StandingScope, Settings),
    Unfollow(Option<LineageId>),
    Apply(LineageId, Apply),
}

fn parse(verb: Verb, args: &BTreeMap<u32, Value>) -> Option<Command<'_>> {
    let bytes = |i| match args.get(&i)? {
        Value::Bytes(v) => Some(v.as_slice()),
        _ => None,
    };
    let hash = |i| bytes(i)?.try_into().ok();
    let number = |i| Some(u64::from_le_bytes(bytes(i)?.try_into().ok()?));
    match verb {
        Verb::Unfollow if args.is_empty() => Some(Command::Unfollow(None)),
        Verb::Unfollow if args.len() == 1 => Some(Command::Unfollow(Some(LineageId(hash(1)?)))),
        Verb::Follow => {
            let mode = match args.get(&4)? {
                Value::Enum(0) => api::Mode::Auto,
                Value::Enum(1) => api::Mode::Review,
                _ => return None,
            };
            let Value::Bool(keeps) = args.get(&6)? else {
                return None;
            };
            let settings = Settings {
                mode,
                hold_ms: number(5)?,
                keeps_source: *keeps,
            };
            if args.len() == 3 {
                return Some(Command::Standing(Default::default(), settings));
            }
            if !args.contains_key(&1) && args.len() == 5 {
                return Some(Command::Standing(
                    api::StandingScope {
                        source_space: Some(hash(2)?),
                        publisher: Some(PrincipalId(hash(3)?)),
                    },
                    settings,
                ));
            }
            let target = Target {
                source_space: hash(2)?,
                lineage: hash(1)?,
                publisher: PrincipalId(hash(3)?),
            };
            if args.keys().any(|i| !(1..=8).contains(i)) {
                return None;
            }
            if let Some(address) = args.get(&7) {
                let Value::Text(text) = address else {
                    return None;
                };
                if !exchange::source_address(std::str::from_utf8(text).ok()?, target.source_space) {
                    return None;
                }
            }
            let proof = if args.contains_key(&8) {
                Some(bytes(8)?.to_vec())
            } else {
                None
            };
            Some(Command::Follow(target, settings, proof))
        }
        Verb::Apply if args.len() == 2 => Some(Command::Apply(
            LineageId(hash(1)?),
            if args.contains_key(&2) {
                Apply::Release(number(2)?)
            } else {
                Apply::Replacement(hash(3)?)
            },
        )),
        Verb::Publish | Verb::Retract | Verb::Deprecate | Verb::HandOver => {
            let audience = match (args.len(), verb, args.get(&2)) {
                (1, _, None) => None,
                (2, Verb::Publish, Some(Value::Enum(0))) => Some(api::Audience::Everyone),
                (2, Verb::Publish, Some(Value::Enum(1))) => Some(api::Audience::Members),
                _ => return None,
            };
            Some(Command::Publication(bytes(1)?, audience))
        }
        _ => None,
    }
}

/// A representing device can sign a statement that another session delivers.
/// Check its authority at the source before recording the statement. Later
/// readers verify the signature at the recorded time.
fn admits_signer(
    peer: &Peer,
    statement: &commonfabric_core_identity::releases::PublicationStatement,
    source: SpaceId,
    name: &str,
    time: u64,
) -> bool {
    use commonfabric_core_identity::{Role as Ceiling, verify_chain};

    let chain = &statement.chain;
    if statement.publisher.digest() != peer.session.principal.0
        || statement.source_space.digest() != source
        || chain
            .first()
            .is_none_or(|link| link.issuer != statement.publisher)
    {
        return false;
    }
    let signer = &chain.last().expect("nonempty chain").delegate;
    verify_chain(chain, signer, None, time, |link| {
        !peer.verified.accepts(link) || peer.verified.revoked(link)
    })
    .is_ok_and(|authority| {
        !authority.acts_for
            && authority.scope.role == Ceiling::Owner
            && authority.scope.spaces.contains(&statement.source_space)
            && authority
                .scope
                .verbs
                .contains(&(views::LINEAGE.0, name.to_owned()))
    })
}

impl Shared {
    /// Rechecks the active follow and the exact signed release before cutover.
    pub(in crate::directory) fn replay_apply(
        &self,
        core: &mut commonfabric_core_exec::space_instance::SpaceInstance,
        stages: &mut BTreeMap<Hash, api::Stage>,
        peer: &Peer,
        input: &commonfabric_core_store::history::BranchEvent,
        instance: Hash,
        branch: u64,
    ) -> Result<
        commonfabric_core_store::log::EventOutcome,
        commonfabric_core_exec::space_instance::AdminError,
    > {
        use commonfabric_core_store::{log::EventOutcome, signers};
        let [_, _, _, arguments, release, delegation, ..] = input.arguments.as_slice() else {
            return Err(ReasonClass::Guard.into());
        };
        let args = commonfabric_core_abi::space::read_arguments(&arguments.value)
            .ok_or(ReasonClass::Invalid)?;
        let Some(Command::Apply(lineage, target @ Apply::Release(_))) = parse(Verb::Apply, &args)
        else {
            return Err(ReasonClass::Invalid.into());
        };
        let digest = release
            .value
            .as_slice()
            .try_into()
            .map_err(|_| ReasonClass::Invalid)?;
        let proof = core
            .store()
            .read(|s| signers::for_event(s, input))?
            .ok_or(ReasonClass::Evidence)?;
        let signer = commonfabric_core_identity::did_from_public_key(&proof.key).digest();
        let session = commonfabric_core_exec::space_instance::Session {
            principal: PrincipalId(input.principal),
            session_signing_key: signer,
            acts_for: input.provenance.is_some(),
        };
        // A delegated rehearsal without its chain cannot be attributed.
        if delegation.value.as_slice() != [u8::from(session.acts_for)] {
            return Err(ReasonClass::Evidence.into());
        }
        if !peer.active() || peer.verified.live(now()).is_err() {
            return Err(ReasonClass::ENDED.into());
        }
        if !peer.permits_follow("apply") {
            return Err(ReasonClass::SCOPE.into());
        }
        let key = crate::directory::branch::merge_key(branch, input);
        let time = now() as i64;
        core.set_authenticated_call(
            Call {
                instance,
                key: key.clone(),
                digest: content_hash(&arguments.value),
                created: time,
                provenance: input.provenance.clone(),
            },
            Some(proof),
        );
        let event = api::Event {
            session,
            key: &key,
            now_ms: time,
            permitted: true,
        };
        let receipt = stage::apply_release(
            self,
            &mut stage::Destination::Replay(core, stages),
            stage::OwnerApply { event, peer },
            lineage,
            target,
            None,
            Some(digest),
        )
        .map_err(|_| commonfabric_core_store::binding::Error::Format("Cannot replay release"))?;
        Ok(EventOutcome::Invocation {
            applied: matches!(
                receipt.disposition,
                crate::protocol::Disposition::Committed { .. }
            ),
            receipt: Box::new(receipt),
        })
    }

    pub(in crate::directory) fn follow_event(
        &self,
        live: &mut Live,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
    ) -> HostResult<Outcome> {
        let invalid = || rejected(ReasonClass::Invalid);
        let Some(&(name, verb, _)) = api::VERBS.iter().find(|v| v.1 as u32 == m.handler) else {
            return Ok(invalid());
        };
        if m.plan.is_some_and(|h| h != views::plan().0)
            || m.owning_row.is_some()
            || !m.dependencies.is_empty()
            || m.client_event_id.len() < 16
            || !matches!(m.session_values.as_slice(), [] | [0, 0, 0, 0])
            || m.evidence.is_some()
            || branch.is_some() && verb != Verb::Apply
        {
            return Ok(invalid());
        }
        if peer.access(live) != Some(Role::Owner) {
            return Ok(rejected(peer.missing_role(live, Role::Owner)));
        }
        if !peer.permits_follow(name) {
            return Ok(rejected(ReasonClass::SCOPE));
        }
        let Some(args) = commonfabric_core_abi::space::read_arguments(&m.arguments) else {
            return Ok(invalid());
        };
        let Some(command) = parse(verb, &args) else {
            return Ok(invalid());
        };
        let actor = peer.session.principal;
        let key = &m.client_event_id;
        let target = EventTarget {
            instance: live.instance,
            handler: m.handler,
            owning_row: None,
        };
        if let Some(id) = branch {
            if let Some(receipt) = live
                .core
                .branch_receipt(actor, id, target, key)
                .map_err(|_| "Unknown branch")?
            {
                return Ok(Outcome::Receipt(receipt));
            }
        } else if let Some(receipt) = live.core.store().space_receipt(actor, target, key)? {
            return Ok(Outcome::Receipt(Box::new(receipt)));
        }
        let event = api::Event {
            session: peer.session,
            key,
            now_ms: now() as i64,
            permitted: true,
        };
        live.core.set_authenticated_call(
            Call {
                instance: live.instance,
                key: key.clone(),
                digest: content_hash(&m.arguments),
                created: m.created_at_ms as i64,
                provenance: peer.provenance(),
            },
            peer.verified.invocation_proof(m),
        );
        let result = (|| -> HostResult<_> {
            Ok(match command {
                Command::Publication(bytes, audience) => {
                    let replacement = stage::replacement_plan(self, live, actor, bytes);
                    let plan =
                        replacement
                            .as_ref()
                            .map(|(target, number, plan)| api::ReplacementPlan {
                                target: *target,
                                number: *number,
                                plan,
                            });
                    commonfabric_core_exec::submit_publication!(
                        live.core,
                        event,
                        verb,
                        bytes,
                        audience,
                        plan,
                        admit = |statement| admits_signer(
                            peer,
                            statement,
                            live.core.space_id(),
                            name,
                            event.now_ms as u64
                        )
                    )?
                }
                Command::Standing(scope, settings) => {
                    let mut existing = vec![];
                    for (source, lineage) in live.core.store().reference_homes()? {
                        if scope.source_space.is_some_and(|s| s != source) {
                            continue;
                        }
                        if let Some(publisher) = stage::publisher(
                            self,
                            source,
                            lineage,
                            actor,
                            Some(live.core.space_id()),
                        ) {
                            existing.push(Target {
                                source_space: source,
                                lineage,
                                publisher,
                            });
                        }
                    }
                    let selection = if scope == api::StandingScope::default() {
                        Selection::Standing {
                            existing: &existing,
                        }
                    } else {
                        Selection::ScopedStanding {
                            scope,
                            existing: &existing,
                        }
                    };
                    live.core.follow(event, selection, settings)?
                }
                Command::Follow(t, settings, proof) => {
                    let receipt = live.core.follow(event, Selection::Lineage(t), settings)?;
                    if let Some(proof) = proof
                        && proof.len()
                            == 40
                                + commonfabric_core_identity::SIGNATURE_LEN
                                + commonfabric_core_identity::PUBLIC_KEY_LEN
                        && proof[..32] == actor.0
                    {
                        self.following.proofs.lock().unwrap().insert(
                            Key {
                                issuer: actor.0,
                                source: t.source_space,
                                lineage: t.lineage,
                            },
                            proof,
                        );
                    }
                    receipt
                }
                Command::Unfollow(lineage) => live.core.unfollow(event, lineage)?,
                Command::Apply(lineage, target) => stage::apply(
                    self,
                    live,
                    stage::OwnerApply { event, peer },
                    lineage,
                    target,
                    branch.map(|id| (id, m.arguments.as_slice())),
                )?,
            })
        })();
        live.core.set_call(None);
        let receipt = result?;
        live.read_position()?;
        Ok(Outcome::Receipt(Box::new(receipt)))
    }
}
