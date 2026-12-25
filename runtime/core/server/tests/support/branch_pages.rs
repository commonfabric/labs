//! What the page of an instance on a branch shows of other instances.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{
        FieldSource, LINKED_TITLE, address, fork_now, instance, link, only_row, pattern, text,
        three_spaces,
    },
    observations::created,
    *,
};
use commonfabric_core_compiler::PlanLock;

const CARD: &str = r#"
import {handler, pattern, UI, type PatternState} from "@commonfabric/pattern-language";
type State = {title: string};
const onMain = handler<void, State>((_, s) => { s.title = s.title + " on main"; });
const onBranch = handler<void, State>((_, s) => { s.title = s.title + " on branch"; });
export const Page = pattern((s: PatternState<State>) => ({
    title: s.title, onMain: onMain(s), onBranch: onBranch(s), [UI]: <p>{s.title}</p>
}));
"#;

const DESK: &str = r#"
import {isUnavailable, pattern, UI, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Card = {title: string};
type State = {near: InstanceRef<Card>; far: InstanceRef<Card>; own: string};
export const Page = pattern((s: PatternState<State>) => ({
    [UI]: <div><p>{s.own}</p><p>{isUnavailable(s.near.title) ? "no card" : s.near.title}</p>
        <p>{s.far.title}</p></div>
}));
"#;

/// Everything that the page of `app` brings its reader.
async fn shown(owner: &mut Socket, app: Space, lock: &PlanLock, branch: Option<u64>) -> Vec<u8> {
    let view = lock.views.active["entry#Page.[UI]"];
    match read(owner, app, view, vec![], branch).await {
        ServerMessage::First(first) => first.rows,
        other => panic!("{branch:?} {other:?}"),
    }
}

async fn on_branch(owner: &mut Socket, request: EventMessage, branch: u64) {
    let request = ClientMessage::Event(request).encode_scoped(Some(branch));
    let reply = exchange(owner, request.unwrap()).await;
    let reply = FrameMessage::decode_batch(&reply).unwrap().0;
    assert_eq!(result(&reply), &Value::Unit);
}

/// An instance of the same space has the rows of the branch, and one of another
/// space has its present ones. One that the branch removed is unavailable there.
#[tokio::test]
async fn a_page_on_a_branch_shows_the_values_of_other_instances() {
    let (_dir, server, mut owner, [here, there, _]) = three_spaces().await;
    let card = pattern(&mut owner, here, CARD, 1).await;
    let near = instance(&mut owner, here, &card, 2, &[("title", text("near"))]).await;
    let other = pattern(&mut owner, there, CARD, 3).await;
    let far = instance(&mut owner, there, &other, 4, &[("title", text("far"))]).await;
    let desk = pattern(&mut owner, here, DESK, 5).await;
    let given = [
        ("near", Value::Ref(near.1)),
        ("far", address(&server, far)),
        ("own", text("own text")),
    ];
    let app = instance(&mut owner, here, &desk, 6, &given).await;
    let branch = fork_now(&mut owner, here, 7).await;
    for scope in [None, Some(branch)] {
        let page = shown(&mut owner, app, &desk, scope).await;
        for text in ["own text", "near", "far"] {
            assert!(holds(&page, text), "{scope:?} {text}");
        }
    }

    let press = unit_event(&mut owner, near, "onBranch", 8).await;
    on_branch(&mut owner, press, branch).await;
    invoke_unit(&mut owner, near, "onMain", 9).await;
    invoke_unit(&mut owner, far, "onMain", 10).await;
    let main = shown(&mut owner, app, &desk, None).await;
    assert!(holds(&main, "near on main") && holds(&main, "far on main"));
    assert!(!holds(&main, "on branch"));
    let page = shown(&mut owner, app, &desk, Some(branch)).await;
    assert!(holds(&page, "near on branch") && holds(&page, "far on main"));
    assert!(!holds(&page, "near on main"));

    let remove = event(here, 11, SpaceVerbId::Remove, one(near.1), None);
    on_branch(&mut owner, remove, branch).await;
    let page = shown(&mut owner, app, &desk, Some(branch)).await;
    for text in ["own text", "no card", "far on main"] {
        assert!(holds(&page, text), "{text}");
    }
    assert!(!holds(&page, "near"));
    let main = shown(&mut owner, app, &desk, None).await;
    assert!(holds(&main, "near on main"));
    server.stop().await;
}

/// A field that is linked to a row of another instance has the value of the
/// branch.
#[tokio::test]
async fn a_page_on_a_branch_shows_a_linked_field() {
    let source = r#"
import {handler, pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = {items: Default<{title: string}[], []>};
const add = handler<void, State>((_, s) => { s.items.push({title: "first"}); });
const onMain = handler<void, State>((_, s) => { for (const i of s.items) i.title = "main line"; });
const onBranch = handler<void, State>((_, s) => { for (const i of s.items) i.title = "branch"; });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), onMain: onMain(s), onBranch: onBranch(s), items: s.items,
    [UI]: <p>{s.items.length}</p>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let list = pattern(&mut owner, space, source, 1).await;
    let holder = instance(&mut owner, space, &list, 2, &[]).await;
    invoke_unit(&mut owner, holder, "add", 3).await;
    let items = list.views.active["entry#Page.items"];
    let relation = list.relations.active["entry#Page.items"];
    let field = FieldSource {
        instance: holder.1,
        relation,
        row: only_row(&server, &mut owner, space, (holder, items)).await,
        field: list.fields[&relation].active["title"],
    };
    let page = pattern(&mut owner, space, LINKED_TITLE, 4).await;
    let app = (
        space.0,
        created(&link(&mut owner, space, &page, field, 5).await),
    );
    let branch = fork_now(&mut owner, space, 6).await;
    for scope in [None, Some(branch)] {
        let shown = shown(&mut owner, app, &page, scope).await;
        assert!(holds(&shown, "first"), "{scope:?}");
    }
    let press = unit_event(&mut owner, holder, "onBranch", 7).await;
    on_branch(&mut owner, press, branch).await;
    invoke_unit(&mut owner, holder, "onMain", 8).await;
    let main = shown(&mut owner, app, &page, None).await;
    assert!(holds(&main, "main line"));
    let forked = shown(&mut owner, app, &page, Some(branch)).await;
    assert!(holds(&forked, "branch") && !holds(&forked, "main line"));
    server.stop().await;
}
