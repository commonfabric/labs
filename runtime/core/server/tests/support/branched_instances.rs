//! LIFE-21. A branch reads and writes the rows that an instance had where the
//! branch starts, with an open page and without one.

use super::{
    cross_space_verbs::holds,
    instance_bindings::instance,
    refused_plans::{App, Desk, PAGE},
    undone_rows::{
        OTHER, answered, counted, gets, granted, press_on_branch, save_on, shows, verb_of,
    },
    *,
};

/// Whether the page of an instance on a branch shows `text`.
async fn page_shows(desk: &mut Desk, app: &App, branch: u64, text: &str) -> bool {
    let page = desk.on_branch(app, branch).await;
    let ServerMessage::First(first) = page else {
        panic!("{page:?}")
    };
    holds(&first.rows, text)
}

/// Merges a branch. The main line accepts each of its events.
async fn merged(desk: &mut Desk, branch: u64, events: usize) {
    let n = desk.next();
    let id = one(branch.to_le_bytes());
    let merge = event(desk.space, n, SpaceVerbId::Merge, id, None);
    let merge = invoke(&mut desk.owner, merge).await;
    assert_merge(result(&merge), &vec![None; events]);
}

/// The rows of the root and of another instance are in the same tables. The
/// main line removes the other instance after the branch was made.
#[tokio::test]
async fn a_verb_on_a_branch_reads_the_lists_of_the_root() {
    let (mut desk, root) = Desk::rooted(COPIES).await;
    let n = desk.next();
    let sibling = instance(&mut desk.owner, desk.space, &root.lock, n, &[]).await;
    let sibling = App::new(&mut desk.owner, sibling, root.lock.clone()).await;
    desk.add(&root).await;
    for _ in 0..2 {
        desk.add(&sibling).await;
    }
    let kept = desk.branch().await;
    let removed = desk.branch().await;
    for branch in [kept, removed] {
        if branch == removed {
            let n = desk.next();
            let id = one(sibling.address.1);
            let remove = event(desk.space, n, SpaceVerbId::Remove, id, None);
            let remove = invoke(&mut desk.owner, remove).await;
            assert_eq!(result(&remove), &Value::Unit);
        }
        counted(&mut desk, &root, Some(branch), 1).await;
        counted(&mut desk, &sibling, Some(branch), 2).await;
        press_on_branch(&mut desk, root.address, "add", branch).await;
        counted(&mut desk, &root, Some(branch), 2).await;
        counted(&mut desk, &sibling, Some(branch), 2).await;
        assert!(page_shows(&mut desk, &root, branch, "saw 2").await);
    }
    counted(&mut desk, &root, None, 1).await;
    merged(&mut desk, removed, 1).await;
    counted(&mut desk, &root, None, 2).await;
    assert!(gets(&mut desk, root.address, "seen", None, "saw 2").await);
    desk.server.stop().await;
}

