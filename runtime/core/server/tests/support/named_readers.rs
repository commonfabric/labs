//! Fields that two named people may read, in instances that nobody has opened.
//! A person who may read such a field can use it from the first call.

use super::{
    cross_space_verbs::{holds, refused},
    instance_bindings::{
        designate, fork_now, instance, open, pattern, save_as, space_for_root, text,
    },
    *,
};

/// The field that only one handler may write.
const SIGN: &str = r#"
type Signed = {signed: Default<{url: WriteAuthorizedBy<string, typeof sign>}[], []>};
const sign = handler<void, Signed>((_, s) => { s.signed.push({url: "signed"}); });
"#;
const SIGNED: &str = "signed: Default<{url: WriteAuthorizedBy<string, typeof sign>}[], []>;";
const AUTHORED: &str = "own: Default<{url: AuthoredByCurrentUser<string>}[], []>;";

/// The people of a role, which an input of the instance names.
const ROLE: &str = r#"
import {type Principal, type UserRole} from "@commonfabric/pattern-language";
"#;
const TEAM: &str = "team: Principal[];";

const ANA: u8 = 1;
const OUTSIDER: u8 = 9;

/// A list and a counter that the two people in `readers` may read. `more` is
/// a further field, which no handler here uses, after what it needs outside of
/// the state.
fn shared(readers: &str, (outside, more): (&str, &str)) -> String {
    format!(
        r#"
import {{handler, pattern, UI, type AnyOf, type AuthoredByCurrentUser, type Confidential,
    type CurrentPrincipal, type Default, type PatternState,
    type WriteAuthorizedBy}} from "@commonfabric/pattern-language";
type Person<P> = {{type: "https://commonfabric.org/cfc/atom/User"; subject: P}};
type Readers = readonly [{readers}];
{outside}
type State = {{
    shared: Confidential<Default<{{url: string}}[], []>, Readers>;
    count: Confidential<Default<number, 0>, Readers>;
    {more}
}};
const push = handler<void, State>((_, s) => {{ s.shared.push({{url: "pushed"}}); }});
const count = handler<void, State>((_, s) => {{ s.count = 1; }});
const readAndPush = handler<void, State>((_, s) => {{
    if (s.count < 5) s.shared.push({{url: "after a read"}});
}});
const readAndCount = handler<void, State>((_, s) => {{ s.count = s.shared.length + 1; }});
export const Page = pattern((s: PatternState<State>) => ({{
    push: push(s), count: count(s), readAndPush: readAndPush(s), readAndCount: readAndCount(s),
    [UI]: <p>{{s.shared.map(item => item.url).join(", ")}}</p>
}}));
"#
    )
}

fn pair(first: &str, second: u8) -> String {
    let second = did(&id(second));
    format!("AnyOf<readonly [Person<{first}>, Person<\"{second}\">]>")
}

/// A space where every person of the tests can write.
async fn space_for_all(server: &Server) -> (Socket, Space) {
    let (mut ana, space) = setup(server).await;
    admit_all(&mut ana, space).await;
    (ana, space)
}

async fn admit_all(ana: &mut Socket, space: Space) {
    for member in 2..=OUTSIDER {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(ana, space, 10 + member, grant).await;
    }
}

