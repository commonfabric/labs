//! Genesis ordering and crash recovery for a handler that creates a space.

use super::*;

#[test]
fn create_space_signs_once_per_allocation() {
    let spaces = NewSpaces::default();
    let owner = [4; 32];
    let lineage = LineageId([2; 32]);
    let root = Id::from_bytes([7; 32]);
    let first = spaces.allocate(root, owner, lineage, 23).unwrap();
    assert_eq!(
        spaces.clone().allocate(root, owner, lineage, 23),
        Some(first)
    );
    let second = spaces
        .allocate(Id::from_bytes([8; 32]), owner, lineage, 23)
        .unwrap();
    assert_ne!(
        spaces.address(first).unwrap().space,
        spaces.address(second).unwrap().space
    );
    let allocations = spaces.allocations.borrow();
    let (address, bytes) = &allocations.requests[&first];
    let signed = Create::decode(bytes).unwrap().genesis;
    signed.verify().unwrap();
    assert_eq!(signed.space_id, address.space);
    assert_eq!(signed.root, Some(lineage));
    assert_eq!(signed.first_owner, owner);
    assert_eq!(address.instance, root);
}

const NEW_ROOM: &str = r#"
import { createSpace, handler, pattern, type Default, type InstanceRef, type PatternState, type Verb, UI } from "@commonfabric/pattern-language";
type RoomState = { invitations: Default<{ guest: string }[], [{ guest: "Ada" }]> };
const invite = handler<{ name: string }, RoomState>(({ name }, s) => {
  s.invitations.push({ guest: name });
});
export const Room = pattern((s: PatternState<RoomState>) => ({
  invite: invite(s), count: s.invitations.length, [UI]: <p>{s.invitations.length}</p>
}));
type RoomRef = InstanceRef<{ invite: Verb<{ name: string }>; count: number }>;
type List = { rooms: Default<{ room: RoomRef }[], []> };
const add = handler<void, List>((_, s) => {
  const room: RoomRef = createSpace(Room);
  room.invite({ name: "Ben" });
  s.rooms.push({ room });
});
export default pattern((s: PatternState<List>) => ({
  add: add(s), [UI]: <button onClick={add(s)}>New room</button>
}));"#;

#[tokio::test]
async fn create_space_on_a_branch_leaves_no_call() -> HostResult<()> {
    use crate::{
        directory::{
            CreationPolicy, Directory,
            branch::Image,
            routing::tests::{RuleSpace, connect},
        },
        lifecycle::Deployment,
    };
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, peer, _output) = connect(&host);
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(
        dir.path(),
        CreationPolicy {
            default: Some(2),
            ..Default::default()
        },
    )?;
    let list = RuleSpace::install(&directory, &peer, NEW_ROOM, |_| {}).await?;
    let shared = &directory.shared;
    let mut turn = shared.turn(list.id).await.unwrap();
    turn.slot.wake(shared, list.id)?;
    turn.slot.update(|mut live| {
        let image = Image::fork(&live, peer.session.principal)?;
        let image = crate::persistence::encode(&image)?;
        let base = live.core.store().read(|s| s.image_positions())?.batch;
        let branch = live.core.fork(peer.session, base, image, now() as i64)?;
        let effects = live.application.effects.clone();
        let (live, result, _) = live.application_event(
            &peer,
            &list.message(42, "add", None),
            &shared.policy,
            &effects,
            Some(branch),
        )?;
        let reason = match result {
            Some(Outcome::Refused { reason } | Outcome::Rejected { reason }) => reason,
            Some(Outcome::Receipt(receipt)) => match receipt.disposition {
                Disposition::Refused { reason } => reason,
                other => panic!("Unexpected branch receipt {other:?}"),
            },
            other => panic!("Unexpected branch result {other:?}"),
        };
        assert_eq!(
            reason.class(),
            ReasonClass::Unsupported(Unsupported::Branch)
        );
        assert!(
            live.core
                .store()
                .read(commonfabric_core_store::calls::routes)?
                .is_empty()
        );
        Ok(live)
    })
}

