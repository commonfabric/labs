//! Exercises compiled survey modules through the deployed execution binding.
#![cfg(not(target_arch = "wasm32"))]

#[path = "production/harness.rs"]
mod harness;
mod support;
use commonfabric_core_exec::client::{AllocationCause, Creation};
use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldId, SiteId},
};
use commonfabric_core_server::protocol::*;
use commonfabric_core_store::schema::{Value as Stored, outcome::Minted};
use harness::*;

#[tokio::test]
async fn nested_authors_survive_reopen_and_subsequent_edits() {
    let module = Module::compile("topics/main.ts");
    let mut service = module.start().await;
    let mut socket = service.socket(1).await;
    socket.subscribe(1).await;
    let signature = |agent| {
        if agent {
            union(0, record([text("agent"), text("Archive")]))
        } else {
            union(1, record([text("profile")]))
        }
    };
    let mut ids = Vec::new();
    for (i, agent) in [true, false].into_iter().enumerate() {
        let file = module.event(
            i as u64 + 1,
            "file",
            [text("body"), signature(agent), text("title")],
        );
        ids.push(created(&socket.commit(file).await));
    }
    drop(socket);
    service.stop().await;
    service = module.start().await;
    let mut socket = service.socket(1).await;
    socket.subscribe(1).await;
    for (i, agent) in [true, false].into_iter().enumerate() {
        let target = module.reference("topics", ids[i]);
        let update = module.event(
            3 + i as u64,
            "updateTopic",
            [
                union(0, record([text("title"), text("edited")])),
                signature(agent),
                target.clone(),
            ],
        );
        socket.commit(update).await;
        let comment = module.event(
            5 + i as u64,
            "comment",
            [
                union(0, record([text("add"), text("reply")])),
                signature(agent),
                target,
            ],
        );
        socket.commit(comment).await;
    }
    drop(socket);
    service.stop().await;
    for (name, column) in [
        ("topics", "filed"),
        ("topics", "titleEdit"),
        ("comments", "posted"),
    ] {
        let rows = module.rows(name);
        assert_eq!(rows.len(), 2);
        let mut tags = Vec::new();
        for row in rows {
            let Stored::Record(audit) = &row.fields[&module.field(name, column)] else {
                panic!("missing audit")
            };
            let Stored::Union(tag, Some(payload)) = &audit[&1] else {
                panic!("missing author")
            };
            tags.push(*tag);
            let Stored::Record(author) = payload.as_ref() else {
                panic!("missing author fields")
            };
            let principal = Stored::Opaque(
                commonfabric_core_ir::plan::Text::from(subject(1).as_str())
                    .index_key()
                    .to_vec(),
            );
            if *tag == 0 {
                assert_eq!(author[&2], principal);
            } else {
                assert_eq!(author[&1], principal);
                match &author[&2] {
                    Stored::Record(profile) => {
                        assert_eq!(profile[&1], principal);
                    }
                    Stored::Ref(id) => {
                        let (profile_rel, principal_field) = module
                            .profile_relation_and_principal_field()
                            .expect("missing profile relation");
                        let profile = module
                            .rows_by_id(profile_rel)
                            .into_iter()
                            .find(|row| &row.id == id)
                            .expect("missing profile row");
                        assert_eq!(profile.fields[&principal_field], principal);
                    }
                    other => panic!("missing profile: {other:?}"),
                }
            }
        }
        tags.sort();
        assert_eq!(tags, [0, 1]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compiled_ballot_converges_recomputes_and_upgrades() {
    // A vote belongs to one UTC day. Keep that day fixed across live
    // presses, replay, and the first view after the upgrade.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.tsx");
    let source = include_str!("../../../../base/pattern-language/survey/lunch-poll/main.tsx");
    let context = ", utcDay }) => {";
    assert_eq!(source.matches(context).count(), 3);
    let ballot = source.replace(context, " }) => { const utcDay = 20000;");
    std::fs::write(&path, ballot).unwrap();
    let mut module = Module::compile(path.to_str().unwrap());
    let service = module.start().await;
    let mut host = service.socket(1).await;
    let mut guest = service.socket(2).await;
    let mut viewer = service.socket(3).await;
    host.subscribe(1).await;
    host.send(ClientMessage::Window(WindowMessage {
        sub_id: 1,
        request_id: 2,
        window: ViewWindow {
            cursor: vec![],
            count: 50,
        },
    }))
    .await;
    assert_eq!(host.frame().await.deltas[0].request_id, Some(2));
    guest.subscribe(1).await;
    viewer.subscribe(1).await;
    host.commit(module.event(1, "join", [])).await;
    guest.frame().await;
    viewer.frame().await;
    guest.commit(module.event(2, "join", [])).await;
    host.frame().await;
    viewer.frame().await;
    assert_eq!(
        guest.outcome(module.add(3, "forbidden")).await,
        Outcome::Refused {
            reason: call::ReceivedReason::detailed(call::Detail::Handler(
                "Only the host can change the poll."
                    .encode_utf16()
                    .collect()
            ))
        }
    );
    let spoof = module.event(4, "join", [text(&subject(1))]);
    assert_eq!(
        guest.outcome(spoof).await,
        Outcome::Refused {
            reason: call::ReceivedReason::plain(ReasonClass::Invalid)
        }
    );
    let receipt = host.commit(module.add(5, "Noodles")).await;
    let option = created(&receipt);
    guest.frame().await;
    viewer.frame().await;
    let mut checks = Vec::new();
    for (id, color, tally) in [
        (6, 0, "1 green, 0 yellow, 0 red"),
        (7, 2, "0 green, 1 yellow, 0 red"),
        (8, 2, "0 green, 0 yellow, 0 red"),
        (9, 0, "1 green, 0 yellow, 0 red"),
        (10, 0, "0 green, 0 yellow, 0 red"),
        (11, 0, "1 green, 0 yellow, 0 red"),
    ] {
        let event = if id == 10 {
            module.event(id, "clear", [module.reference("options", option)])
        } else {
            module.cast(id, option, color)
        };
        host.commit(event).await;
        guest.frame().await;
        viewer.frame().await;
        checks.push((host.frames.len() - 1, tally));
    }
    guest.commit(module.cast(12, option, 2)).await;
    host.frame().await;
    viewer.frame().await;
    let mut fresh = service.socket(1).await;
    fresh.subscribe(1).await;
    let before = host.frames.clone();
    let guests = guest.frames.clone();
    let views = viewer.frames.clone();
    let baseline = fresh.frames.clone();
    drop((host, guest, viewer, fresh));
    service.stop().await;
    let saved = |m: &Module| {
        [
            "options",
            "people",
            "votes",
            "/PerSpace",
            "/PerUser",
            "people.profile/row",
        ]
        .map(|r| m.rows(r))
    };
    let original = saved(&module);
    assert_eq!(original.each_ref().map(Vec::len), [1, 2, 2, 1, 3, 3]);
    assert!(matches!(
        original[3][0].fields[&module.field("/PerSpace", "host")],
        Stored::Ref(_)
    ));
    // The 100 votes can fill one directory admission window. Finish the
    // retry and rejoin before starting either replay from the same snapshot.
    let service = module.start().await;
    let mut again = service.socket(1).await;
    again.subscribe(3).await;
    assert_eq!(again.commit(module.add(5, "Noodles")).await, receipt);
    again.commit(module.event(13, "join", [])).await;
    drop(again);
    service.stop().await;

    let serial_dir = module.dir.path().join("serial");
    let space = support::installed::id(support::SPACE);
    let path = |tree: &str| {
        commonfabric_core_server::directory::sharded_path(std::path::Path::new(tree), space)
    };
    for file in [
        path("records"),
        path("restore"),
        path("data").join("space.sqlite"),
    ] {
        let copy = serial_dir.join("spaces").join(&file);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(module.dir.path().join("spaces").join(file), copy).unwrap();
    }
    let turns = || (0..100).map(|n| module.cast(100 + n, option, if n % 2 == 0 { 1 } else { 0 }));
    let service = module.start().await;
    let mut again = service.socket(1).await;
    again.subscribe(3).await;
    let outcomes = again.pipeline(turns().collect()).await;
    assert!(
        outcomes
            .iter()
            .all(|o| matches!(o.kind, Outcome::Committed { .. }))
    );

    let last_before_restart = before.len() - 1;
    let mut deliveries = before;
    deliveries.extend(again.frames.clone());
    drop(again);
    service.stop().await;
    let after_batch = saved(&module);
    assert_eq!(after_batch[0], original[0]);
    assert_eq!(after_batch[1], original[1]);
    let serial = module.start_at(&serial_dir).await;
    let mut actor = serial.socket(1).await;
    for (event, expected) in turns().zip(&outcomes) {
        assert_eq!(actor.commit(event).await, expected.kind);
    }
    let mut recomputed = serial.socket(1).await;
    recomputed.subscribe(1).await;
    let replay = recomputed.frames.clone();
    drop((actor, recomputed));
    serial.stop().await;
    let rendered = module.wasm(&deliveries);
    for (index, tally) in checks {
        assert!(rendered[index].contains(tally), "{}", rendered[index]);
    }
    let final_view = rendered.last().unwrap();
    assert_eq!(&rendered[last_before_restart], final_view);
    assert_eq!(module.wasm(&baseline).last().unwrap(), final_view);
    assert_eq!(module.wasm(&replay).last().unwrap(), final_view);
    for frames in [&deliveries, &guests, &views] {
        let output = module.wasm(frames);
        let view = output.last().unwrap();
        assert!(view.contains("Noodles: 1 green, 1 yellow, 0 red"), "{view}");
        assert!(view.contains("Top choice: Noodles"));
        assert!(!view.contains("forbidden"));
    }
    module.recompile(
        "Only the host can change the poll.",
        "Host access required.",
    );
    module.assert_incompatible();
    assert_eq!(saved(&module), after_batch);
    let service = module.start().await;
    let mut upgraded = service.socket(1).await;
    upgraded.subscribe(1).await;
    assert_eq!(module.wasm(&upgraded.frames).last().unwrap(), final_view);
    drop(upgraded);
    service.stop().await;
    assert_eq!(saved(&module), after_batch);
    let service = module.start().await;
    let mut upgraded = service.socket(1).await;
    upgraded.commit(module.add(210, "Soup")).await;
    upgraded.commit(module.cast(211, option, 1)).await;
    drop(upgraded);
    service.stop().await;
    assert_eq!(module.rows("options").len(), 2);
    assert_eq!(module.rows("votes").len(), 2);
}

/// The rows that the stored outcome of an event lists.
fn minted(m: &Module, event: u64) -> Vec<Minted> {
    use commonfabric_core_store::{log::EventOutcome, schema::outcome::Disposition};
    let db = rusqlite::Connection::open(m.database()).unwrap();
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT outcome FROM events WHERE retry_key=?",
            [event.to_le_bytes()],
            |row| row.get(0),
        )
        .unwrap();
    let EventOutcome::Invocation {
        receipt,
        applied: true,
    } = EventOutcome::decode(&bytes).unwrap()
    else {
        panic!("Missing creation receipt");
    };
    let Disposition::Committed { minted, .. } = receipt.disposition else {
        panic!("Missing committed creation");
    };
    minted
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dependent_edits_resolve_creations_and_retries_keep_retired_allocations() {
    let m = Module::compile("lunch-poll/main.tsx");
    let service = m.start().await;
    let mut actor = service.socket(1).await;
    actor.subscribe_view(1, 1, m.output("joined")).await;
    actor.commit(m.event(1, "join", [])).await;
    actor.commit(m.add(2, "First")).await;
    // A page predicts that the next option is created in the same place.
    let [first] = minted(&m, 2).try_into().unwrap();
    let creation = Creation {
        site: SiteId(first.site),
        ordinal: first.ordinal,
        place: first.place,
    };
    let provisional = [44; 32];
    let follow = |mut event: commonfabric_core_exec::client::Event| {
        let cause = AllocationCause {
            event: 4u64.to_le_bytes().to_vec(),
            creation,
        };
        event.dependencies.push(cause.event.clone());
        event.causes.insert(Id::from_bytes(provisional), cause);
        event.owning_row = Some(provisional);
        event
    };
    let edit = || {
        follow(m.event(
            5,
            "saveImage",
            [
                m.reference("options", provisional),
                text("https://example.org/a"),
            ],
        ))
    };
    let remove = || follow(m.event(6, "removeOption", [m.reference("options", provisional)]));
    // A page of an older build names the row by its ordinal alone.
    let mut unplaced = edit();
    unplaced.id = 12u64.to_le_bytes().to_vec();
    let mut cause = unplaced.causes[&Id::from_bytes(provisional)].clone();
    cause.creation.place = None;
    unplaced.causes.insert(Id::from_bytes(provisional), cause);
    let create = || m.add(4, "Transient");
    actor.commit(m.event(3, "join", [])).await;
    let presses = vec![create(), edit(), unplaced, remove()];
    let mut outcomes = actor.pipeline(presses).await;
    let reason = call::ReceivedReason::plain(ReasonClass::Evidence);
    assert_eq!(outcomes.remove(2).kind, Outcome::Refused { reason });
    let transient = created(&outcomes[0].kind);
    // The retry record keeps the allocation for dependency resolution.
    // Delivery checks live visibility again after deletion.
    let retired = Outcome::Committed {
        allocations: 0u32.to_le_bytes().to_vec(),
    };
    assert!(
        outcomes
            .iter()
            .all(|o| matches!(o.kind, Outcome::Committed { .. })),
        "{:?}",
        outcomes
    );
    assert_eq!(actor.commit(create()).await, retired);
    let mut dependent = m.add(8, "forbidden");
    dependent.dependencies.push(7u64.to_le_bytes().to_vec());
    let mut transitive = m.add(9, "forbidden");
    transitive.dependencies.push(dependent.id.clone());
    let mut unknown = m.add(10, "forbidden");
    unknown.dependencies.push(vec![42]);
    actor.commit(m.event(11, "join", [])).await;
    let refusals = actor
        .pipeline(vec![
            m.event(7, "join", [text("spoof")]),
            dependent,
            transitive,
            unknown,
        ])
        .await;
    for outcome in &refusals[1..] {
        let Outcome::Refused { reason } = &outcome.kind else {
            panic!("dependent ran")
        };
        assert_eq!(
            *reason,
            call::ReceivedReason::plain(ReasonClass::Dependency)
        );
    }
    drop(actor);
    service.stop().await;
    assert_eq!(m.rows("options").len(), 1);
    let [stored] = minted(&m, 4).try_into().unwrap();
    assert_eq!(stored.id, transient);
    let service = m.start().await;
    let mut actor = service.socket(1).await;
    actor.subscribe_view(1, 1, m.output("joined")).await;
    assert_eq!(actor.commit(create()).await, retired);
    assert_eq!(actor.commit(edit()).await, outcomes[1].kind);
    assert_eq!(actor.commit(remove()).await, outcomes[2].kind);
    let mut dependent = m.add(12, "forbidden");
    dependent.dependencies.push(7u64.to_le_bytes().to_vec());
    assert_eq!(
        actor.outcome(dependent).await,
        Outcome::Refused {
            reason: call::ReceivedReason::plain(ReasonClass::Dependency)
        }
    );
    let mut update = edit();
    update.id = 13u64.to_le_bytes().to_vec();
    update.dependencies[0] = 2u64.to_le_bytes().to_vec();
    update.causes.values_mut().next().unwrap().event = update.dependencies[0].clone();
    actor.commit(update).await;
    drop(actor);
    service.stop().await;
    let options = m.rows("options");
    assert_eq!(options.len(), 1);
    assert_eq!(
        options[0].fields[&m.field("options", "imageUrl")],
        Stored::text(&"https://example.org/a".into())
    );
}

#[tokio::test]
async fn a_failed_predecessor_read_aborts_without_poisoning_retry() {
    use futures_util::StreamExt;
    use rusqlite::Connection;
    let module = Module::compile("lunch-poll/main.tsx");
    let s = module.start().await;
    let mut actor = s.socket(1).await;
    actor.commit(module.event(1, "join", [])).await;
    drop(actor);
    s.stop().await;
    let retry = || {
        let mut event = module.add(2, "recovered");
        event.dependencies.push(1u64.to_le_bytes().to_vec());
        event
    };
    let original: Vec<u8> = {
        let db = Connection::open(module.database()).unwrap();
        let original = db
            .query_row("SELECT outcome FROM events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            db.execute("UPDATE events SET outcome=x'00'", []).unwrap(),
            1
        );
        original
    };
    let s = module.start().await;
    let mut actor = s.socket(1).await;
    actor.submit(retry()).await;
    let closed = tokio::time::timeout(std::time::Duration::from_secs(10), actor.socket.next())
        .await
        .unwrap();
    use commonfabric_core_abi::session::{Closing, Control};
    let message = closed.unwrap().unwrap().into_data();
    assert!(
        matches!(
            Control::decode(&message),
            Some(Control::Closing {
                reason: Closing::Restart,
                ..
            })
        ),
        "{:?}",
        ServerMessage::decode(&message)
    );
    drop(actor);
    s.stop().await;
    {
        let db = Connection::open(module.database()).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM events WHERE retry_key=?",
                [2u64.to_le_bytes()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            db.execute("UPDATE events SET outcome=?", [original])
                .unwrap(),
            1
        );
    }
    let s = module.start().await;
    let mut actor = s.socket(1).await;
    actor.commit(retry()).await;
    drop(actor);
    s.stop().await;
    assert_eq!(module.rows("options").len(), 1);
}

#[tokio::test]
async fn mixed_scope_uses_only_the_authenticated_sessions_supplied_field() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.tsx");
    let mixed = include_str!("../../../../base/pattern-language/survey/lunch-poll/main.tsx")
        .replace("Private<Default<string, \"\">>", "Default<string, \"\">")
        .replacen(
            "Administration & Pick<Poll, \"options\">",
            "Administration & Pick<Poll, \"options\" | \"optionDraft\">",
            1,
        )
        .replace(
            "const name = value.trim();",
            "const name = state.optionDraft.trim();",
        );
    std::fs::write(&path, mixed).unwrap();
    let m = Module::compile(path.to_str().unwrap());
    let s = m.start().await;
    let mut actor = s.socket(1).await;
    actor.commit(m.event(1, "join", [])).await;
    let draft = FieldId(m.field("/PerSession", "optionDraft"));
    let mut event = m.add(2, "ignored");
    event
        .session_values
        .fields
        .insert((m.session_row(1), draft), text("from draft"));
    actor.commit(event).await;
    let mut wrong = m.add(3, "ignored");
    wrong
        .session_values
        .fields
        .insert((m.session_row(2), draft), text("foreign"));
    assert_eq!(
        actor.outcome(wrong).await,
        Outcome::Refused {
            reason: call::ReceivedReason::plain(ReasonClass::Invalid)
        }
    );
    assert_eq!(
        actor.outcome(m.add(4, "ignored")).await,
        Outcome::Refused {
            reason: call::ReceivedReason::plain(ReasonClass::Invalid)
        }
    );
    drop(actor);
    s.stop().await;
    let options = m.rows("options");
    assert_eq!(options.len(), 1);
    assert_eq!(
        options[0].fields[&m.field("options", "title")],
        Stored::text(&"from draft".into())
    );
    assert!(m.rows("/PerSession").is_empty());
}

#[tokio::test]
async fn groups_keep_absent_null_and_a_value_apart_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.tsx");
    let source = r#"import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
interface Issue { closed_at?: string | null }
type State = { issues: Issue[]; seen: Default<string, ""> };
const receive = handler<{ text: string }, State>(({ text }, s) => {
  const issues: { closed_at?: string | null }[] = JSON.parse(text);
  for (const issue of issues) s.issues.push(issue);
});
const count = handler<void, State>((_, s) => {
  const dates = [...new Set(s.issues.map((i) => i.closed_at))];
  const groups = new Map<string, number>();
  for (const date of dates) {
    const name = date === undefined ? "(absent)" : date === null ? "(null)" : date;
    groups.set(name, s.issues.filter((i) => i.closed_at === date).length);
  }
  const absent = s.issues.filter((i) => i.closed_at === undefined).length;
  const empty = s.issues.filter((i) => i.closed_at === null).length;
  const word = s.issues.filter((i) => i.closed_at === "null").length;
  const named = [...groups].map(([name, n]) => `${name}=${n}`).toSorted().join(" ");
  s.seen = `${named}; ${dates.length} ${absent} ${empty} ${word}`;
});
export default pattern((s: PatternState<State>) => ({
  receive: receive(s),
  count: count(s),
  filedCount: s.issues.length,
}));
"#;
    std::fs::write(&path, source).unwrap();
    let module = Module::compile(path.to_str().unwrap());
    let service = module.start().await;
    let mut socket = service.socket(1).await;
    let day = r#"{"closed_at":"2026-01-02"}"#;
    let issues = format!(r#"[{{}},{{"closed_at":null}},{day},{{"closed_at":null}},{day},{day}]"#);
    socket
        .commit(module.event(1, "receive", [text(&issues)]))
        .await;
    socket.commit(module.event(2, "count", [])).await;
    drop(socket);
    service.stop().await;
    let seen = || {
        let field = module.field("/PerSpace", "seen");
        let rows = module.rows("/PerSpace");
        rows[0].fields[&field].clone()
    };
    let expected = "(absent)=1 (null)=2 2026-01-02=3; 3 1 2 0";
    assert_eq!(seen(), Stored::text(&expected.into()));

    let service = module.start().await;
    let mut socket = service.socket(1).await;
    let more = r#"[{"closed_at":null},{"closed_at":"null"},{}]"#;
    socket
        .commit(module.event(3, "receive", [text(more)]))
        .await;
    socket.commit(module.event(4, "count", [])).await;
    drop(socket);
    service.stop().await;
    let expected = "(absent)=2 (null)=3 2026-01-02=3 null=1; 4 2 3 1";
    assert_eq!(seen(), Stored::text(&expected.into()));
}

#[tokio::test]
async fn deliveries_skip_an_unaffected_view_on_the_same_connection() {
    let module = Module::compile("lunch-poll/main.tsx");
    let service = module.start().await;
    let mut actor = service.socket(1).await;
    let mut sibling = service.socket(1).await;
    let mut observer = service.socket(2).await;
    for socket in [&mut sibling, &mut observer] {
        socket.subscribe(1).await;
        socket.subscribe_view(2, 2, module.output("joined")).await;
    }
    actor.commit(module.event(1, "join", [])).await;
    let ids = |f: FrameMessage| f.deltas.into_iter().map(|d| d.sub_id).collect::<Vec<_>>();
    // Both viewers see the new member. Only the actor's own joined flag changes.
    assert_eq!(ids(sibling.frame().await), [1, 2]);
    assert_eq!(ids(observer.frame().await), [1]);
    let option = created(&actor.commit(module.add(2, "A")).await);
    observer.frame().await;
    actor.commit(module.cast(3, option, 0)).await;
    assert_eq!(ids(observer.frame().await), [1]);
    drop((actor, sibling, observer));
    service.stop().await;
}
