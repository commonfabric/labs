//! Cross-language CRAB vectors and a row client driving a live space.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[cfg(test)]
#[path = "support/installed.rs"]
mod installed;

use commonfabric_core_ir::plan::{Exit, TypeDef, ValueId, VerbId, encode_executable};

/// The exported add verb returns the reference produced by its create.
fn root_plan() -> Vec<u8> {
    let mut plan = fixture::fixture();
    plan.types[6] = TypeDef::Signature {
        parameters: vec![fixture::ROW],
        result: fixture::REF,
    };
    plan.functions[1].body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.handlers.get_mut(&fixture::HANDLER).unwrap().result = fixture::REF;
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().result = fixture::REF;
    encode_executable(&plan).unwrap()
}

// The TypeScript test links this file as a fixture writer with buildFixture().
#[cfg(not(test))]
fn main() {
    let bytes = root_plan();
    std::fs::write("root.plan", &bytes).unwrap();
    // This ABI vector has no source equivalent. Install only its verified
    // executable in the stopped fixture. The owner instantiates it over CRAB.
    if let Some(path) = std::env::args_os().nth(1) {
        let mut store = commonfabric_core_store::binding::Store::open(path).unwrap();
        commonfabric_core_server::http::PlanAssets::load(&["root.plan".into()])
            .unwrap()
            .install(&mut store)
            .unwrap();
    }
}

#[cfg(test)]
#[path = "support/driver.rs"]
mod driver;
#[cfg(test)]
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

#[cfg(test)]
mod live {
    use std::fs;

    use commonfabric_core_abi::source::{
        LockMode, SaveResult, SourceBundle, SourceMessage, SourceResult,
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_server::{
        auth::Auth,
        http::serve_directory,
        protocol::{Disposition, Outcome, ReasonClass, ServerMessage, Shown, ViewWindow, call},
    };
    use tokio::{net::TcpListener, sync::oneshot};

    use super::{driver::RowDriver, fixture::HANDLER, root_plan};

    #[tokio::test]
    async fn returns_minted_row_resumes_and_replays_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let public = root.join("public");
        fs::create_dir_all(&public).unwrap();
        let signer = SigningKey::generate().unwrap();
        let deployment = SigningKey::generate().unwrap();
        let server = deployment.did().clone();
        let plan = commonfabric_core_ir::plan::decode_executable(&root_plan()).unwrap();
        super::installed::root(root, 1, &signer, &plan);
        let auth = Auth::new(deployment, Default::default()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            root.join("spaces"),
            Default::default(),
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        let prefix = super::installed::prefix(1);
        let connect = |hash| RowDriver::connect(addr, &prefix, &signer, server.as_str(), hash);
        let mut driver = connect(None).await;
        let hash = driver.root.plan_hash;
        assert_ne!(driver.root.instance_id, hash);
        let ServerMessage::First(first) = driver.subscribe(1, None).await else {
            panic!("Missing baseline")
        };
        assert_eq!(first.seq, 1);
        let generation = driver.generation.unwrap();
        assert_eq!(first.dictionaries.plans, 0u32.to_le_bytes());
        assert_eq!(driver.messages().len(), 1);
        assert!(matches!(
            driver
                .window(
                    1,
                    ViewWindow {
                        cursor: vec![],
                        count: 10
                    }
                )
                .await,
            ServerMessage::Frame(_)
        ));
        assert!(matches!(
            driver.source(hash).await,
            SourceMessage::SourceReply {
                result: SourceResult::NoSource,
                ..
            }
        ));

        // One integer argument at field zero.
        let args = hex::decode("0100000000000000020700000000000000").unwrap();
        let event = driver.event(HANDLER.0, args.clone(), Some(vec![0x42; 32]));
        let outcome = driver.invoke(&event).await;
        let Outcome::Receipt(receipt) = &outcome else {
            panic!("{outcome:?}")
        };
        let Disposition::Committed {
            positions,
            result,
            minted,
        } = &receipt.disposition
        else {
            panic!("{receipt:?}")
        };
        assert_eq!(minted.len(), 1);
        assert_eq!(*result, Shown::Value(call::Value::Ref(minted[0].id)));
        assert!(positions.space > first.positions.space);
        let invalid = driver.event(HANDLER.0, vec![], None);
        assert!(matches!(driver.invoke(&invalid).await,
                Outcome::Rejected { reason } if reason.class() == ReasonClass::Invalid));
        let mut denied = driver.event(HANDLER.0, args, None);
        denied.evidence = Some(vec![1]);
        let Outcome::Receipt(receipt) = driver.invoke(&denied).await else {
            panic!("Expected refusal")
        };
        assert!(matches!(receipt.disposition,
                Disposition::Refused { reason } if reason.class() == ReasonClass::Evidence));
        driver.unsubscribe(1).await;
        driver.close().await;

        let mut retry = connect(Some(hash)).await;
        assert_eq!(retry.root.instance_id.as_slice(), event.instance);
        let ServerMessage::First(replacement) = retry
            .subscribe(1, Some((generation, first.positions)))
            .await
        else {
            panic!("Expected replacement")
        };
        assert_eq!(replacement.seq, 1);
        assert_eq!(replacement.positions.space, positions.space);
        assert!(!replacement.rows.is_empty());
        assert_eq!(retry.invoke(&event).await, outcome);

        let text = r#"import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));"#;
        let bundle = SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), text.into())].into(),
            lock: None,
        };
        let saved = retry.save(bundle, LockMode::Init, None).await;
        let SourceMessage::SavePatternResult {
            result: SaveResult::Accepted { .. },
            outcome: Some(receipt),
            request_id,
            ..
        } = saved
        else {
            panic!("{saved:?}")
        };
        assert_eq!(receipt.request, Some(request_id));
        assert!(matches!(receipt.disposition, Disposition::Committed {
            result: Shown::Value(call::Value::Bytes(ref digest)), ..
        } if digest.len() == 32));
        retry.close().await;
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    }
}

