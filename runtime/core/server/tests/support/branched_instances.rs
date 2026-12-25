//! LIFE-21. A branch reads and writes the rows that an instance had where the
//! branch starts, with an open page and without one.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{instance, pattern, text},
    refused_plans::{App, Desk, PAGE},
    undone_rows::{
        OTHER, answered, counted, gets, granted, press_on_branch, refused, save_after, save_on,
        shows, verb_of,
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

/// Only the owner may write one of the fields.
const LEVELS: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type Cfc,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own = {ownerPrincipal:CurrentPrincipal};
type State = {items:Default<{title:string}[],[]>; other:Default<string,"none">; owned:Cfc<Default<string,"not yet">,Own>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"}); s.other = `wrote ${s.items.length}`;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, other:s.other, [UI]:<p>{s.other}{s.owned}{s.draft}</p>
}));
"#;

#[tokio::test]
async fn a_branch_keeps_its_values_when_a_version_changes_who_may_write_a_field() {
    let (mut desk, root) = Desk::rooted(LEVELS).await;
    desk.add(&root).await;
    let at = root.address;
    let branch = desk.branch().await;
    press_on_branch(&mut desk, at, "add", branch).await;
    // The main line writes the same row after the branch did.
    for _ in 0..4 {
        desk.add(&root).await;
    }
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 2").await);

    // The version has no field that asks for the owner.
    let open = LEVELS
        .replace(r#" owned:Cfc<Default<string,"not yet">,Own>;"#, "")
        .replace("{s.owned}", "");
    let version = save_on(&mut desk, &root, open.clone(), branch).await;
    counted(&mut desk, &root, Some(branch), 2).await;
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 2").await);
    assert!(page_shows(&mut desk, &root, branch, "wrote 2").await);
    let event = verb_of(&mut desk, &root, &version, "add").await;
    let reply = answered(&mut desk, &event, branch).await;
    assert_eq!(result(&reply), &Value::Unit);
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 3").await);

    // This one has another such field.
    let owned = open.replace("draft:", r#"mine:Cfc<Default<string,"no">,Own>; draft:"#);
    save_after(&mut desk, (2, &version.1), owned, branch).await;
    counted(&mut desk, &root, Some(branch), 3).await;
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 3").await);
    assert!(page_shows(&mut desk, &root, branch, "wrote 3").await);
    counted(&mut desk, &root, None, 5).await;
    assert!(gets(&mut desk, at, "other", None, "wrote 5").await);

    // The main line wrote the row, and the version ends the declaration before
    // the branch writes it.
    let branch = desk.branch().await;
    let version = save_on(&mut desk, &root, open, branch).await;
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 5").await);
    let event = verb_of(&mut desk, &root, &version, "add").await;
    let reply = answered(&mut desk, &event, branch).await;
    assert_eq!(result(&reply), &Value::Unit);
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 6").await);
    assert!(page_shows(&mut desk, &root, branch, "wrote 6").await);
    desk.server.stop().await;
}

/// Only versions of the branch ask for the owner of a field, and only for a while.
#[tokio::test]
async fn a_branch_keeps_its_values_when_only_its_own_version_names_an_owner() {
    let open = LEVELS
        .replace(r#" owned:Cfc<Default<string,"not yet">,Own>;"#, "")
        .replace("{s.owned}", "");
    let owned = open.replace("draft:", r#"mine:Cfc<Default<string,"no">,Own>; draft:"#);
    let (mut desk, root) = Desk::rooted(&open).await;
    let at = root.address;
    desk.add(&root).await;
    let branch = desk.branch().await;
    press_on_branch(&mut desk, at, "add", branch).await;
    assert!(gets(&mut desk, at, "other", Some(branch), "wrote 2").await);
    let mut lock = root.lock.clone();
    for (revision, source) in [(1, &owned), (2, &open)] {
        let version = save_after(&mut desk, (revision, &lock), source.clone(), branch).await;
        let before = format!("wrote {}", revision + 1);
        assert!(gets(&mut desk, at, "other", Some(branch), &before).await);
        let event = verb_of(&mut desk, &root, &version, "add").await;
        let reply = answered(&mut desk, &event, branch).await;
        assert_eq!(result(&reply), &Value::Unit);
        let after = format!("wrote {}", revision + 2);
        assert!(gets(&mut desk, at, "other", Some(branch), &after).await);
        assert!(page_shows(&mut desk, &root, branch, &after).await);
        lock = version.1;
    }
    assert!(gets(&mut desk, at, "other", None, "wrote 1").await);
    desk.server.stop().await;
}

/// The store of a branch cannot check a field with evidence of its writer, or
/// one whose reader an input names.
const RESERVED: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type Cfc,type Confidential,type CurrentPrincipal,type Principal,type Verb,type JSX} from "@commonfabric/pattern-language";
type Reader = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:READER}];
type Entry = {open:string; text:Confidential<string,Reader>; owned:Cfc<Default<string,"no">,{ownerPrincipal:CurrentPrincipal}>};
type State = {reader:Principal; items:Default<Entry[],[]>; draft:PerSession<Default<string,"">>};
type Output = {add:Verb<void>; count:number; opens:string[]; text:Confidential<string,Reader>; [UI]:JSX.Element};
const add = handler<void,State>((_,s)=>{s.items.push({open:"for everybody",text:"for one person"});});
export const Page = pattern<State,Output>((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, opens:s.items.map(i=>i.open), text:s.items[0]?.text ?? "",
    [UI]:<p>{s.items.map(i=><b>{i.open}</b>)}{s.items[0]?.text ?? ""}{s.draft}</p>
}));
"#;

