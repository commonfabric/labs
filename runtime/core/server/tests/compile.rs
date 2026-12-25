//! Exercises compiler admission, process failures, and save authority.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/compiler.rs"]
mod compiler;

use std::{fs, path::Path};

use commonfabric_core_compiler::{
    CompileResponse, Limits,
    emit::{emit, new_plan},
};
use commonfabric_core_ir::plan::{LineageId, TypeDef};
use commonfabric_core_server::{
    compile::{CompileConfig, CompileError, CompileMode, CompilePool, CompileResult},
    exec_core::{PatternSpace, UpgradeAuthority},
};
use commonfabric_core_store::{events::PrincipalId, sequencer::QueuedEvent};
use commonfabric_core_verify::InstalledPlan;
use compiler::{binary, request};

const A: PrincipalId = PrincipalId([1; 32]);
const B: PrincipalId = PrincipalId([2; 32]);

fn pool(config: CompileConfig) -> CompilePool {
    CompilePool::new(config).unwrap()
}

fn local() -> CompileConfig {
    CompileConfig {
        mode: CompileMode::InProcess,
        ..Default::default()
    }
}

fn run(pool: &CompilePool, input: &[u8]) -> CompileResult {
    pool.submit(A, input)?.blocking_recv().unwrap()
}

#[test]
fn isolated_by_default_and_identical_on_success_and_rejection() {
    let config = CompileConfig {
        executable: Some(binary()),
        ..Default::default()
    };
    assert_eq!(config.mode, CompileMode::Isolated);
    let isolated = pool(config);
    let local = pool(local());
    for (source, accepted) in [("export const x = 1", true), ("const =", false)] {
        let input = request(source).encode().unwrap();
        let output = run(&isolated, &input).unwrap();
        assert_eq!(output, run(&local, &input).unwrap());
        assert_eq!(
            matches!(
                CompileResponse::decode(&output).unwrap(),
                CompileResponse::Analyzed { .. }
            ),
            accepted
        );
    }
}

#[test]
fn size_limits_apply_before_queueing_and_depth_before_parsing() {
    let service = pool(CompileConfig {
        per_minute: 1,
        max_module_bytes: 32,
        limits: Limits {
            max_modules: 2,
            max_total_bytes: 40,
            max_nesting_depth: 2,
            ..Default::default()
        },
        ..local()
    });
    let mut modules = request("");
    modules.modules.insert("b.ts".into(), "".into());
    modules.modules.insert("c.ts".into(), "".into());
    let mut total = request(&" ".repeat(21));
    total.modules.insert("b.ts".into(), " ".repeat(20));
    for invalid in [request(&" ".repeat(33)), modules, total] {
        assert_eq!(
            service.submit(A, &invalid.encode().unwrap()).unwrap_err(),
            CompileError::SizeLimit
        );
    }
    assert_eq!(
        service.submit(A, b"bad").unwrap_err(),
        CompileError::InvalidRequest
    );
    let deep = request("export const x = (((0)))").encode().unwrap();
    let result = run(&service, &deep).unwrap();
    let CompileResponse::Rejected(errors) = CompileResponse::decode(&result).unwrap() else {
        panic!("Unbounded nesting")
    };
    assert_eq!(errors[0].message, "nesting limit exceeded");
}

#[test]
fn rate_is_per_principal_across_requests_and_has_a_retry_time() {
    let service = pool(CompileConfig {
        per_minute: 1,
        ..local()
    });
    let input = request("export {}").encode().unwrap();
    let first = service.submit(A, &input).unwrap();
    assert!(matches!(
        service.submit(A, &input),
        Err(CompileError::Busy {
            retry_after_ms: 1..=60_000
        })
    ));
    let second = service.submit(B, &input).unwrap();
    assert_eq!(
        first.blocking_recv().unwrap().unwrap(),
        second.blocking_recv().unwrap().unwrap()
    );
    let third = service.submit(PrincipalId([3; 32]), &input).unwrap();
    assert!(third.blocking_recv().unwrap().is_ok());
}

#[test]
fn child_heap_limit_is_a_host_error() {
    let service = pool(CompileConfig {
        executable: Some(binary()),
        memory_bytes: 1,
        ..Default::default()
    });
    assert_eq!(
        run(&service, &request("export {}").encode().unwrap()),
        Err(CompileError::MemoryLimit)
    );
}

