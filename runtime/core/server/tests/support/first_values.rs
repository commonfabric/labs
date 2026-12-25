//! First values of an instance whose fields name their writer.

use super::instance_bindings::{instance, pattern};
use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::identity::Id;

const PAGE: &str = r#"
import {handler,pattern,type Default,type PatternState,type WriteAuthorizedBy,UI} from "@commonfabric/pattern-language";
type State = {title:TITLE; notes:Default<{text:string}[],[]>; hint:Default<string,"">};
const rename = handler<void,State>((_,s)=>{ s.title = "renamed"; });
export const Page = pattern((s:PatternState<State>)=>({rename:rename(s), title:s.title, hint:s.hint, [UI]:<p>{s.title}</p>}));
"#;

const OPEN: &str = r#"Default<string,"none">"#;
const NAMED: &str = r#"WriteAuthorizedBy<Default<string,"none">,typeof rename>"#;

fn text(value: &str) -> Value {
    Value::text(&value.into())
}

fn creation(target: Space, lock: &PlanLock, n: u8, bindings: &[(&str, &str)]) -> EventMessage {
    let bindings = bindings.iter().map(|(name, value)| {
        let input = lock.exports.active[&format!("input:entry#Page.{name}")];
        (input, text(value))
    });
    let mut request = instantiate(target, lock, bindings.collect());
    request.client_event_id = vec![n; 32];
    request
}

#[track_caller]
fn refused(reply: &FrameMessage) {
    let outcome = &reply.outcomes[0].kind;
    let Outcome::Refused { reason } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(reason.class(), ReasonClass::Policy);
}

async fn title(owner: &mut Socket, app: Space, lock: &PlanLock) -> Vec<u8> {
    let view = lock.views.active["entry#Page.title"];
    rows(owner, app, view, None).await
}

/// An installation runs no handler, so it cannot give a field that names its
/// writer a value. An instance from before the field had a writer keeps its value.
#[tokio::test]
async fn an_installation_cannot_give_a_field_that_names_its_writer_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let lock = pattern(&mut owner, target, &PAGE.replace("TITLE", OPEN), 1).await;
    let before = instance(&mut owner, target, &lock, 2, &[("title", text("before"))]).await;

    let message = SourceMessage::SavePattern {
        request_id: 5,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), PAGE.replace("TITLE", NAMED))].into(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    };
    let options = options(3, Condition::ExpectedRevision(1));
    let (saved, _) = save_message(&mut owner, message, options).await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();

    assert_value(&title(&mut owner, before, &lock).await, text("before"));
    // A value that equals the default is a value that somebody gives.
    for (n, value) in [(4, "forged"), (5, "none")] {
        let request = creation(target, &lock, n, &[("title", value)]);
        refused(&invoke(&mut owner, request).await);
    }
    let after = instance(&mut owner, target, &lock, 6, &[("hint", text("a hint"))]).await;
    assert_value(&title(&mut owner, after, &lock).await, text("none"));

    // Binding an input again writes the field too.
    let input = i64::from(lock.exports.active["input:entry#Page.title"]);
    let arguments = vec![Value::Ref(before.1), Value::Int(input), text("forged")];
    let bind = event(target, 7, SpaceVerbId::Bind, arguments, None);
    refused(&invoke(&mut owner, bind).await);
    assert_value(&title(&mut owner, before, &lock).await, text("before"));

    for (n, app) in [(8, before), (9, after)] {
        invoke_unit(&mut owner, app, "rename", n).await;
        assert_value(&title(&mut owner, app, &lock).await, text("renamed"));
    }
    assert_ne!(Id::from_bytes(before.1), Id::from_bytes(after.1));
    server.stop().await;
}