#[cfg(test)]
mod vectors {
    use commonfabric_core_abi::source::{
        LockMode, SaveResult, SourceBundle, SourceMessage, SourceResult,
    };
    use commonfabric_core_server::protocol::{
        ClientMessage, DecodeError, Disposition, EventOutcome, Outcome, ReceivedReason, Refusal,
        ServerMessage, Shown, ViewWindow, call,
    };
    use hex::encode as hex;
    use serde::Deserialize;
    use serde_json::{Value, json};

    #[derive(Deserialize)]
    struct Vectors {
        accepted: Vec<Vector>,
        skipped: Vec<Vector>,
        unknown: Vec<Vector>,
        refused: Vec<Vector>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Vector {
        direction: String,
        hex: String,
        #[serde(default)]
        zero_bytes: usize,
        #[serde(default)]
        value: Value,
        canonical: Option<String>,
        after: Option<String>,
        name: Option<String>,
    }

    fn positions(space: u64, user: Option<u64>) -> Value {
        let mut value = json!({"space": space.to_string()});
        if let Some(n) = user {
            value["user"] = json!(n.to_string());
        }
        value
    }

    fn window(w: &ViewWindow) -> Value {
        json!({"cursor": hex(&w.cursor), "count": w.count})
    }

    fn client(message: &ClientMessage) -> Value {
        match message {
            ClientMessage::Subscribe(m) => json!({
                "kind": "subscribe", "subId": m.sub_id, "requestId": m.request_id,
                "space": hex(&m.space), "instance": hex(&m.instance), "view": m.view,
                "parameters": hex(&m.parameters), "window": window(&m.window),
                "heldPlanHashes": m.held_plan_hashes.iter().map(hex).collect::<Vec<_>>(),
                "positions": m.positions.map(|p| positions(p.space, p.user)),
                "includeChanges": m.include_changes
            }),
            ClientMessage::Window(m) => json!({
                "kind": "window", "subId": m.sub_id, "requestId": m.request_id, "window": window(&m.window)
            }),
            ClientMessage::Unsubscribe(m) => json!({"kind": "unsubscribe", "subId": m.sub_id}),
            ClientMessage::DesignateRoot {
                client_event_id,
                space,
                instance,
            } => json!({
                "kind": "designateRoot", "clientEventId": hex(client_event_id),
                "space": hex(space), "instance": instance.as_ref().map(hex)
            }),
            ClientMessage::Event(m) => json!({
                "kind": "event", "clientEventId": hex(&m.client_event_id), "space": hex(&m.space),
                "instance": hex(&m.instance), "planHash": m.plan.map(hex), "handler": m.handler,
                "createdAtMs": m.created_at_ms, "owningRow": m.owning_row.as_ref().map(hex),
                "arguments": hex(&m.arguments), "sessionValues": hex(&m.session_values),
                "dependencies": m.dependencies.iter().map(hex).collect::<Vec<_>>(),
                "evidence": m.evidence.as_ref().map(hex)
            }),
        }
    }