#[cfg(unix)]
#[test]
fn child_confinement_and_failures_leave_the_next_compile_intact() {
    use std::process::Command;

    // Link the probe against the same native dependencies Cargo selected
    // for the production binary, including its private confinement module.
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("child");
    let mut rustc = Command::new("rustc");
    rustc
        .args(["--edition=2024", "tests/support/child.rs", "-o"])
        .arg(&program);
    for name in ["libc", "commonfabric_core_compiler"] {
        rustc
            .arg("--extern")
            .arg(format!("{name}={}", compiler::artifact(name).display()));
    }
    // Each library's dependencies sit beside the files Cargo reports for them.
    let directories: std::collections::BTreeSet<_> = compiler::artifacts()
        .iter()
        .filter_map(|(_, file)| file.parent())
        .collect();
    for directory in directories {
        rustc
            .arg("-L")
            .arg(format!("dependency={}", directory.display()));
    }
    assert!(rustc.status().unwrap().success());
    let config = CompileConfig {
        executable: Some(program),
        workers: 1,
        cpu_seconds: 1,
        memory_bytes: 32 << 20,
        // The loop must consume a full CPU second before the wall timer
        // expires, even on a busy host. The next pool tests the wall timer.
        timeout_ms: 60_000,
        ..Default::default()
    };
    let service = pool(config.clone());
    let success = request("export {}").encode().unwrap();
    for (source, expected) in [
        ("file", CompileError::MemoryLimit),
        ("socket", CompileError::MemoryLimit),
        ("environment", CompileError::MemoryLimit),
        ("memory", CompileError::MemoryLimit),
        ("signal", CompileError::CompilerFailed),
        ("failure", CompileError::CompilerFailed),
        ("invalid", CompileError::CompilerFailed),
        ("loop", CompileError::CompilerFailed),
    ] {
        assert_eq!(
            run(&service, &request(source).encode().unwrap()),
            Err(expected),
            "{source}"
        );
        assert!(run(&service, &success).is_ok());
    }
    let timed = pool(CompileConfig {
        timeout_ms: 100,
        ..config
    });
    assert_eq!(
        run(&timed, &request("loop").encode().unwrap()),
        Err(CompileError::Timeout)
    );
}

#[cfg(unix)]
#[test]
fn principal_and_global_queue_caps_exclude_running_work() {
    use std::{io::Read, os::unix::fs::PermissionsExt, process::Command};
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("child");
    let gate = dir.path().join("gate");
    assert!(
        Command::new("mkfifo")
            .arg(&gate)
            .status()
            .unwrap()
            .success()
    );
    fs::write(
        &program,
        format!(
            "#!/bin/sh\necho ready > '{}'\nread value < '{}'\n",
            gate.display(),
            gate.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let third = PrincipalId([3; 32]);
    let service = CompilePool::new(CompileConfig {
        workers: 1,
        queue_capacity: 2,
        queued_per_principal: 1,
        executable: Some(program),
        ..Default::default()
    })
    .unwrap();
    let input = request("export {}").encode().unwrap();
    let running = service.submit(A, &input).unwrap();
    let mut ready = [0; 6];
    fs::File::open(&gate)
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"ready\n");
    let queued = service.submit(A, &input).unwrap();
    assert!(matches!(
        service.submit(A, &input),
        Err(CompileError::Busy { .. })
    ));
    let other = service.submit(B, &input).unwrap();
    assert_eq!(service.queued(), 2);
    assert!(matches!(
        service.submit(third, &input),
        Err(CompileError::Busy { .. })
    ));
    drop((queued, other));
    fs::write(gate, b"release\n").unwrap();
    assert!(running.blocking_recv().unwrap().is_err());
}

#[test]
fn only_the_current_space_owner_can_save_or_upgrade_a_verified_lineage() {
    use commonfabric_core_store::{
        binding::Store,
        log::EventOutcome,
        sequencer::{BatchLimits, BatchOptions, EventOverlay, OverlayView, Sequencer},
    };

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    use commonfabric_core_exec::roles::{Role, SpaceRoles, Subject};
    let owner = |n, p| {
        let mut db = Store::open(dir.path().join(n)).unwrap();
        db.set_member(Subject::Principal(p), Some(Role::Owner))
            .unwrap();
        db
    };
    let a = owner("a", A);
    let b = owner("b", B);
    let mut plan = new_plan(LineageId([42; 32]));
    for (index, ty) in [TypeDef::Unit, TypeDef::Int].into_iter().enumerate() {
        plan.types.push(ty);
        let artifact = emit(&plan).unwrap();
        let installed = InstalledPlan::install(&artifact.bytes, artifact.hash).unwrap();
        let event = |offset, principal: PrincipalId| QueuedEvent {
            principal: principal.0,
            plan_hash: artifact.hash.0,
            ingress: 3 * index as u64 + offset,
            target: b"upgrade".to_vec(),
            arguments: vec![],
            evidence: Some(A.0.to_vec()),
            retry_key: None,
            admitted_at_ms: 0,
            random_seed: [0; 32],
            provenance: None,
        };
        let mut space = PatternSpace {
            id: [7; 32],
            roles: SpaceRoles::new(a.members()),
        };
        let mut staged = Vec::new();
        let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
            space
                .clone()
                .stage_upgrade(event, &installed, |authority, offer| {
                    staged.push((event.principal, authority, offer.verified().hash()));
                    // The next event sees the changed ownership in the accepted prefix.
                    space.roles = SpaceRoles::new(b.members());
                    Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
                })
        };
        let report = sequencer
            .submit(
                vec![event(1, B), event(2, A), event(3, A)],
                &mut handler,
                BatchOptions::default(),
            )
            .unwrap();
        assert_eq!(staged, [(A.0, UpgradeAuthority::Owner, artifact.hash)]);
        assert!(matches!(
            report.outcomes.as_slice(),
            [
                (_, EventOutcome::Refused(_)),
                (_, EventOutcome::Accepted(_)),
                (_, EventOutcome::Refused(_))
            ]
        ));
    }
}

