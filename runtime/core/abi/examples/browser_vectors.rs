//! Produces CRAB frames through the checked server encoder for the host integration test.
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
use commonfabric_core_abi::{encode_first, encode_frame};
use commonfabric_core_exec::client::{release::*, *};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::verify_plan;
use fixture::*;
use std::io::Write;

fn emit(bytes: Vec<u8>) {
    let mut out = std::io::stdout().lock();
    out.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
    out.write_all(&bytes).unwrap();
}

fn component() {
    let mut plan = fixture();
    let args = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(KEY, field(INT)), (COUNT, field(REF))].into(),
    });
    plan.types[6] = TypeDef::Signature {
        parameters: vec![args],
        result: UNIT,
    };
    let lookup = QueryId(2);
    plan.queries.insert(lookup, point_query());
    let function = &mut plan.functions[1];
    function.body.parameters = vec![args];
    function.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(
            Some(REF),
            Operation::RowGet {
                row: ValueId(0),
                field: COUNT,
            },
        ),
    ];
    let mut effects = EffectSummary::default();
    effects.reads.queries.insert(lookup);
    effects.reads.relations.insert(REL);
    function.effects = effects.clone();
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.argument_row_type = args;
    handler.effects = effects.clone();
    let verb = plan.interface.verbs.get_mut(&VerbId(0)).unwrap();
    verb.argument_row_type = args;
    verb.effects = effects;
    let binding = scan_template(&mut plan, REL, ROW);
    binding.prediction = Prediction::ConfirmedOnly;
    binding.argument_row_type = args;
    binding.arguments = [
        (
            KEY,
            EventArgument::Payload {
                name: "value".into(),
            },
        ),
        (COUNT, EventArgument::Handle { name: "row".into() }),
    ]
    .into();
    binding.lookups = vec![EventLookup {
        query: lookup,
        parameters: [(
            ParameterId(0),
            EventArgument::Handle {
                name: "lookup".into(),
            },
        )]
        .into(),
    }];
    let binding = binding.clone();
    plan.templates.get_mut(&TemplateId(0)).unwrap().root = TemplateNode::Component {
        component: "cf-input".into(),
        properties: Default::default(),
        children: vec![TemplateNode::Hole { hole: HoleId(0) }],
        events: [("cf-submit".into(), binding)].into(),
    };
    let verified = verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first.rows[0].row.expiry = Some(2);
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    let support = [confirmed(0, 1)];
    let checked = release.first(&first, &support, &[], true).unwrap();
    emit(encode_first(&checked).unwrap());
}

fn empty_scan() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let verified = verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first.rows.clear();
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    emit(encode_first(&release.first(&first, &[], &[], true).unwrap()).unwrap());
}

#[path = "../../exec/tests/client/list.rs"]
mod list;

fn slots(bootstrap: bool, mut record: impl FnMut(Vec<u8>)) {
    let (plan, first) = list::list();
    let verified = verify_plan(&plan).unwrap();
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    let initial = release.first(&first, &[], &[], bootstrap).unwrap();
    let mut recipient = Recipient::new(first.session.clone());
    recipient.admit(&initial).unwrap();
    record(encode_first(&initial).unwrap());
    for sequence in 2..=4 {
        let frame = list::reorder(first.policy.clone(), sequence);
        let releases = [(
            1,
            Release {
                plan: &verified,
                policy: frame.deltas[0].policy.as_ref().unwrap(),
                session: &first.session,
            },
        )]
        .into();
        let checked = CheckedFrame::check(&frame, &[], &recipient, &releases).unwrap();
        record(encode_frame(&checked).unwrap());
        recipient = checked.into_recipient();
    }
}