    fn reason(r: &ReceivedReason) -> Value {
        use call::Detail::*;
        let mut value = json!({"class": r.class().name()});
        if let Some(case) = r.class().case() {
            value["case"] = json!(case);
        }
        if let Some(detail) = r.detail() {
            value["detail"] = match detail {
                Position(n) | Field(n) => json!(n),
                Window(n) => json!(n.to_string()),
                Dependency(id) => json!(hex(id)),
                Handler(text) => json!(String::from_utf16(text).unwrap()),
                Row(id) => json!(hex(id)),
                Policy(site) => json!(site),
                Limit { limit, value } => {
                    json!({"limit": limit.name(), "value": value.to_string()})
                }
            };
        }
        value
    }

    fn receipt(item: &call::ReceivedOutcome) -> Value {
        let mut value = match &item.disposition {
            Disposition::Committed {
                positions: p,
                result,
                minted,
            } => {
                let result = match result {
                    Shown::Withheld => json!({"kind": "withheld"}),
                    Shown::Value(v) => {
                        let shown = match v {
                            call::Value::Unit => json!({"kind": "unit"}),
                            call::Value::Bytes(bytes) => {
                                json!({"kind": "bytes", "value": hex(bytes)})
                            }
                            call::Value::Ref(id) => json!({"kind": "ref", "value": hex(id)}),
                            _ => panic!("Unexpected result {v:?}"),
                        };
                        json!({"kind": "value", "value": shown})
                    }
                };
                let minted: Vec<_> = minted
                    .iter()
                    .map(|row| {
                        json!({
                            "site": hex(row.site), "ordinal": row.ordinal.to_string(), "id": hex(row.id)
                        })
                    })
                    .collect();
                json!({"kind": "committed", "positions": positions(p.space, p.user), "result": result, "minted": minted})
            }
            Disposition::Refused { reason: r } => json!({"kind": "refused", "reason": reason(r)}),
            Disposition::PlanChanged => json!({"kind": "plan-changed"}),
            Disposition::Fault => json!({"kind": "fault"}),
            Disposition::Undisclosed => json!({"kind": "undisclosed"}),
        };
        value["generation"] = json!(item.generation.to_string());
        if let Some(request) = item.request {
            value["requestId"] = json!(request);
        }
        value
    }

    fn reply(event: &EventOutcome) -> Value {
        let mut value = match &event.kind {
            Outcome::Receipt(item) => {
                assert_eq!(item.event.as_ref(), Some(&event.client_event_id));
                receipt(item)
            }
            Outcome::Rejected { reason: r } => json!({"kind": "rejected", "reason": reason(r)}),
            Outcome::Busy { retry_after_ms } => {
                json!({"kind": "busy", "retryAfterMs": retry_after_ms})
            }
            Outcome::Unknown(_) => json!({"kind": "unknown"}),
            other => panic!("Expected full reply, got {other:?}"),
        };
        value["clientEventId"] = json!(hex(&event.client_event_id));
        value
    }

    fn server(message: &ServerMessage) -> Value {
        match message {
            ServerMessage::First(m) => json!({
                "kind": "first", "seq": m.seq.to_string(), "subId": m.sub_id, "requestId": m.request_id,
                "positions": positions(m.positions.space, m.positions.user),
                "plans": hex(&m.dictionaries.plans), "identifiers": hex(&m.dictionaries.identifiers),
                "labels": hex(&m.dictionaries.labels), "rows": hex(&m.rows),
                "supportRows": hex(&m.support_rows), "changes": m.changes.as_ref().map(hex)
            }),
            ServerMessage::Frame(m) => {
                let deltas: Vec<_> = m
                    .deltas
                    .iter()
                    .map(|d| {
                        json!({
                            "subId": d.sub_id, "requestId": d.request_id, "delta": hex(&d.delta),
                            "positions": positions(d.positions.space, d.positions.user)
                        })
                    })
                    .collect();
                json!({
                    "kind": "frame", "seq": m.seq.to_string(), "plans": hex(&m.dictionaries.plans),
                    "identifiers": hex(&m.dictionaries.identifiers), "labels": hex(&m.dictionaries.labels),
                    "deltas": deltas, "outcomes": m.replies.iter().map(reply).collect::<Vec<_>>()
                })
            }
            ServerMessage::Refusal(m) => {
                let mut value = json!({"kind": "refusal", "seq": m.seq.to_string(), "subId": m.sub_id,
                    "requestId": m.request_id, "reason": "refused"});
                if let Refusal::Busy { retry_after_ms } = m.reason {
                    value["reason"] = json!("busy");
                    value["retryAfterMs"] = json!(retry_after_ms);
                }
                value
            }
            ServerMessage::Stream(m) => json!({"kind": "stream", "seq": m.seq.to_string(),
                "subId": m.sub_id, "hole": hex(&m.hole), "text": String::from_utf16(&m.text).unwrap()}),
        }
    }

