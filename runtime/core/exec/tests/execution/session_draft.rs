//! Submits the shell's list fixture against a directory delivery that contains
//! session inputs and omits the durable counter.

use super::*;

const SESSION_LIST: &str = include_str!("../../../../shell/test/session-list.fixture.tsx");

fn submit_draft(source: &str) -> Result<Submission, Refusal> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let mut first = baseline(&plan);
    first.rows.clear();
    first.subscription.view = ViewId(lock.views.active["entry#ListView.[UI]"]);
    for (&relation, def) in &plan.relations {
        if def.scope == Scope::PerSession {
            for (name, &field) in &lock.fields[&relation.0].active {
                for prefix in ["input", "state"] {
                    if let Some(&id) = lock
                        .exports
                        .active
                        .get(&format!("{prefix}:entry#ListView.{name}"))
                    {
                        first.policy.inputs.insert(
                            InputId(id),
                            FieldUse {
                                relation,
                                field: FieldId(field),
                            },
                        );
                    }
                }
            }
        }
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let mounted = core.tick(1.).unwrap();
    let instance = mounted
        .changes
        .iter()
        .find_map(|c| match c {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        })
        .unwrap();
    core.submit_with(
        Gesture {
            event_type: "cf-input".into(),
            payload: [(
                "detail".into(),
                GesturePayload::Literal(Literal::String {
                    value: "Milk".into(),
                }),
            )]
            .into(),
            ..click(instance)
        },
        2.,
        Ok,
    )
}

#[test]
fn optional_item_does_not_block_local_typing() {
    let submission = submit_draft(SESSION_LIST).unwrap();
    assert!(submission.event.is_none());
    assert!(submission.render.changes.iter().any(
        |c| matches!(c, Change::SetHole { value, .. } if *value.value == Value::Text("Milk".into()))
    ));
}

#[test]
fn missing_required_input_still_refuses() {
    let required = SESSION_LIST.replace("minted: Default<number, 0>", "minted: number");
    assert!(matches!(submit_draft(&required), Err(Refusal::Refused)));
}