// Each frame is also pinned in tests/source.hex. The browser test compares
// independent TypeScript values with these exact bytes.
fn source() {
    use SourceMessage::*;
    use commonfabric_core_abi::source::{
        Declaration, Diagnostic, LockMode, SaveResult, Severity, SourceBundle, SourceMessage,
        SourceResult,
    };

    let plan_hash = [0xab; 32];
    let space = vec![1, 0];
    let lock = vec![0, 255];
    let bundle = SourceBundle {
        entry: "a.ts".into(),
        modules: [
            ("a.ts".into(), "a\r\n".into()),
            ("\u{10000}.ts".into(), "\0".into()),
            ("\u{e000}.ts".into(), String::new()),
        ]
        .into(),
        lock: Some(lock.clone()),
    };
    let send = |m: SourceMessage| {
        let bytes = m.encode().unwrap();
        assert_eq!(SourceMessage::decode(&bytes), Some(m));
        emit(bytes);
    };
    for (id, mode) in [
        (1, LockMode::Init),
        (2, LockMode::Update),
        (3, LockMode::Check),
    ] {
        let mut input = bundle.clone();
        if id == 1 {
            input.lock = None;
        }
        send(SavePattern {
            request_id: id,
            space: space.clone(),
            bundle: input,
            lock_mode: mode,
            expected_plan_hash: (id == 2).then_some(plan_hash),
        });
    }
    send(FetchSource {
        request_id: 4,
        space,
        plan_hash,
    });
    let diagnostic = |severity| Diagnostic {
        file: "a.ts".into(),
        line: 12,
        column: 3,
        rule: "D16".into(),
        severity,
        message: "limit 🪶".into(),
    };
    let compiler_version = "v1".to_string();
    for (index, result) in [
        SaveResult::Accepted {
            plan_hash,
            sub_plan_hashes: vec![[0xcd; 32]],
            lock,
            diagnostics: vec![diagnostic(Severity::Notice)],
        },
        SaveResult::Rejected {
            diagnostics: vec![diagnostic(Severity::Error)],
        },
        SaveResult::Busy {
            retry_after_ms: 250,
        },
        SaveResult::Mismatch {
            expected_plan_hash: [0xcd; 32],
            plan_hash,
            compiler_version: compiler_version.clone(),
        },
        SaveResult::Refused,
        SaveResult::Fault,
    ]
    .into_iter()
    .enumerate()
    {
        use commonfabric_core_abi::outcome as call;
        send(SavePatternResult {
            outcome: (index == 0).then(|| {
                Box::new(call::Outcome {
                    observation: None,
                    event: None,
                    request: Some(2),
                    generation: 1,
                    disposition: call::Disposition::Committed {
                        positions: call::Positions {
                            space: 7,
                            user: None,
                        },
                        result: call::Shown::Value(call::Value::Bytes(vec![0, 255])),
                        minted: vec![],
                    },
                })
            }),
            seq: index as u64 + 1,
            request_id: 2,
            result,
        });
    }
    for (index, result) in [
        SourceResult::Found {
            bundle_hash: [0xef; 32],
            bundle: bundle.clone(),
            compiler_version: compiler_version.clone(),
            declaration: Some(Declaration {
                module: "\u{e000}.ts".into(),
                export: "part".into(),
            }),
            debug: Some(vec![7, 8]),
        },
        SourceResult::Found {
            bundle_hash: [0xef; 32],
            bundle: SourceBundle {
                lock: None,
                ..bundle
            },
            compiler_version,
            declaration: None,
            debug: None,
        },
        SourceResult::NoSource,
        SourceResult::Refused,
    ]
    .into_iter()
    .enumerate()
    {
        send(SourceReply {
            seq: index as u64 + 7,
            request_id: 4,
            plan_hash,
            result,
        });
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--source") {
        return source();
    }
    if std::env::args().nth(1).as_deref() == Some("--slots") {
        return slots(true, emit);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(mode @ ("--native-slots" | "--native-slots-bootstrap")) =
        std::env::args().nth(1).as_deref()
    {
        let mut core = commonfabric_core_abi::Core::default();
        return slots(mode == "--native-slots-bootstrap", |bytes| {
            core.native_deliver(&bytes).unwrap();
            emit(bytes);
            emit(core.native_tick(1, 0.).unwrap().expect("visible changes"));
        });
    }
    component();
    empty_scan();
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first.subscription.window.after = Some(
        "cfrow1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            .parse()
            .unwrap(),
    );
    let release = Release {
        plan: &verified,
        session: &first.session,
        policy: &first.policy,
    };
    // A seek anchor must belong to the confirmed query result.
    assert!(release.first(&first, &[], &[], true).is_err());
    first.subscription.window.after = None;
    first.subscription.window.count = Some(1);
    let checked = release.first(&first, &[], &[], true).unwrap();
    let mut recipient = Recipient::new(first.session.clone());
    recipient.admit(&checked).unwrap();
    emit(encode_first(&checked).unwrap());
    let frame = Frame {
        sequence: 2,
        plans: vec![],
        deltas: vec![ConfirmedDelta {
            window: None,
            subscription: 1,
            request_id: None,
            policy: Some(first.policy.clone()),
            space_position: 2,
            user_position: None,
            edits: vec![RowEdit::Put(Box::new(confirmed(2, 2)))],
        }],
        settlements: vec![Settlement {
            id: vec![1, 1, 0, 0, 0, 0, 0, 0, 0],
            outcome: Outcome::Committed,
            allocations: vec![Allocation {
                site: SiteId([3; 32]),
                ordinal: 0,
                confirmed: [2; 32],
            }],
        }],
    };
    recipient
        .pending(1, frame.settlements[0].id.clone())
        .unwrap();
    let releases = [(1, release)].into();
    emit(encode_frame(&CheckedFrame::check(&frame, &[], &recipient, &releases).unwrap()).unwrap());
}