/// The label of a pair is new to the space in each case, because the second
/// person of each pair is another one.
#[tokio::test]
async fn one_of_two_named_readers_writes_before_anyone_opens_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = space_for_all(&server).await;
    let named = format!("\"{}\"", did(&id(ANA)));
    let cases = [
        ("one reader", format!("Person<{named}>"), ("", "")),
        ("two readers", pair(&named, 2), ("", "")),
        (
            "two readers, authored field",
            pair(&named, 3),
            ("", AUTHORED),
        ),
        ("two readers, signed field", pair(&named, 4), (SIGN, SIGNED)),
        (
            "current person and another",
            pair("CurrentPrincipal", 5),
            ("", ""),
        ),
        (
            "current person and a role",
            r#"AnyOf<readonly [Person<CurrentPrincipal>, UserRole<"team">]>"#.into(),
            (ROLE, TEAM),
        ),
    ];
    let mut refusals = Vec::new();
    for (index, (name, readers, more)) in cases.iter().enumerate() {
        let nonce = 30 + 10 * index as u8;
        let lock = pattern(&mut ana, space, &shared(readers, *more), nonce).await;
        // The second person of the case is the one who has the role.
        let team = Value::Array(vec![Some(text(&did(&id(1 + index as u8))))]);
        let inputs = [("team", team)];
        let inputs = &inputs[..usize::from(more.1 == TEAM)];
        let app = instance(&mut ana, space, &lock, nonce + 1, inputs).await;
        for (n, verb) in ["readAndCount", "readAndPush", "push", "count"]
            .iter()
            .enumerate()
        {
            let event = unit_event(&mut ana, app, verb, nonce + 2 + n as u8).await;
            let reply = invoke(&mut ana, event).await;
            if let Some(class) = refused(&reply.outcomes[0].kind) {
                refusals.push((name, verb, class));
            }
        }
        // Whoever is not one of the readers gets nothing of the list.
        let view = lock.views.active["entry#Page.[UI]"];
        let reply = open(&server, OUTSIDER, app, &lock).await;
        assert!(
            matches!(
                reply,
                ServerMessage::First(_)
                    | ServerMessage::Refusal(RefusalMessage {
                        reason: Refusal::Refused,
                        ..
                    })
            ),
            "{name} {reply:?}"
        );
        let reply = reply.encode().unwrap();
        assert!(
            !holds(&reply, "pushed") && !holds(&reply, "after a read"),
            "{name}"
        );
        if index > 0 && refusals.is_empty() {
            let mut second = server.connect(1 + index as u8).await;
            let shown = rows(&mut second, app, view, None).await;
            assert!(
                holds(&shown, "pushed") && holds(&shown, "after a read"),
                "{name}"
            );
        }
    }
    assert!(refusals.is_empty(), "{refusals:?}");
    server.stop().await;
}

/// The other person of the pair and somebody who is not in it call first. Who is
/// not in it does not learn why the call failed, because the reason shows
/// something about the private count.
#[tokio::test]
async fn each_person_is_judged_by_the_label_and_not_by_an_opened_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = space_for_all(&server).await;
    let source = shared(&pair(&format!("\"{}\"", did(&id(ANA))), 2), ("", AUTHORED));
    let lock = pattern(&mut ana, space, &source, 30).await;
    let app = instance(&mut ana, space, &lock, 31, &[]).await;

    let mut outsider = server.connect(OUTSIDER).await;
    let event = unit_event(&mut outsider, app, "readAndPush", 32).await;
    let reply = invoke(&mut outsider, event).await;
    let Outcome::Receipt(receipt) = &reply.outcomes[0].kind else {
        panic!("{reply:?}")
    };
    assert_eq!(receipt.disposition, Disposition::Undisclosed);

    let mut second = server.connect(2).await;
    invoke_unit(&mut second, app, "readAndPush", 33).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let shown = rows(&mut ana, app, view, None).await;
    assert!(holds(&shown, "after a read") && !holds(&shown, "after a read, "));
    server.stop().await;
}

#[tokio::test]
async fn a_first_call_on_a_branch_needs_no_opened_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = space_for_all(&server).await;
    let source = shared(&pair("CurrentPrincipal", 2), ("", ""));
    let lock = pattern(&mut ana, space, &source, 30).await;
    let app = instance(&mut ana, space, &lock, 31, &[]).await;
    let branch = fork_now(&mut ana, space, 32).await;
    let event = unit_event(&mut ana, app, "readAndPush", 33).await;
    let event = ClientMessage::Event(event).encode_scoped(Some(branch));
    let reply = exchange(&mut ana, event.unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(refused(&reply.outcomes[0].kind), None, "{reply:?}");
    let view = lock.views.active["entry#Page.[UI]"];
    let shown = rows(&mut ana, app, view, Some(branch)).await;
    assert!(holds(&shown, "after a read"));
    let shown = rows(&mut ana, app, view, None).await;
    assert!(!holds(&shown, "after a read"));
    server.stop().await;
}

/// A pattern with a public name, and a field that the acting person and one other
/// may read.
fn board() -> String {
    let readers = pair("CurrentPrincipal", 2);
    format!(
        r#"
import {{pattern, UI, type AnyOf, type Confidential, type CurrentPrincipal, type Default,
    type PatternState}} from "@commonfabric/pattern-language";
type Person<P> = {{type: "https://commonfabric.org/cfc/atom/User"; subject: P}};
type State = {{
    secret: Confidential<Default<string, "hidden">, readonly [{readers}]>;
    name: string;
}};
export const Page = pattern((s: PatternState<State>) => ({{
    name: s.name, secret: s.secret, [UI]: <p>{{s.name}}</p>
}}));
"#
    )
}