// SPACE-4. A private decision may make a private space. The same
// decision may not announce that space in a shared row.
#[tokio::test]
async fn create_space_keeps_the_label_of_a_private_decision() -> HostResult<()> {
    use crate::{
        directory::{
            CreationPolicy, Directory,
            routing::tests::{RuleSpace, connect},
        },
        lifecycle::Deployment,
    };
    use commonfabric_core_store::calls;
    let source = r#"
import { createSpace, handler, pattern, type Confidential, type CurrentPrincipal, type Default, type InstanceRef, type PatternState, type PerUser, UI } from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
type RoomState = { seats: Default<number, 0> };
export const Room = pattern((s: PatternState<RoomState>) => ({ seats: s.seats, [UI]: <p>{s.seats}</p> }));
type RoomRef = InstanceRef<{ seats: number }>;
type List = { secret: PerUser<Private<Default<boolean, true>>>; rooms: Default<{ room: RoomRef }[], []> };
const add = handler<void, List>((_, s) => {
  if (s.secret) {
    const room: RoomRef = createSpace(Room);
  }
});
const announce = handler<void, List>((_, s) => {
  if (s.secret) {
    const room: RoomRef = createSpace(Room);
    s.rooms.push({ room });
  }
});
export default pattern((s: PatternState<List>) => ({
  add: add(s), announce: announce(s), [UI]: <button onClick={add(s)}>New room</button>
}));"#;
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, peer, _output) = connect(&host);
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(
        dir.path(),
        CreationPolicy {
            default: Some(2),
            ..Default::default()
        },
    )?;
    let list = RuleSpace::install(&directory, &peer, source, |_| {}).await?;
    let shared = &directory.shared;
    let mut turn = shared.turn(list.id).await.unwrap();
    turn.slot.wake(shared, list.id)?;
    let refused = list.refusal(shared, &mut turn, (11, &peer), "announce", None)?;
    assert_eq!(refused, Some(ReasonClass::Policy));
    assert!(
        turn.slot
            .live
            .as_ref()
            .unwrap()
            .core
            .store()
            .read(calls::routes)?
            .is_empty()
    );
    turn.slot.update(|live| {
        let effects = live.application.effects.clone();
        let (live, outcome, _) = live.application_event(
            &peer,
            &list.message(12, "add", None),
            &shared.policy,
            &effects,
            None,
        )?;
        // The event has no local writes. Its outcome waits for the call.
        assert!(outcome.is_none());
        Ok(live)
    })?;
    let live = turn.slot.live.as_ref().unwrap();
    let routes = live.core.store().read(calls::routes)?;
    assert_eq!(routes.len(), 1);
    let (space, actor) = routes[0];
    let delivery = live.next_call(&space, actor)?.unwrap();
    assert!(delivery.call.creation.is_some());
    assert_eq!(
        delivery.call.label.confidentiality,
        crate::exec_core::private(&did(&actor.0)).confidentiality
    );
    Ok(())
}

// A later local call reads a private limit. Both deliveries depend on its
// success, including the argument of the verb queued behind the genesis.
#[tokio::test]
async fn creation_and_the_first_verb_carry_what_a_later_call_read() -> HostResult<()> {
    use crate::{
        directory::{
            CreationPolicy, Directory,
            routing::tests::{RuleSpace, connect},
        },
        lifecycle::Deployment,
    };
    let source = r#"
import { createSpace, handler, pattern, type Confidential, type CurrentPrincipal, type Default, type InstanceRef, type PatternState, type PerUser, type Verb } from "@commonfabric/pattern-language";
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type State = { limit: PerUser<Confidential<Default<number, 1>, Own>> };
interface Checking { check: Verb<{ size: number }> }
const check = handler<{ size: number }, State>(({ size }, s) => {
  if (size > s.limit) throw new Error("Room full");
});
const Room = pattern<State, Checking>((s: PatternState<State>) => ({ check: check(s) }));
type List = { guard?: InstanceRef<Checking> };
const start = handler<void, List>((_, s) => {
  const guard: InstanceRef<Checking> = Room({});
  s.guard = guard;
});
const add = handler<void, List>((_, { guard }) => {
  if (guard === undefined) throw new Error("Missing guard");
  const room: InstanceRef<Checking> = createSpace(Room);
  room.check({ size: 1 });
  guard.check({ size: 1 });
});
export default pattern((s: PatternState<List>) => ({ start: start(s), add: add(s) }));"#;
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, peer, _output) = connect(&host);
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(
        dir.path(),
        CreationPolicy {
            default: Some(2),
            ..Default::default()
        },
    )?;
    let list = RuleSpace::install(&directory, &peer, source, |_| {}).await?;
    let shared = &directory.shared;
    let mut turn = shared.turn(list.id).await.unwrap();
    turn.slot.wake(shared, list.id)?;
    list.submit(shared, &mut turn, 41, &peer, "start")?;
    turn.slot.update(|live| {
        let effects = live.application.effects.clone();
        let (live, _, _) = live.application_event(
            &peer,
            &list.message(42, "add", None),
            &shared.policy,
            &effects,
            None,
        )?;
        let routes = live.core.store().read(table::routes)?;
        assert_eq!(routes.len(), 1);
        let (space, actor) = routes[0];
        let own = crate::exec_core::private(&did(&actor.0));
        let first = live.next_call(&space, actor)?.unwrap();
        assert!(first.call.creation.is_some());
        assert!(
            first
                .call
                .label
                .confidentiality
                .contains(&own.confidentiality[0])
        );
        let answer = Answer {
            refusal: None,
            unknown: false,
            observation: None,
        };
        let live = live.settle_call(first, answer, &shared.policy)?;
        let next = live.next_call(&space, actor)?.unwrap();
        assert!(next.call.creation.is_none());
        assert!(
            next.call
                .label
                .confidentiality
                .contains(&own.confidentiality[0])
        );
        let argument = next.call.fields.values().next().unwrap();
        assert!(
            argument.labels[0]
                .confidentiality
                .contains(&own.confidentiality[0])
        );
        Ok(live)
    })
}

