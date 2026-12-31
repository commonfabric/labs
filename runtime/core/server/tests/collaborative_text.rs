//! Exercises editor delivery through signed sockets and the directory writer.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

#[path = "support/bundle.rs"]
mod bundle;

use commonfabric_core_abi::collaborative::*;
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::{collaborative::Change, plan::decode_hashed_executable};
use commonfabric_core_server::protocol::{ClientMessage, EventMessage, Outcome, ServerMessage};
use futures_util::{SinkExt, StreamExt};
use socket::Socket;
use std::collections::BTreeSet;
use tokio_tungstenite::tungstenite::Message;

async fn send(s: &mut Socket, bytes: Vec<u8>) {
    s.send(Message::Binary(bytes.into())).await.unwrap();
}

async fn next(s: &mut Socket) -> Update {
    loop {
        let bytes = tokio::time::timeout(socket::LIMIT, s.next())
            .await
            .expect("waiting for editor delivery")
            .unwrap()
            .unwrap()
            .into_data();
        if let Some(mut deliveries) = Delivery::decode(&bytes) {
            assert_eq!(deliveries.len(), 1);
            return std::sync::Arc::unwrap_or_clone(deliveries.remove(0).update);
        }
        let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
            panic!("Unexpected message")
        };
        assert!(frame.outcomes.is_empty(), "{:?}", frame.outcomes);
    }
}

/// The outcome of the edit that the person on `s` sent.
async fn outcome(s: &mut Socket) -> Outcome {
    let reply = async {
        loop {
            let ServerMessage::Frame(mut frame) = socket::receive(s).await else {
                panic!("Unexpected message")
            };
            if let Some(reply) = frame.outcomes.pop() {
                return reply.kind;
            }
        }
    };
    tokio::time::timeout(socket::LIMIT, reply)
        .await
        .expect("waiting for the outcome of an edit")
}

fn selection() -> Selection {
    Selection {
        version: 0,
        from: 0,
        to: 2,
        name: "Avery".encode_utf16().collect(),
    }
}

#[tokio::test]
async fn editors_receive_version_steps_and_only_live_authenticated_siblings() {
    exercise_editors(false, NOTE).await;
}

#[tokio::test]
async fn a_delegated_edit_names_the_person_and_the_agent_on_the_submission() {
    exercise_editors(true, NOTE).await;
}

const NOTE: &str = r#"
        import { type Text, type Default, type PatternState, pattern, UI } from "@commonfabric/pattern-language";
        interface Note { body: Default<Text,"abc"> }
        export default pattern((s: PatternState<Note>)=>({body:s.body,[UI]:<cf-code-editor $value={s.body}/>}));
    "#;