/// Passes on the outputs of another instance.
const PASSING: &str = r#"
import {pattern, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({board}: PatternState<{board: InstanceRef<{name: string}>}>) => ({
    ...board
}));
"#;

/// What a page shows of another instance does not depend on who opened that
/// instance before.
#[tokio::test]
async fn a_page_shows_an_instance_that_nobody_opened() {
    const PAGE: &str = r#"
import {pattern, UI, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type State = {board: InstanceRef<{name: string}>};
export const Page = pattern((s: PatternState<State>) => ({[UI]: <div>SHOWN</div>}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = space_for_all(&server).await;
    let board = board();
    let board_lock = pattern(&mut ana, space, &board, 30).await;
    let name = [("name", text("Board"))];
    let board = instance(&mut ana, space, &board_lock, 31, &name).await;
    let lock = pattern(&mut ana, space, PASSING, 52).await;
    let input = [("board", Value::Ref(board.1))];
    let passing = instance(&mut ana, space, &lock, 53, &input).await;
    // The page shows a value of the board, or draws the board's own view. The
    // value can come through an instance that passes it on.
    for (nonce, shown, board) in [
        (32, "{s.board.name}", board),
        (42, "{s.board}", board),
        (62, "{s.board.name}", passing),
    ] {
        let drawing = PAGE.replace("SHOWN", shown);
        let lock = pattern(&mut ana, space, &drawing, nonce).await;
        let input = [("board", Value::Ref(board.1))];
        let app = instance(&mut ana, space, &lock, nonce + 1, &input).await;
        for who in [ANA, 2, OUTSIDER] {
            let ServerMessage::First(first) = open(&server, who, app, &lock).await else {
                panic!("{who} {shown}")
            };
            let first = if shown == "{s.board}" {
                assert_eq!(socket::part_rows(&first), [board.1]);
                assert!(!holds(&first.rows, "hidden"));
                let ServerMessage::First(board) = open(&server, who, board, &board_lock).await
                else {
                    panic!("Missing board for {who}")
                };
                board
            } else {
                first
            };
            let mounts = first.dictionaries.identifiers;
            let found = [first.rows, first.support_rows, mounts].concat();
            assert!(holds(&found, "Board"), "{who} {shown}");
            assert!(!holds(&found, "hidden"), "{who} {shown}");
        }
    }
    server.stop().await;
}

/// A wish for a value of the space's root gives it to a page and to a handler of
/// somebody who has never opened the root.
#[tokio::test]
async fn a_wish_reads_a_root_that_the_person_never_opened() {
    const WISHING: &str = r#"
import {handler, pattern, UI, type Default, type PatternState, type Wish}
    from "@commonfabric/pattern-language";
type State = {name?: Wish<string, "space", "name">; seen: Default<string, "nothing">};
const look = handler<void, State>((_, s) => { s.seen = s.name ?? "no name"; });
export const Page = pattern((s: PatternState<State>) => ({
    look: look(s), seen: s.seen, [UI]: <p>{s.name ?? "no name"}</p>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut ana = server.connect(ANA).await;
    let space = space_for_root(&mut ana).await;
    admit_all(&mut ana, space).await;
    let lock = save_as(&mut ana, space, &board(), 30, true).await;
    let name = [("name", text("Board"))];
    let root = instance(&mut ana, space, &lock, 31, &name).await;
    designate(&mut ana, root).await;
    let lock = pattern(&mut ana, space, WISHING, 34).await;
    let app = instance(&mut ana, space, &lock, 35, &[]).await;
    // This person has opened no page, which would add the labels.
    let mut caller = server.connect(3).await;
    invoke_unit(&mut caller, app, "look", 36).await;
    let seen = lock.views.active["entry#Page.seen"];
    assert!(holds(&rows(&mut caller, app, seen, None).await, "Board"));
    let ServerMessage::First(first) = open(&server, OUTSIDER, app, &lock).await else {
        panic!()
    };
    assert!(holds(&[first.rows, first.support_rows].concat(), "Board"));
    server.stop().await;
}

/// The same person can read both fields. Only one of them lives in Cabin.
#[tokio::test]
async fn a_named_reader_keeps_a_copy_at_home_after_leaving_the_space() {
    use super::instance_bindings::address;

    let note = r#"
import {handler, pattern, UI, type Confidential, type Default, type PatternState, type Verb, type JSX}
    from "@commonfabric/pattern-language";
type Dan = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"DAN"}];
type State = {note:Confidential<Default<string,"">,Dan>};
const write = handler<{},State>((_,s)=>{s.note="private note";});
type Outputs = {write:Verb<{}>; note:Confidential<string,Dan>; [UI]:JSX.Element};
export const Page = pattern((s:PatternState<State>):Outputs=>({
    write:write(s), note:s.note, [UI]:<p>{s.note}</p>
}));
"#
    .replace("DAN", &did(&id(1)));
    let home = r#"
import {handler, pattern, UI, type Confidential, type Default, type InstanceRef, type PatternState, type Verb, type JSX}
    from "@commonfabric/pattern-language";
type Dan = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"DAN"}];
type State = {source:InstanceRef<{note:string}>; saved:Confidential<Default<string,"">,Dan>};
const copy = handler<{},State>((_,s)=>{s.saved=s.source.note;});
type Outputs = {copy:Verb<{}>; saved:Confidential<string,Dan>; [UI]:JSX.Element};
export const Page = pattern((s:PatternState<State>):Outputs=>({
    copy:copy(s), saved:s.saved, [UI]:<p>{s.source.note}</p>
}));
"#
    .replace("DAN", &did(&id(1)));

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut dan, cabin) = setup(&server).await;
    commit(&mut dan, cabin, 1, SpaceVerb::Grant(person(3), Role::Owner)).await;
    let mut ana = server.connect(3).await;
    let lock = pattern(&mut dan, cabin, &note, 2).await;
    let source = instance(&mut dan, cabin, &lock, 3, &[]).await;
    invoke_unit(&mut dan, source, "write", 4).await;
    let page = lock.views.active["entry#Page.[UI]"];
    assert_hidden(&mut ana, source, lock.views.active["entry#Page.note"]).await;
    let space = (id(1), create(&mut dan, &genesis(1, 1, 8)).await);
    let lock = pattern(&mut dan, space, &home, 5).await;
    let link = [("source", address(&server, source))];
    let local = instance(&mut dan, space, &lock, 6, &link).await;
    let linked = lock.views.active["entry#Page.[UI]"];
    let saved = lock.views.active["entry#Page.saved"];
    let (link, _) = observations::agent_credentials();
    let (mut agent, welcome) = server.open(2, vec![link.encode().unwrap()]).await;
    assert!(matches!(welcome, Control::Welcome { .. }));
    let secret = text("private note");
    for tab in [&mut dan, &mut agent] {
        assert_value(&rows(tab, source, page, None).await, secret.clone());
    }
    assert_value(&rows(&mut dan, local, linked, None).await, secret.clone());
    invoke_unit(&mut dan, local, "copy", 7).await;
    commit(&mut dan, cabin, 8, SpaceVerb::Leave).await;
    // First replies on fresh sessions have the same sequence number.
    let missing = (id(42), source.1);
    for (signer, chain) in [(1, vec![]), (2, vec![link.encode().unwrap()])] {
        let (mut present, _) = server.open(signer, chain.clone()).await;
        let (mut absent, _) = server.open(signer, chain).await;
        let reply = read_bytes(&mut present, source, page, vec![], None).await;
        assert_eq!(
            reply,
            read_bytes(&mut absent, missing, page, vec![], None).await
        );
        assert_hidden(&mut present, source, page).await;
    }
    assert_value(&rows(&mut dan, local, saved, None).await, secret.clone());
    let closed = read_bytes(&mut server.connect(1).await, local, linked, vec![], None).await;
    assert!(!holds(&closed, "private note"));

    let grant = SpaceVerb::Grant(person(1), Role::Reader);
    let request = signed(&mut ana, cabin, 9, grant, 3).await;
    assert!(matches!(
        invoke(&mut ana, request).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    assert_value(&rows(&mut dan, source, page, None).await, secret);

    // Keep the reference and every identifier on the page identical.
    commit(&mut dan, cabin, 10, SpaceVerb::Leave).await;
    let request = signed(&mut ana, cabin, 11, SpaceVerb::Delete(cabin.0), 3).await;
    assert!(matches!(
        invoke(&mut ana, request).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    assert_eq!(
        closed,
        read_bytes(&mut server.connect(1).await, local, linked, vec![], None).await
    );
    server.stop().await;
}