// SPACE-4, SPACE-7. Between restarts a single-thread runtime holds
// scheduled deliveries until explicitly driven. Drop it with the directory.
#[test]
fn create_space_from_handler_survives_each_restart() -> HostResult<()> {
    use crate::{
        directory::{
            CreationPolicy, Directory,
            routing::tests::{AuthorityCase, RuleSpace, connect_writer},
        },
        lifecycle::Deployment,
    };
    use commonfabric_core_store::{calls, schema::Value};
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let runtime = tokio::runtime::Runtime::new()?;
    let (_lease, peer, _output) = {
        let _enter = runtime.enter();
        connect_writer(&host, AuthorityCase::Device)
    };
    let actor = peer.session.principal;
    let dir = tempfile::tempdir()?;
    let open = || {
        Directory::open(
            dir.path(),
            CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
        )
    };
    let stopped = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    };
    let list = runtime.block_on(async {
        let directory = open()?;
        RuleSpace::install(&directory, &peer, NEW_ROOM, |_| {}).await
    })?;
    let room = {
        let paused = stopped()?;
        let _enter = paused.enter();
        let directory = open()?;
        let shared = &directory.shared;
        let mut turn = shared.blocking_turn(list.id);
        turn.slot.wake(shared, list.id)?;
        list.submit(shared, &mut turn, 41, &peer, "add")?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let routes = store.read(calls::routes)?;
        assert_eq!(routes.len(), 1);
        let rows = store.read(|s| s.scan_relation(list.relation("room")))?;
        assert_eq!(rows.len(), 1);
        let Value::Ref(handle) = rows[0].fields.values().next().unwrap() else {
            panic!("Missing room reference: {:?}", rows[0].fields)
        };
        let room = store
            .read(|s| s.external_instance(commonfabric_core_ir::identity::Id::from_bytes(*handle)))?
            .unwrap();
        assert_eq!(routes[0], (room.space, actor));
        room
    };
    #[derive(Clone, Copy, PartialEq)]
    enum Stop {
        Refusal,
        Genesis,
        Plan,
        BeforePublication,
        Root,
        CreationAnswer,
        Invitation,
    }

    for stop in [
        Stop::Refusal,
        Stop::Genesis,
        Stop::Plan,
        Stop::BeforePublication,
        Stop::Root,
        Stop::CreationAnswer,
        Stop::Invitation,
    ] {
        let paused = stopped()?;
        let _enter = paused.enter();
        let directory = open()?;
        let shared = &directory.shared;
        let mut delivery = {
            let mut turn = shared.blocking_turn(list.id);
            turn.slot.wake(shared, list.id)?;
            turn.slot
                .live
                .as_ref()
                .unwrap()
                .next_call(&room.space, actor)?
                .unwrap()
        };
        let answer = {
            let mut turn = shared.blocking_turn(room.space);
            turn.slot.wake(shared, room.space)?;
            if stop == Stop::Invitation {
                assert!(delivery.call.creation.is_none());
                let Delivered::Answered(result) =
                    shared.receive_call(&mut turn, &delivery, &mut None)?
                else {
                    panic!("The root did not answer the invitation")
                };
                assert!(result.refusal.is_none());
                // Leave the verb's answer unrecorded in the caller.
                continue;
            }
            if stop == Stop::Refusal {
                // Refuse after the plan has been written. Neither a
                // registration nor the charge against the owner survives.
                delivery.root.as_mut().unwrap().lock.clear();
                let Some(Delivered::Answered(answer)) = delivery.create(shared, &mut turn)? else {
                    panic!("Missing installation refusal")
                };
                assert!(answer.refusal.is_some());
                assert!(turn.slot.live.is_none());
                assert!(shared.catalog.active(room.space)?.is_none());
                continue;
            }
            if matches!(stop, Stop::Genesis | Stop::Plan | Stop::BeforePublication) {
                let queued = delivery.call.creation.as_ref().unwrap();
                let request = Create::decode(&queued.request).unwrap();
                let root = delivery.root.take().unwrap();
                let interrupt: crate::directory::create::InstallRoot<'_> = Box::new(|live| {
                    if stop == Stop::BeforePublication {
                        root.install(
                            live,
                            peer.session,
                            room.instance,
                            &delivery.key,
                            delivery.call.label.clone(),
                        )?;
                        assert_eq!(live.core.made_root(), Some(room.instance));
                    } else if stop == Stop::Plan {
                        live.core.install_root_plan(
                            actor,
                            &root.program.declaration().plan,
                            &root.lock,
                            &root.imports,
                            now() as i64,
                        )?;
                    }
                    // Unwind without running the normal error cleanup.
                    std::panic::panic_any(stop)
                });
                let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    shared.create_prepared(
                        actor,
                        &request.genesis,
                        &mut turn,
                        vec![],
                        Some(interrupt),
                    )
                }));
                assert!(stopped.unwrap_err().downcast_ref::<Stop>() == Some(&stop));
                assert!(turn.slot.live.is_none());
                continue;
            }
            let Some(Delivered::Answered(answer)) = delivery.create(shared, &mut turn)? else {
                panic!("The genesis must be first")
            };
            let live = turn.slot.live.as_ref().unwrap();
            assert_eq!(live.core.made_root(), Some(room.instance));
            assert_eq!(live.core.role(actor), Some(Role::Owner));
            assert_eq!(live.core.role(PrincipalId([9; 32])), None);
            let instances = live.core.instances(actor).unwrap();
            assert_eq!(instances.len(), 1);
            assert_eq!(
                instances[0].delegate,
                Some(PrincipalId(peer.session.session_signing_key))
            );
            let saved = live.core.running(instances[0].lineage).unwrap();
            assert!(live.core.installed_source(saved.plan_hash)?.is_none());
            answer
        };
        if stop == Stop::CreationAnswer {
            let mut turn = shared.blocking_turn(list.id);
            turn.slot.wake(shared, list.id)?;
            turn.slot
                .update(|live| live.settle_call(delivery, answer, &shared.policy))?;
        }
    }
    let _enter = runtime.enter();
    let directory = open()?;
    let shared = &directory.shared;
    runtime.block_on(async {
        let mut turn = shared.turn(list.id).await.unwrap();
        turn.slot.wake(shared, list.id)?;
        drop(turn);
        shared.tasks.close();
        shared.tasks.wait().await;
        HostResult::Ok(())
    })?;
    drop(directory);
    let directory = open()?;
    let shared = &directory.shared;
    let mut turn = shared.blocking_turn(list.id);
    turn.slot.wake(shared, list.id)?;
    list.submit(shared, &mut turn, 41, &peer, "add")?;
    let store = turn.slot.live.as_ref().unwrap().core.store();
    assert!(store.read(calls::routes)?.is_empty());
    assert_eq!(
        store
            .read(|s| s.scan_relation(list.relation("room")))?
            .len(),
        1
    );
    drop(turn);
    let mut turn = shared.blocking_turn(room.space);
    turn.slot.wake(shared, room.space)?;
    let live = turn.slot.live.as_ref().unwrap();
    let mut guests = list.relation("guest");
    guests.lineage = live.core.instances(actor).unwrap()[0].lineage;
    let rows = live.core.store().read(|s| s.scan_relation(guests))?;
    assert_eq!(rows.len(), 2);
    for name in ["Ada", "Ben"] {
        assert!(
            rows.iter()
                .any(|row| row.fields.values().next()
                    == Some(&Value::Text(name.as_bytes().to_vec())))
        );
    }
    Ok(())
}