/// Copies the number of rows, so the result of the event depends on the list.
const COPIES: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type State = {/*field*/items:Default<{title:string}[],[]>; seen:Default<string,"none">; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"}); s.seen = `saw ${s.items.length}`;});
/*verb*/
export const Page = pattern((s:PatternState<State>)=>({
    /*export*/add:add(s), count:s.items.length, seen:s.seen, [UI]:<p>{s.seen}{s.draft}</p>
}));
"#;

/// The main line does not know the version that the root runs on the branch.
#[tokio::test]
async fn a_version_of_a_branch_reads_the_lists_of_the_root() {
    let (mut desk, root) = Desk::rooted(COPIES).await;
    for _ in 0..2 {
        desk.add(&root).await;
    }
    let branch = desk.branch().await;
    let verb = "const note = handler<void,State>((_,s)=>{s.seen = `read ${s.items.length}`;});";
    let source = COPIES
        .replace("/*verb*/", verb)
        .replace("/*export*/", "note:note(s), ");
    let version = save_on(&mut desk, &root, source, branch).await;
    counted(&mut desk, &root, Some(branch), 2).await;
    let event = verb_of(&mut desk, &root, &version, "note").await;
    let reply = answered(&mut desk, &event, branch).await;
    assert_eq!(result(&reply), &Value::Unit);
    assert!(page_shows(&mut desk, &root, branch, "read 2").await);
    assert!(gets(&mut desk, root.address, "seen", None, "saw 2").await);

    // The installation of the root names no column for this field.
    let branch = desk.branch().await;
    let source = COPIES
        .replace("/*field*/", "level:Default<number,7>; ")
        .replace("{s.seen}", "{`${s.seen} at ${s.level}`}");
    save_on(&mut desk, &root, source, branch).await;
    assert!(page_shows(&mut desk, &root, branch, "saw 2 at 7").await);
    counted(&mut desk, &root, Some(branch), 2).await;
    desk.server.stop().await;
}

const OWNED: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type Cfc,type CurrentPrincipal} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; other:Default<string,"none">; owned:Cfc<Default<string,"not yet">,{ownerPrincipal:CurrentPrincipal}>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"}); s.other = "written";});
const own = handler<void,State>((_,s)=>{s.owned = "by the owner";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), own:own(s), count:s.items.length, other:s.other, owned:s.owned, [UI]:<p>{s.items.length}{s.owned}{s.draft}</p>
}));
"#;

/// Nobody has written the field that only its owner may write, so there is no
/// evidence for its default. The branch still gives what the main line gives.
async fn keeps_an_owned_field(mut desk: Desk, app: App) {
    let at = app.address;
    desk.add(&app).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    let mut own = None;
    for (person, texts) in [
        (1, ["not yet", "by the owner"]),
        (OTHER, ["by the owner"; 2]),
    ] {
        desk.owner = desk.server.connect(person).await;
        let branch = desk.branch().await;
        own.get_or_insert(branch);
        for line in [None, Some(branch)] {
            assert!(
                gets(&mut desk, at, "owned", line, texts[0]).await,
                "{line:?}"
            );
        }
        assert!(page_shows(&mut desk, &app, branch, texts[0]).await);
        press_on_branch(&mut desk, at, "add", branch).await;
        shows(&mut desk, at, "count", Some(branch), 2).await;
        shows(&mut desk, at, "count", None, 1).await;
        assert!(gets(&mut desk, at, "owned", Some(branch), texts[0]).await);

        // Only the person who created the instance may write the field.
        let mut answers = Vec::new();
        for line in [Some(branch), None] {
            let n = desk.next();
            let event = unit_event(&mut desk.owner, at, "own", n).await;
            let reply = match line {
                Some(branch) => answered(&mut desk, &event, branch).await,
                None => invoke(&mut desk.owner, event).await,
            };
            let refused = matches!(reply.outcomes[0].kind, Outcome::Refused { .. });
            answers.push(refused);
            assert!(
                gets(&mut desk, at, "owned", line, texts[1]).await,
                "{line:?}"
            );
        }
        assert_eq!(answers, [person == OTHER; 2]);
        assert!(page_shows(&mut desk, &app, branch, texts[1]).await);
    }
    desk.owner = desk.server.connect(1).await;
    merged(&mut desk, own.unwrap(), 2).await;
    shows(&mut desk, at, "count", None, 2).await;
    assert!(gets(&mut desk, at, "owned", None, "by the owner").await);
    desk.server.stop().await;
}

#[tokio::test]
async fn an_owned_field_of_an_instance_leaves_a_branch_usable() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(OWNED).await;
    keeps_an_owned_field(desk, app).await;
}

#[tokio::test]
async fn an_owned_field_of_the_root_leaves_a_branch_usable() {
    let (desk, root) = Desk::rooted(OWNED).await;
    keeps_an_owned_field(desk, root).await;
}
