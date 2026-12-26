//! A host draws a pattern's reviewed control itself. The words the person
//! typed are a session field that the control's handler reads.

use super::*;
use commonfabric_core_client::{Client, Credentials, Journal, parse_lenient};
use serde_json::json;

const ROOM: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type TrustedActionWrite} from "@commonfabric/pattern-language";
type State = {
  title: Default<string,"Studio">;
  draft: PerSession<Default<string,"">>;
  posted: TrustedActionWrite<Default<string,"">,typeof post,"Post","Room">;
};
const post = handler<void,State>((_,s)=>{
  if (s.draft === "") throw new Error("Empty message.");
  s.posted = s.draft;
});
export const Room = pattern((s:PatternState<State>)=>({
  post:post(s), posted:s.posted,
  [UI]: <div data-ui-pattern="Room" data-ui-event-integrity="Room">
    <p>{s.title}</p><p>{s.posted}</p>
    <button data-ui-action="Post" discloses={[s.title]} onClick={post(s)}>Send</button>
  </div>
}));
"#;

#[tokio::test]
async fn a_control_the_host_draws_posts_the_words_in_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let compiled = compile_board(ROOM);
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    installed::synthetic(dir.path(), 7, &plan);
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let instance = *store
        .configured_instance(plan.header.lineage)
        .unwrap()
        .as_bytes();
    mounted_export::install(&mut store, ROOM, "Room", &plan, &compiled);
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let room = format!(
        "cf://{addr}/{}/cfrow1:{}",
        socket::key(7).did(),
        hex::encode(instance)
    );
    let post = parse_lenient(&format!("{room}/post"), None).unwrap();
    let posted = parse_lenient(&format!("{room}/posted"), None).unwrap();
    let credentials = Credentials {
        signer: socket::key(1),
        chain: vec![],
        scope: None,
        deployment: Some(socket::key(99).did().clone()),
    };
    let mut client = Client::connect_engine(
        &format!("ws://{addr}"),
        std::sync::Arc::new(credentials),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();

    let words = json!({"draft":"Hello"});
    for (action, session) in [("Delete", &words), ("Post", &json!({"title":"Other"}))] {
        let refused = client
            .press(&post, action, json!({}), session, [1; 32])
            .await;
        assert!(refused.is_err(), "{action} {session}");
    }
    let empty = client
        .press(&post, "Post", json!({}), &json!({}), [2; 32])
        .await
        .unwrap()
        .json;
    assert_eq!(empty["class"], "handler", "{empty}");
    let sent = client
        .press(&post, "Post", json!({}), &words, [3; 32])
        .await
        .unwrap()
        .json;
    assert_eq!(sent["status"], "committed", "{sent}");
    let read = client.read(&posted, Default::default()).await.unwrap();
    assert!(read.to_string().contains("Hello"), "{read}");
    drop(client);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
