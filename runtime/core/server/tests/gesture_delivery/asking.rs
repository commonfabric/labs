//! Requests of pages by the person who opened the page.

use super::*;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_kernel::Atom;
use commonfabric_core_server::protocol::ServerMessage;
use commonfabric_core_store::{
    binding::Store, events::PrincipalId, labels::LabelStore, members::Subject,
    schema::Value as Stored,
};
use std::collections::BTreeMap;

/// Each line is asked about together with a note that only its viewer may read.
const NOTES: &str = r#"
import { type Confidential, type CurrentPrincipal, type Default, generateText, handler, pattern, type PatternState, type PerUser, UI } from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface Line { text: string }
interface State {
  lines: Default<Line[], []>;
  note: PerUser<Private<Default<string, "note">>>;
}
const fill = handler<void, State>((_, s) => {
  for (const text of ["one", "two", "three"]) s.lines.push({ text });
});
export default pattern((s: PatternState<State>) => ({
  fill: fill(s),
  [UI]: <div>{s.lines.map((line) => {
    const answer = generateText({ prompt: `${line.text} ${s.note}`, maxRequests: 2 });
    return <p>{answer.result ?? answer.error ?? "waiting"}</p>;
  })}</div>,
}));
"#;

/// The page keeps its services when its creator has left. Each member has a
/// limit of their own, all visitors together have one, and only the person who
/// asked may read the answer.
#[tokio::test]
async fn a_page_asks_for_the_person_who_opened_it_after_its_creator_left() {
    let compiled = compile(NOTES);
    let dir = tempfile::tempdir().unwrap();
    let first = serve_demand(dir.path(), NOTES, &compiled, "model").await;
    run_verb(first.ready.address, &compiled, "fill", 1).await;
    first.ready.stop.send(()).unwrap();
    first.task.await.unwrap().unwrap();

    let [creator, member, visitor, another] = [1, 2, 3, 4];
    let person = |n| Subject::Principal(PrincipalId(socket::key(n).did().digest()));
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    for (subject, role) in [
        (person(5), Some(Role::Owner)),
        (person(creator), None),
        (person(member), Some(Role::Reader)),
        (Subject::Everyone, Some(Role::Reader)),
    ] {
        store.set_member(subject, role).unwrap();
    }
    store.park().unwrap();

    let server = serve_requests(dir.path(), &compiled, "model").await;
    let prompts = Default::default();
    let service = tokio::spawn(answer_prompts(server.service, prompts, Default::default()));
    let (addr, hash) = (server.ready.address, PlanHash(compiled.plan_hash));
    let ui = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let mut pages = vec![];
    for viewer in [member, visitor, another] {
        pages.push(socket::connect_view(addr, 7, hash, viewer, false, ui).await);
    }
    for (mut page, first) in pages {
        let mut missing = vec!["<one note>", "<two note>", "<three note>"];
        missing.retain(|text| !has_text(&first.rows, text));
        let limit = std::time::Duration::from_secs(60);
        while !missing.is_empty() {
            let update = tokio::time::timeout(limit, socket::receive(&mut page)).await;
            let Ok(ServerMessage::Frame(frame)) = update else {
                panic!("The page does not show {missing:?}")
            };
            missing.retain(|text| !frame.deltas.iter().any(|d| has_text(&d.delta, text)));
        }
    }
    server.ready.stop.send(()).unwrap();
    server.task.await.unwrap().unwrap();
    service.abort();

    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let rows = store.read(|s| s.scan_relation(server.site.relation));
    let mut asked = BTreeMap::<_, usize>::new();
    let mut seconds = BTreeMap::<_, usize>::new();
    for row in rows.unwrap() {
        let label = labels.class_shape(row.labels.existence).unwrap();
        let (Stored::Bytes(payer), Stored::Int(time)) = (&row.fields[&7], &row.fields[&6]) else {
            panic!("{row:?}")
        };
        *asked
            .entry((label.confidentiality().to_vec(), payer.clone()))
            .or_default() += 1;
        *seconds.entry((payer.clone(), time / 1000)).or_default() += 1;
    }
    let did = |n| socket::key(n).did().clone();
    let of = |viewer, payer| {
        let reader = vec![vec![Atom::User(did(viewer).to_string())]];
        ((reader, did(payer).digest().to_vec()), 3)
    };
    let expected = [of(member, member), of(visitor, 7), of(another, 7)];
    assert_eq!(asked, expected.into());
    assert!(seconds.values().all(|&count| count <= 2), "{seconds:?}");
}

/// An editor keeps the page on the session queue. Its private answer still
/// reaches the reader in that queue and when the reader opens the page again.
#[tokio::test]
async fn a_page_with_an_editor_asks_for_a_private_answer() {
    let source = r#"
import {type Confidential, type CurrentPrincipal, type Default, generateText, pattern, type PatternState, type PerUser, type Text, UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface State {
  body: Default<Text,"abc">;
  note: PerUser<Private<Default<string,"note">>>;
}
export default pattern((s: PatternState<State>) => {
  const answer = generateText({prompt: s.note});
  return {[UI]: <main><cf-code-editor $value={s.body}/><p>{answer.result ?? answer.error ?? "waiting"}</p></main>};
});
"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    let server = serve_demand(dir.path(), source, &compiled, "model").await;
    let service = tokio::spawn(answer_prompts(
        server.service,
        Default::default(),
        Default::default(),
    ));
    let ui = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let open = || {
        socket::connect_view(
            server.ready.address,
            7,
            PlanHash(compiled.plan_hash),
            1,
            false,
            ui,
        )
    };
    let (mut page, first) = open().await;
    if !has_text(&first.rows, "<note>") {
        let answer = async {
            while let ServerMessage::Frame(frame) = socket::receive(&mut page).await {
                if frame.deltas.iter().any(|d| has_text(&d.delta, "<note>")) {
                    return;
                }
            }
            panic!("The page closed before the answer arrived");
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), answer)
            .await
            .unwrap();
    }
    let (_, again) = open().await;
    assert!(has_text(&again.rows, "<note>"));
    server.ready.stop.send(()).unwrap();
    server.task.await.unwrap().unwrap();
    service.abort();
}