    fn bundle(b: &SourceBundle) -> Value {
        let modules: serde_json::Map<_, _> = b
            .modules
            .iter()
            .map(|(name, text)| (name.clone(), json!(hex(text))))
            .collect();
        json!({"entry": b.entry, "modules": modules, "lock": b.lock.as_ref().map(hex)})
    }

    fn source(message: &SourceMessage) -> Value {
        match message {
            SourceMessage::SavePattern {
                request_id,
                space,
                bundle: b,
                lock_mode,
                expected_plan_hash,
            } => {
                let mode = match lock_mode {
                    LockMode::Check => "check",
                    LockMode::Init => "init",
                    LockMode::Update => "update",
                };
                json!({"kind": "save", "requestId": request_id, "space": hex(space), "bundle": bundle(b),
                    "lockMode": mode, "expectedPlanHash": expected_plan_hash.map(hex)})
            }
            SourceMessage::FetchSource {
                request_id,
                space,
                plan_hash,
            } => json!({
                "kind": "source", "requestId": request_id, "space": hex(space), "planHash": hex(plan_hash)
            }),
            SourceMessage::SavePatternResult {
                seq,
                request_id,
                result:
                    SaveResult::Accepted {
                        plan_hash,
                        sub_plan_hashes,
                        lock,
                        diagnostics,
                    },
                outcome: Some(item),
            } => {
                assert!(item.event.is_none());
                assert!(diagnostics.is_empty());
                json!({"kind": "saved", "seq": seq.to_string(), "requestId": request_id, "result": {
                    "kind": "accepted", "planHash": hex(plan_hash), "lock": hex(lock),
                    "subPlanHashes": sub_plan_hashes.iter().map(hex).collect::<Vec<_>>(),
                    "diagnostics": [], "outcome": receipt(item)
                }})
            }
            SourceMessage::SourceReply {
                seq,
                request_id,
                plan_hash,
                result:
                    SourceResult::Found {
                        bundle: b,
                        bundle_hash,
                        compiler_version,
                        declaration: Some(d),
                        debug,
                    },
            } => {
                let mut result = bundle(b);
                result["kind"] = json!("found");
                result["planHash"] = json!(hex(plan_hash));
                result["bundleHash"] = json!(hex(bundle_hash));
                result["compilerVersion"] = json!(compiler_version);
                result["declaration"] = json!({"module": d.module, "export": d.export});
                result["debug"] = json!(debug.as_ref().map(hex));
                json!({"kind": "bundle", "seq": seq.to_string(), "requestId": request_id, "result": result})
            }
            other => panic!("Unexpected source result {other:?}"),
        }
    }