#[tokio::test]
async fn generation_keeps_the_editor_stream_attached_to_the_session() {
    exercise_editors(false, r#"
        import { type Text, type Default, type PatternState, pattern, generateText, UI } from "@commonfabric/pattern-language";
        interface Note { body: Default<Text, "abc"> }
        export default pattern((s: PatternState<Note>) => {
            const answer = generateText({ prompt: "" });
            return {
                body: s.body,
                [UI]: <div><cf-code-editor $value={s.body}/><p>{answer.result ?? "idle"}</p></div>,
            };
        });
    "#).await;
}

async fn exercise_editors(delegated: bool, source: &str) {
    for directory in [false, true] {
        exercise_writer(delegated, source, directory).await;
    }
}

async fn exercise_writer(delegated: bool, source: &str, directory: bool) {
    let dir = tempfile::tempdir().unwrap();
    let CompileResponse::Analyzed {
        executable: Some(executable),
        ..
    } = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    })
    else {
        panic!("Expected an executable")
    };
    let (plan, hash) = decode_hashed_executable(&executable.plan_bytes).unwrap();
    let (&view, holes) = plan.interface.text_editors.iter().next().unwrap();
    let editor = Editor {
        sub_id: 1,
        view: view.0,
        hole: holes.keys().next().unwrap().0,
        at: None,
    };
    let request = |action| {
        let editor = editor.clone();
        Request { editor, action }.encode().unwrap()
    };
    let path = dir.path().join("note.plan");
    std::fs::write(&path, &executable.plan_bytes).unwrap();
    let assets = commonfabric_core_server::http::PlanAssets::load(&[path]).unwrap();
    let seed = commonfabric_core_server::exec_core::Bootstrap {
        inputs: bundle::singleton_inputs(&executable.updated_lock),
        ..Default::default()
    };
    installed::seed(dir.path(), 1, &plan, assets, &[2, 3], seed);
    let durable_batch = || {
        let db =
            commonfabric_core_store::binding::Store::open(installed::path(dir.path(), 1)).unwrap();
        let batch = db
            .reader()
            .unwrap()
            .read(|s| Ok(s.image_positions()?.batch))
            .unwrap();
        db.park().unwrap();
        batch
    };
    let before = durable_batch();
    if delegated {
        installed::home(dir.path(), 3);
    }
    let forced = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let policy = commonfabric_core_server::directory::CreationPolicy {
        force_directory: directory.then(|| forced.clone()),
        ..Default::default()
    };
    let (addr, stop, task) = installed::serve_with_policy(dir.path(), policy).await;
    let connect = |n| socket::connect_view(addr, 1, hash, n, false, view.0);
    let (mut alice, _) = connect(2).await;
    let (mut bob, _) = connect(3).await;
    for s in [&mut alice, &mut bob] {
        send(s, request(Action::Snapshot)).await;
        assert_eq!(
            next(s).await,
            Update::Snapshot {
                version: 0,
                value: vec![97, 98, 99]
            }
        );
        send(s, request(Action::Join)).await;
        assert_eq!(
            next(s).await,
            Update::Presence {
                admitted: true,
                records: vec![]
            }
        );
    }
    // A person who joins has no caret yet, so nobody else is told.
    send(&mut bob, request(Action::Publish(selection()))).await;
    let Update::Presence { records, .. } = next(&mut alice).await else {
        panic!("Missing publisher")
    };
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].principal, installed::id(3));
    assert_eq!(records[0].selection, selection());
    assert!(matches!(next(&mut bob).await,Update::Presence{records,..} if records.is_empty()));
    send(&mut bob, request(Action::Leave)).await;
    assert_eq!(
        next(&mut bob).await,
        Update::Presence {
            admitted: false,
            records: vec![]
        }
    );
    assert_eq!(
        next(&mut alice).await,
        Update::Presence {
            admitted: true,
            records: vec![]
        }
    );
    send(&mut bob, request(Action::Publish(selection()))).await;
    assert_eq!(
        next(&mut bob).await,
        Update::Presence {
            admitted: false,
            records: vec![]
        }
    );
    send(&mut bob, request(Action::Join)).await;
    assert_eq!(
        next(&mut bob).await,
        Update::Presence {
            admitted: true,
            records: vec![]
        }
    );
    send(&mut bob, request(Action::Publish(selection()))).await;
    assert!(
        matches!(next(&mut alice).await, Update::Presence { records, .. } if records.len() == 1)
    );
    assert!(matches!(
        next(&mut bob).await,
        Update::Presence { admitted: true, .. }
    ));
    bob.close(None).await.unwrap();
    assert_eq!(
        next(&mut alice).await,
        Update::Presence {
            admitted: true,
            records: vec![]
        }
    );
    let (mut bob, _) = if delegated {
        let open = socket::agent(addr, 3, commonfabric_core_identity::Scope::ALL).await;
        socket::view_in(open, addr, 1, hash, false, view.0).await
    } else {
        connect(3).await
    };
    send(&mut bob, request(Action::Snapshot)).await;
    assert!(matches!(
        next(&mut bob).await,
        Update::Snapshot { version: 0, .. }
    ));
    let instance = alice.instance;
    let edit = |id: u8, base| {
        ClientMessage::Event(EventMessage {
            client_event_id: vec![id; 32],
            space: installed::id(1).to_vec(),
            instance: instance.to_vec(),
            plan: Some(hash.0),
            handler: EDIT,
            created_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            arguments: Submission {
                editor: editor.clone(),
                base,
                changes: vec![Change {
                    from: 1,
                    to: 1,
                    insert: vec![id.into()],
                }],
            }
            .encode()
            .unwrap(),
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        })
        .encode()
        .unwrap()
    };
    if delegated {
        use commonfabric_core_identity::{Covered, Role, Scope};
        use commonfabric_core_server::protocol::ReasonClass;
        let reader = Scope {
            role: Role::Reader,
            ..Scope::ALL
        };
        let named = Scope {
            verbs: Covered::Only(vec![([1; 32], "save".into())]),
            ..Scope::ALL
        };
        for (id, scope) in [(68, reader), (69, named)] {
            let open = socket::agent(addr, 3, scope).await;
            let (mut limited, _) = socket::view_in(open, addr, 1, hash, false, view.0).await;
            send(&mut limited, request(Action::Snapshot)).await;
            assert!(matches!(
                next(&mut limited).await,
                Update::Snapshot { version: 0, .. }
            ));
            send(&mut limited, edit(id, 0)).await;
            if id == 68 {
                assert!(matches!(
                    next(&mut limited).await,
                    Update::Snapshot { version: 0, .. }
                ));
            }
            assert!(matches!(outcome(&mut limited).await,
                Outcome::Rejected { reason } | Outcome::Refused { reason }
                if reason.class() == ReasonClass::SCOPE));
        }
    }
    {
        let (author, other) = (&mut alice, &mut bob);
        send(author, edit(65, 0)).await;
        assert_eq!(
            next(author).await,
            Update::Edit {
                version: 1,
                event: Some(vec![65; 32]),
                changes: vec![Change {
                    from: 1,
                    to: 1,
                    insert: vec![65]
                }]
            }
        );
        assert!(matches!(
            next(other).await,
            Update::Edit {
                event: None,
                version: 1,
                ..
            }
        ));
        assert!(matches!(outcome(author).await, Outcome::Committed { .. }));
    }
    send(&mut bob, edit(66, 0)).await;
    assert_eq!(
        next(&mut bob).await,
        Update::Edit {
            version: 2,
            event: Some(vec![66; 32]),
            changes: vec![Change {
                from: 2,
                to: 2,
                insert: vec![66]
            }]
        }
    );
    assert!(matches!(
        next(&mut alice).await,
        Update::Edit {
            event: None,
            version: 2,
            ..
        }
    ));
    assert!(matches!(outcome(&mut bob).await, Outcome::Committed { .. }));
    send(&mut bob, request(Action::Snapshot)).await;
    assert_eq!(
        next(&mut bob).await,
        Update::Snapshot {
            version: 2,
            value: "aABbc".encode_utf16().collect()
        }
    );
    send(
        &mut bob,
        request(Action::Resume {
            base: 0,
            event: Some(vec![66; 32]),
        }),
    )
    .await;
    assert!(matches!(
        next(&mut bob).await,
        Update::Edit {
            version: 1,
            event: None,
            ..
        }
    ));
    assert!(
        matches!(next(&mut bob).await,Update::Edit{version:2,event:Some(id),..} if id==vec![66;32])
    );
    // An unavailable base gets a fresh snapshot. No edit is synthesized.
    send(
        &mut bob,
        request(Action::Resume {
            base: 3,
            event: None,
        }),
    )
    .await;
    assert_eq!(
        next(&mut bob).await,
        Update::Snapshot {
            version: 2,
            value: "aABbc".encode_utf16().collect()
        }
    );
    // A submission against a future version must also restore the
    // author's cursor. Its text never reaches the field.
    send(&mut bob, edit(67, 3)).await;
    assert_eq!(
        next(&mut bob).await,
        Update::Snapshot {
            version: 2,
            value: "aABbc".encode_utf16().collect()
        }
    );
    assert!(matches!(
        outcome(&mut bob).await,
        Outcome::Refused { .. } | Outcome::Rejected { .. }
    ));
    // A page opens all of its editors at once.
    let (page, _) = connect(2).await;
    let (template, ..) = plan.shared_editors().next().unwrap();
    let (mut requests, mut answers) = page.inner.split();
    let open = async {
        for mount in 0..MAX_STREAMS as u32 {
            for action in [Action::Snapshot, Action::Join] {
                let editor = Editor {
                    at: Some(Occurrence {
                        space: installed::id(1),
                        instance,
                        path: vec![],
                        plan: hash.0,
                        template: template.0,
                        row: None,
                        mount,
                    }),
                    ..editor.clone()
                };
                let request = Request { editor, action }.encode().unwrap();
                requests
                    .feed(Message::Binary(request.into()))
                    .await
                    .unwrap();
            }
        }
        requests.flush().await.unwrap();
    };
    let opened = async {
        let (mut texts, mut rooms) = (BTreeSet::new(), BTreeSet::new());
        while texts.len() < MAX_STREAMS || rooms.len() < MAX_STREAMS {
            let bytes = answers.next().await.unwrap().unwrap().into_data();
            let Some(deliveries) = Delivery::decode(&bytes) else {
                ServerMessage::decode(&bytes).expect("the session goes on");
                continue;
            };
            for Delivery { editor, update } in deliveries {
                let mount = editor.at.unwrap().mount;
                assert!(match update.as_ref() {
                    Update::Snapshot { version: 2, .. } => texts.insert(mount),
                    Update::Presence { admitted: true, .. } => rooms.insert(mount),
                    other => panic!("{other:?}"),
                });
            }
        }
    };
    let both = async { tokio::join!(open, opened) };
    tokio::time::timeout(socket::LIMIT, both)
        .await
        .expect("waiting for the editors of a page");
    drop((alice, bob));
    stop.send(()).unwrap();
    let ended = tokio::time::timeout(socket::LIMIT, task).await;
    ended
        .expect("waiting for the server to stop")
        .unwrap()
        .unwrap();
    // The directory also settles the reader's refused edit. A named verb
    // limit excludes the editor before admission.
    installed::wait_for_park(installed::path(dir.path(), 1));
    assert_eq!(durable_batch(), before + 3 + u64::from(delegated));
    if directory {
        assert_eq!(forced.load(std::sync::atomic::Ordering::Relaxed), 3);
    }
    if delegated {
        use commonfabric_core_kernel::IntegrityAtom;
        use commonfabric_core_store::{binding::Store, labels::LabelStore, log::read_batch};
        let store = Store::open(installed::path(dir.path(), 1)).unwrap();
        let (ingress, class) = store
            .read(|snapshot| {
                let head = snapshot.image_positions()?;
                let batch = read_batch(snapshot, head.generation, head.batch - 1)?.unwrap();
                let event = &batch.events[0];
                assert_eq!(event.principal, installed::id(3));
                Ok((event.ingress, event.arguments[0].label))
            })
            .unwrap();
        let proof = store.event_provenance(ingress).unwrap().unwrap();
        assert_eq!(proof.delegate.0, installed::id(socket::AGENT));
        let labels = LabelStore::open(&store).unwrap();
        assert_eq!(
            labels.class_shape(class).unwrap().integrity(),
            &[IntegrityAtom::AuthoredFor {
                principal: socket::key(3).did().as_str().into(),
                delegate: socket::key(socket::AGENT).did().as_str().into(),
            }]
        );
    }
}