/// A branch withholds the text of a shared row by its label, before and after an
/// event of the branch writes the row.
#[tokio::test]
async fn a_branch_shows_a_reserved_text_only_to_its_reader() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    let reader = did(&id(1));
    let named = RESERVED.replace("READER", r#"{input:"reader"}"#);
    let evidence = r#" owned:Cfc<Default<string,"no">,{ownerPrincipal:CurrentPrincipal}>"#;
    for source in [
        RESERVED.replace("READER", &format!("{reader:?}")),
        named.replace(evidence, ""),
        named,
    ] {
        desk.owner = desk.server.connect(1).await;
        let n = desk.next();
        let lock = pattern(&mut desk.owner, desk.space, &source, n).await;
        let n = desk.next();
        let bound = [("reader", text(&reader))];
        let at = instance(&mut desk.owner, desk.space, &lock, n, &bound).await;
        let app = App::new(&mut desk.owner, at, lock).await;
        desk.add(&app).await;
        for person in [1, OTHER] {
            desk.owner = desk.server.connect(person).await;
            let reads = person == 1;
            let branch = desk.branch().await;
            for count in [1, 2] {
                for line in [None, Some(branch)] {
                    let count = if line.is_some() { count } else { 1 };
                    shows(&mut desk, at, "count", line, count).await;
                    assert!(gets(&mut desk, at, "opens", line, "for everybody").await);
                    let read = gets(&mut desk, at, "text", line, "for one person").await;
                    assert_eq!(read, reads, "{person} {count} {line:?} {source}");
                }
                if reads {
                    assert!(page_shows(&mut desk, &app, branch, "for one person").await);
                } else if let ServerMessage::First(first) = desk.on_branch(&app, branch).await {
                    assert!(!holds(&first.rows, "for one person"));
                }
                if count == 2 {
                    break;
                }
                if !reads && source.contains(evidence) {
                    // The new row leaves out a field that only the owner of the
                    // instance may write.
                    for line in [None, Some(branch)] {
                        let n = desk.next();
                        let event = unit_event(&mut desk.owner, at, "add", n).await;
                        let reply = match line {
                            Some(branch) => answered(&mut desk, &event, branch).await,
                            None => invoke(&mut desk.owner, event).await,
                        };
                        assert_eq!(refused(&reply), ReasonClass::Policy, "{line:?}");
                    }
                    break;
                }
                press_on_branch(&mut desk, at, "add", branch).await;
            }
        }
    }
    desk.server.stop().await;
}

/// Each scope has a field that only the owner may write.
const PRIVATE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type PerUser,type Cfc,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own = {ownerPrincipal:CurrentPrincipal};
type Me = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:CurrentPrincipal}];
type State = {items:Default<{title:string}[],[]>; owned:Cfc<Default<string,"not yet">,Own>; other:Default<string,"none">; secret:PerUser<Confidential<Default<string,"empty">,Me>>;
    mine:PerUser<Cfc<Default<string,"nothing">,Own>>; copied:PerUser<Default<string,"not copied">>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"}); s.secret = "a secret"; s.mine = "a note"; s.other = "public";});
const copy = handler<void,State>((_,s)=>{s.copied = `${s.mine} copied`;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, copy:copy(s), other:s.other, secret:s.secret, mine:s.mine, copied:s.copied, [UI]:<p>{s.other}{s.secret}{s.mine}{s.copied}{s.draft}</p>
}));
"#;

/// A field for each person has its own value for everybody.
#[tokio::test]
async fn a_branch_keeps_the_values_of_each_person_apart() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(PRIVATE).await;
    let at = app.address;
    desk.add(&app).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    for person in [1, OTHER] {
        desk.owner = desk.server.connect(person).await;
        let author = person != OTHER;
        let branch = desk.branch().await;
        for line in [None, Some(branch)] {
            assert!(gets(&mut desk, at, "other", line, "public").await);
            for (name, text) in [("secret", "a secret"), ("mine", "a note")] {
                let read = gets(&mut desk, at, name, line, text).await;
                assert_eq!(read, author, "{person} {name} {line:?}");
            }
        }
        for text in ["a secret", "a note"] {
            assert_eq!(page_shows(&mut desk, &app, branch, text).await, author);
        }
        press_on_branch(&mut desk, at, "copy", branch).await;
        let copied = if author {
            "a note copied"
        } else {
            "nothing copied"
        };
        assert!(gets(&mut desk, at, "copied", Some(branch), copied).await);
    }
    desk.server.stop().await;
}