    fn control(message: &commonfabric_core_abi::session::Control) -> Value {
        use commonfabric_core_abi::session::{ClientKind, Control};
        match message {
            Control::Challenge {
                nonce,
                identity,
                time,
                offers,
                requires,
            } => {
                json!({"kind":"challenge","nonce":hex(nonce),"identity":identity,"time":time.to_string(),"offers":offers,"requires":requires})
            }
            Control::Open(m) => {
                let mut value = json!({"kind":"open","clientKind":"row","understands":m.understands,"requires":m.requires,"clientNonce":hex(m.client_nonce),"signingKey":hex(&m.signing_key),"signature":hex(&m.signature),"chain":m.chain.iter().map(hex).collect::<Vec<_>>()});
                if let ClientKind::Engine(core) = &m.kind {
                    value["clientKind"] = json!("engine");
                    value["core"] = json!({"formats":core.formats,"profiles":core.profiles.iter().map(hex).collect::<Vec<_>>()});
                }
                if let Some(scope) = &m.scope {
                    value["scope"] = json!(hex(scope));
                }
                if let Some(info) = &m.client {
                    value["client"] = json!({"name":info.name,"build":info.build});
                }
                value
            }
            Control::Welcome {
                offers,
                principal,
                expires,
                renewal_nonce,
                retry_window_ms,
                limits,
                token,
                server_key,
                server_signature,
            } => {
                let mut value = json!({"kind":"welcome","principal":principal,"expires":expires.to_string(),"renewalNonce":hex(renewal_nonce),"retryWindowMs":retry_window_ms.to_string(),"limits":limits,"token":hex(token),"serverSignature":hex(server_signature)});
                if !offers.is_empty() {
                    value["offers"] = json!(offers);
                }
                if let Some(key) = server_key {
                    value["serverKey"] = json!(hex(key));
                }
                value
            }
            Control::Refused {
                reason,
                features,
                retry_after_ms,
            } => {
                let mut v = json!({"kind":"refused","reason":reason,"features":features});
                if let Some(ms) = retry_after_ms {
                    v["retryAfterMs"] = json!(ms);
                }
                v
            }
            Control::Renew { signature } => json!({"kind":"renew","signature":hex(signature)}),
            Control::Renewed {
                expires,
                renewal_nonce,
            } => {
                json!({"kind":"renewed","expires":expires.to_string(),"renewalNonce":hex(renewal_nonce)})
            }
            Control::Closing {
                reason,
                retry_after_ms,
            } => {
                let mut v = json!({"kind":"closing","reason":reason});
                if let Some(ms) = retry_after_ms {
                    v["retryAfterMs"] = json!(ms);
                }
                v
            }
        }
    }

    impl Vector {
        // A skipped kind, and an unknown answer, have a valid envelope but no
        // known encoding. Only decoder failures count as refusals.
        fn decode(&self) -> Result<(Value, Option<Vec<u8>>), String> {
            let mut bytes = hex::decode(&self.hex).unwrap();
            bytes.resize(bytes.len() + self.zero_bytes, 0);
            let decoded = match (self.direction.as_str(), bytes.get(5)) {
                (direction, Some(13..=19)) => {
                    use commonfabric_core_abi::session::Control;
                    let message = Control::decode(&bytes).ok_or("not a control message")?;
                    if matches!(message, Control::Open(_) | Control::Renew { .. })
                        != (direction == "client")
                    {
                        return Err("wrong direction".into());
                    }
                    return Ok((control(&message), message.encode()));
                }
                ("client", Some(8 | 9)) | ("server", Some(10 | 11)) => {
                    let m = SourceMessage::decode(&bytes).ok_or("not a source message")?;
                    return Ok((source(&m), Some(m.encode().unwrap())));
                }
                ("client", _) => {
                    ClientMessage::decode(&bytes).map(|m| (client(&m), m.encode().ok()))
                }
                ("server", _) => {
                    ServerMessage::decode(&bytes).map(|m| (server(&m), m.encode().ok()))
                }
                _ => panic!("Unknown direction"),
            };
            match decoded {
                Ok(message) => Ok(message),
                Err(DecodeError::Unknown { kind }) => {
                    Ok((json!({"kind": "unknown", "tag": kind}), None))
                }
                Err(DecodeError::Invalid(error)) => Err(error.to_string()),
            }
        }

        fn check(&self) {
            let (value, encoded) = self
                .decode()
                .unwrap_or_else(|error| panic!("{error}: {} {}", self.direction, self.hex));
            assert_eq!(value, self.value);
            if let Some(bytes) = encoded {
                assert_eq!(
                    hex(bytes),
                    self.canonical.as_ref().unwrap_or(&self.hex).as_str()
                );
            }
        }
    }

    #[test]
    fn t_conn_1_checks_values_bytes_skips_and_refusals() {
        let vectors: Vectors =
            serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
        for vector in &vectors.accepted {
            assert!(vector.decode().unwrap().1.is_some());
            vector.check();
        }
        for vector in &vectors.unknown {
            assert_eq!(vector.decode().unwrap(), (vector.value.clone(), None));
        }
        for vector in &vectors.skipped {
            vector.check();
            let after = vector.after.as_ref().unwrap();
            vectors
                .accepted
                .iter()
                .find(|v| v.value["kind"] == *after)
                .unwrap()
                .check();
        }
        for vector in &vectors.refused {
            assert!(vector.decode().is_err(), "Accepted {:?}", vector.name);
        }
    }
}