#[test]
fn t_life_14_one_upgrade_decision_site() {
    fn count(root: &Path) -> usize {
        fs::read_dir(root)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    return count(&path);
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    return 0;
                }
                fs::read_to_string(path)
                    .unwrap()
                    .split_whitespace()
                    .collect::<String>()
                    .matches("authorize_pattern_upgrade(")
                    .count()
            })
            .sum()
    }
    // One definition and one call across all production server modules.
    assert_eq!(
        count(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").as_path()),
        2
    );
}

#[tokio::test]
async fn authenticated_diagnostics_and_quotas_are_private_and_leave_spaces_parked() {
    use std::time::Duration;

    use commonfabric_core_abi::session::{ClientKind, Control, Open};
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_server::{
        auth::{Auth, PROTOCOL},
        http::serve_directory,
    };
    use futures_util::{SinkExt, StreamExt};
    use tokio::{net::TcpListener, sync::oneshot, time::timeout};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("parked.sqlite");
    let public = dir.path().join("public");
    fs::create_dir(&public).unwrap();
    let key = |n| SigningKey::from_seed(&[n; 32]);
    let server = key(3).did().clone();
    let limit = Duration::from_secs(10);
    let auth = Auth::new(key(3), Default::default()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let service = tokio::spawn(serve_directory(
        listener,
        public,
        auth,
        dir.path().join("data"),
        Default::default(),
        CompileConfig {
            max_frame_bytes: 4096,
            per_minute: 1,
            ..local()
        },
        async {
            let _ = done.await;
        },
    ));
    let expected_server = server.as_str();
    let send = |n: u8, source: &'static str| async move {
        let mut http = format!("ws://{addr}/api/compile")
            .into_client_request()
            .unwrap();
        http.headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (mut socket, _) = connect_async(http).await.unwrap();
        let Control::Challenge {
            nonce, identity, ..
        } = Control::decode(&socket.next().await.unwrap().unwrap().into_data()).unwrap()
        else {
            panic!()
        };
        assert_eq!(identity, expected_server);
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            keys: vec![],
            signing_key: key(n).public_key().to_vec(),
            signature: commonfabric_core_server::lifecycle::open_proof(
                &key(n),
                &nonce,
                &identity,
                &addr.to_string(),
            )
            .unwrap(),
            understands: vec!["base".into()],
            requires: vec![],
            chain: vec![],
            scope: None,
            client: None,
            client_nonce: [n; 16],
        });
        socket
            .send(Message::Binary(open.encode().unwrap().into()))
            .await
            .unwrap();
        assert!(matches!(
            Control::decode(&socket.next().await.unwrap().unwrap().into_data()),
            Some(Control::Welcome { .. })
        ));
        let bytes = request(source).encode().unwrap();
        let _ = socket.send(Message::Binary(bytes.into())).await;
        socket.next().await.and_then(Result::ok)
    };
    timeout(limit, async {
        assert!(matches!(
            send(4, "export {}").await,
            Some(Message::Binary(_))
        ));
        let (bad, good) = tokio::join!(send(1, "const ="), send(2, "export {}"));
        let decode =
            |msg: Option<Message>| CompileResponse::decode(&msg.unwrap().into_data()).unwrap();
        assert!(matches!(decode(bad), CompileResponse::Rejected(_)));
        assert!(matches!(decode(good), CompileResponse::Analyzed { .. }));
        let busy = send(1, "export {}").await.unwrap();
        let busy: serde_json::Value = serde_json::from_str(busy.to_text().unwrap()).unwrap();
        assert_eq!(busy["error"], "busy");
        assert!(busy["retry_after_ms"].as_u64().unwrap() > 0);
        stop.send(()).unwrap();
        service.await.unwrap().unwrap();
        assert!(!db.exists());
    })
    .await
    .unwrap();
}
