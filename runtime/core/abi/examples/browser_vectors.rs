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

fn slots() {
    let (plan, first) = list::list();
    let verified = verify_plan(&plan).unwrap();
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    let initial = release.first(&first, &[], &[], true).unwrap();
    let mut recipient = Recipient::new(first.session.clone());
    recipient.admit(&initial).unwrap();
    emit(encode_first(&initial).unwrap());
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
        emit(encode_frame(&checked).unwrap());
        recipient = checked.into_recipient();
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--slots") {
        return slots();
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
