//! A press gives the run that it starts a command, in a field that declares
//! this, so the run may change something (RUN-15).

use super::{
    press::{Press, SignedPage},
    socket::{receive, signed_session, subscribe},
    stock::{
        Deployment, call, connect, fields, installed, instantiate, make_home, request_queue::*,
        request_view, scoped_for, serve_work, waiting, work_for,
    },
    support::{LIMIT, World, calls, held, says},
};
use commonfabric_core_client::{Address, Client, Entity, Read, TypedEdit, at, parse_lenient};
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_ir::plan::executable_hash;
use commonfabric_core_kernel::{Atom, CommandCapture, IntegrityAtom, Label};
use commonfabric_core_protocol::{
    interaction::{Failure, Reason},
    protocol::ServerMessage,
};
use commonfabric_core_server::{directory::CreationPolicy, protocol::Outcome};
use commonfabric_core_store::{
    binding::Store,
    members::{Role, Subject},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

/// The fields that the press writes declare that it gives a command. The rule
/// passes the stored text on.
const BAKERY: &str = r#"
import { agent, handler, once, pattern, UI, type CommandByAction, type Default, type PatternState, type PerUser, type TrustedActionWrite } from "@commonfabric/pattern-language";
type Placed<T> = CommandByAction<T, typeof place, "Order", "Bakery">;
type Kept<T> = TrustedActionWrite<T, typeof place, "Order", "Bakery">;
interface State {
  draft: Default<string, "Order rye">;
  order: Placed<Default<string, "">>;
  orders: Placed<Default<{ text: string; urgent: boolean }[], []>>;
  copied: Default<string, "">;
  baked: Default<string, "">;
  runs: Default<number, 0>;
}
const place = handler<void, State>((_, s) => { s.order = "Order bread"; });
const bake = handler<{ text: string }, State>(({ text }, s) => { s.baked = s.baked + text; });
const again = handler<{}, State>((_, s) => { s.runs = s.runs + 1; });
const copy = handler<{ text: string }, State>(({ text }, s) => { s.copied = text; });
export const Work = pattern((s: PatternState<State>) => {
  const command = s.order;
  const run = agent<{ answer: string }>(
    command === "" ? undefined : { prompt: ["Help the person.", command], key: s.runs, ceiling: [] },
  );
  return {
    bake: bake(s), again: again(s), baked: s.baked, run,
    [UI]: <main data-ui-pattern="Bakery" data-ui-event-integrity="Bakery">
      <button data-ui-action="Order" onClick={place(s)}>Order bread</button>
    </main>,
  };
});
"#;

/// How a run learns where a text comes from that is a command.
const GIVEN: &str = r#"the control \"Order\" of \"Bakery\""#;

/// Changes parts of the bakery that must each occur once.
fn bakery(changes: &[(&str, &str)]) -> String {
    changes
        .iter()
        .fold(BAKERY.to_owned(), |source, (from, to)| {
            assert_eq!(source.matches(from).count(), 1, "{from}");
            source.replace(from, to)
        })
}

/// Who presses what, and what the test does afterwards.
struct Case {
    source: String,
    /// The seed of the key of the person who presses. The run is for key 1.
    signer: u8,
    /// The seed of the key of somebody who writes the draft before the press.
    author: Option<u8>,
    shown: &'static [&'static str],
    typed: Option<&'static str>,
    /// Send mail through the kit endpoint instead of changing a row.
    mail: bool,
    /// Whether the same stored text starts a second run.
    again: bool,
    /// Whether the person presses the control a second time.
    twice: bool,
    /// Whether the pattern has a second run with the name `other`.
    other: bool,
    /// Whether the two runs take their turns side by side.
    together: bool,
    /// Whether the server stops and starts between the press and the run.
    restarted: bool,
    /// Whether only the two people who can write can read the space. The
    /// harness then reads for the person.
    private: bool,
}

impl Case {
    fn new(changes: &[(&str, &str)]) -> Self {
        Self {
            source: bakery(changes),
            signer: 1,
            author: None,
            shown: &[],
            typed: None,
            mail: false,
            again: false,
            twice: false,
            other: false,
            together: false,
            restarted: false,
            private: false,
        }
    }
}

/// What a case led to. The model of each run asks to bake one rye.
#[derive(Debug)]
struct Ran {
    /// The text of the prompt that comes from the pattern's state.
    text: String,
    command: Option<CommandCapture>,
    baked: String,
    sent: usize,
    /// The bodies of the requests to the model.
    asked: Vec<String>,
}

impl Ran {
    /// Checks that the run took the text as something other than a command,
    /// and so could change nothing.
    fn assert_no_command(&self) {
        assert_eq!(self.baked, "", "{self:?}");
        assert!(
            self.asked[1].contains("this turn holds no direct command"),
            "{self:?}"
        );
    }
}

#[tokio::test]
async fn a_press_on_a_button_with_fixed_words_lets_the_run_change_a_row() {
    let ran = run(Case::new(&[])).await;
    assert_eq!(ran.text, "Order bread");
    let command = ran.command.as_ref().unwrap();
    assert_eq!(command.subject, key(1).did().as_str());
    assert_eq!(ran.baked, "rye", "{ran:?}");
    assert!(ran.asked[0].contains(GIVEN), "{ran:?}");
}

/// The label of the space's readers does not take the command from the text.
#[tokio::test]
async fn a_press_in_a_private_space_lets_the_run_change_a_row() {
    let ran = run(Case {
        private: true,
        ..Case::new(&[])
    })
    .await;
    let command = ran.command.as_ref().unwrap();
    assert_eq!(command.subject, key(1).did().as_str());
    assert!(ran.asked[0].contains(GIVEN), "{ran:?}");
    assert_eq!(ran.baked, "rye", "{ran:?}");
}

/// The engine supplies a default that happens to match the button. The handler
/// writes only the urgency of the order.
#[tokio::test]
async fn an_omitted_field_carries_no_command() {
    for (push, written) in [
        ("s.orders.push({ urgent: true });", false),
        ("s.orders.push({ text: undefined, urgent: true });", false),
        (
            r#"s.orders.push({ text: s.order === "" ? undefined : s.order, urgent: true });"#,
            false,
        ),
        (
            r#"const item = { text: s.order === "" ? undefined : s.order, urgent: true }; s.orders.push(item);"#,
            false,
        ),
        (
            r#"s.orders.push({ text: s.order === "" ? "Order bread" : undefined, urgent: true });"#,
            true,
        ),
    ] {
        let ran = run(Case::new(&[
            (
                "{ text: string; urgent: boolean }",
                r#"{ text: Default<string, "Order bread">; urgent: boolean }"#,
            ),
            (r#"s.order = "Order bread";"#, push),
            (
                "const command = s.order;",
                r#"const last = s.orders.at(0);
        const command = last === undefined ? "" : last.text;"#,
            ),
        ]))
        .await;
        assert_eq!(ran.text, "Order bread", "{push}");
        assert_eq!(ran.command.is_some(), written, "{push}");
        if written {
            assert_eq!(ran.baked, "rye", "{ran:?}");
        } else {
            ran.assert_no_command();
        }
    }
}

/// Another person wrote the text that the control shows. The press makes it the
/// command of the person who pressed. It goes through a list and a condition.
#[tokio::test]
async fn a_disclosed_text_of_another_person_is_a_command() {
    let ran = run(Case {
        author: Some(4),
        shown: &["Order two loaves"],
        ..Case::new(&[
            (
                "const bake =",
                "const write = handler<{ text: string }, State>(({ text }, s) => { s.draft = text; });\nconst bake =",
            ),
            ("return {", "return {\n    write: write(s),"),
            (
                r#"s.order = "Order bread";"#,
                "s.orders.push({ text: s.draft, urgent: true });",
            ),
            (
                "const command = s.order;",
                r#"const last = s.orders.at(0);
                   const command = last === undefined ? "" : last.urgent ? last.text : "";"#,
            ),
            (
                r#"onClick={place(s)}>Order bread<"#,
                "discloses={[s.draft]} onClick={place(s)}>{s.draft}<",
            ),
        ])
    })
    .await;
    assert_eq!(ran.text, "Order two loaves");
    assert_eq!(ran.baked, "rye", "{ran:?}");
}

/// The words of a button are a command only together with the value that they
/// stand beside, as the person saw them.
#[tokio::test]
async fn a_button_with_a_disclosed_value_gives_all_of_its_text() {
    for (stored, commanded) in [("`No ${s.draft}, please`", true), (r#""please""#, false)] {
        let stored = format!("s.order = {stored};");
        let ran = run(Case {
            shown: &["Order rye"],
            ..Case::new(&[
                (r#"s.order = "Order bread";"#, &stored),
                (
                    r#"onClick={place(s)}>Order bread<"#,
                    "discloses={[s.draft]} onClick={place(s)}>No {s.draft}, please<",
                ),
            ])
        })
        .await;
        if commanded {
            assert_eq!(ran.text, "No Order rye, please");
            assert_eq!(ran.baked, "rye", "{ran:?}");
        } else {
            assert_eq!(ran.text, "please");
            ran.assert_no_command();
        }
    }
}

#[tokio::test]
async fn a_typed_text_that_a_rule_copies_is_a_command() {
    let ran = run(Case {
        typed: Some("Order two loaves"),
        ..Case::new(&[
            (
                r#"handler<void, State>((_, s) => { s.order = "Order bread"; })"#,
                "handler<{ detail: { value: string } }, State>(({ detail }, s) => { s.order = detail.value; })",
            ),
            (
                "const command = s.order;",
                "const save = copy(s);\n  const kept = once(save, s.order === \"\" ? undefined : { text: s.order });\n  const command = s.copied;",
            ),
            ("bake: bake(s),", "bake: bake(s), save, kept,"),
            (
                r#"<button data-ui-action="Order" onClick={place(s)}>Order bread</button>"#,
                r#"<cf-input data-ui-action="Order" oncf-submit={place(s)} />"#,
            ),
        ])
    })
    .await;
    assert_eq!(ran.text, "Order two loaves");
    assert_eq!(ran.baked, "rye", "{ran:?}");
}

#[tokio::test]
async fn an_edited_text_is_no_command() {
    let ran = run(Case::new(&[(
        r#"["Help the person.", command]"#,
        r#"["Help the person.", command + " and cake"]"#,
    )]))
    .await;
    assert_eq!(ran.text, "Order bread and cake");
    assert_eq!(ran.command, None);
    ran.assert_no_command();
}

/// The press writes the same text into a list whose fields declare a command.
#[tokio::test]
async fn a_field_that_does_not_declare_it_holds_no_command() {
    let ran = run(Case::new(&[
        (
            r#"order: Placed<Default<string, "">>;"#,
            r#"order: Kept<Default<string, "">>;"#,
        ),
        (
            r#"s.order = "Order bread";"#,
            r#"s.order = "Order bread"; s.orders.push({ text: "Order bread", urgent: true });"#,
        ),
    ]))
    .await;
    assert_eq!(ran.text, "Order bread");
    assert_eq!(ran.command, None);
    ran.assert_no_command();
}

#[tokio::test]
async fn ask_sends_mail_once_and_the_same_words_from_a_rule_are_context() {
    let mut case = Case::new(&[]);
    case.source = case
        .source
        .replace("Order bread", "Mail Bob")
        .replace("Order", "Ask");
    case.again = true;
    case.mail = true;
    let ran = run(case).await;
    assert_eq!(ran.text, "Mail Bob");
    assert_eq!(ran.sent, 1, "{ran:?}");
    assert!(ran.asked[1].contains("placed"), "{ran:?}");
    assert!(
        ran.asked[4].contains(r#"\"class\":\"evidence\""#),
        "{ran:?}"
    );
    assert!(ran.asked[4].contains("this turn holds no direct command"));
}

#[tokio::test]
async fn a_typed_command_cannot_send_a_private_note() {
    let ran = run(Case {
        typed: Some("Mail Bob my note"),
        mail: true,
        private: true,
        ..Case::new(&[
            (
                r#"handler<void, State>((_, s) => { s.order = "Order bread"; })"#,
                "handler<{ detail: { value: string } }, State>(({ detail }, s) => { s.order = detail.value; })",
            ),
            (
                r#"<button data-ui-action="Order" onClick={place(s)}>Order bread</button>"#,
                r#"<cf-input data-ui-action="Order" oncf-submit={place(s)} />"#,
            ),
        ])
    }).await;
    assert_eq!(ran.text, "Mail Bob my note");
    assert_eq!(ran.command.unwrap().subject, key(1).did().as_str());
    assert_eq!(ran.sent, 0);
    assert!(
        ran.asked[1].contains(r#"\"class\":\"label\""#),
        "{}",
        ran.asked[1]
    );
    assert!(ran.asked[1].contains("may not be sent there"));
}

/// A run that a later event starts reads the text as background.
#[tokio::test]
async fn a_press_commands_only_the_runs_that_it_starts() {
    let ran = run(Case {
        again: true,
        ..Case::new(&[])
    })
    .await;
    assert_eq!(ran.baked, "rye", "{ran:?}");
    assert!(ran.asked[0].contains(GIVEN), "{ran:?}");
    assert!(!ran.asked[3].contains(GIVEN), "{ran:?}");
    assert!(
        ran.asked[4].contains("this turn holds no direct command"),
        "{ran:?}"
    );
}

#[tokio::test]
async fn a_press_is_still_a_command_after_a_restart() {
    let ran = run(Case {
        restarted: true,
        ..Case::new(&[])
    })
    .await;
    assert_eq!(ran.baked, "rye", "{ran:?}");
}

/// A rule sends 64 events in a second, so the last requests of this press wait.
#[tokio::test]
async fn a_request_that_waits_for_its_rule_keeps_the_command() {
    const ROWS: usize = 65;
    let source = bakery(&[
        (
            r#"s.order = "Order bread";"#,
            r#"for (const _shelf of [1, 2, 3, 4, 5]) {
    for (const _place of [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]) {
      s.orders.push({ text: "Order bread", urgent: true });
    }
  }"#,
        ),
        (
            r#"command === "" ? undefined : { prompt: ["Help the person.", command], key: s.runs, ceiling: [] },
  );"#,
            r#"command === "" ? undefined : { prompt: ["Help the person.", command], key: s.runs, ceiling: [] },
  );
  const answers = s.orders.map((o) => ({
    run: agent<{ answer: string }>({ prompt: ["Help the person.", o.text], ceiling: [] }),
  }));"#,
        ),
        ("return {", "return {\n    answers,"),
    ]);
    // The delegation must last until the last request arrives.
    let wait = 4 * LIMIT;
    let lifetime = LIMIT + wait;
    let bench = Bench::start(&source, false).await;
    let outcome = bench.press(1, &[], None).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let bench = bench.restart().await;
    let worker = scoped_for(
        bench.dir.path(),
        bench.serving.addr,
        2,
        1,
        Some(&[]),
        Scope::ALL,
        lifetime,
    )
    .await;
    let queued = timeout(wait, async {
        // Requests can arrive in any order, including in the first frame.
        let mut seen = BTreeSet::new();
        let mut stream = worker
            .follow_handle(&bench.requests, Read::default())
            .await
            .unwrap();
        while seen.len() < ROWS {
            let delivery = stream.next().await.unwrap();
            for edit in delivery.changes.into_values().flatten() {
                if let TypedEdit::Update(row) = edit {
                    seen.insert(row.id);
                }
            }
        }
        drop(stream);
        worker
            .read_named(&bench.requests, Read::default())
            .await
            .unwrap()
    });
    let queued = queued.await.expect("every request is queued");
    let commands: Vec<_> = prompts(&queued).iter().map(|p| command(&p[1].1)).collect();
    assert_eq!(commands.len(), ROWS);
    assert!(commands.iter().all(|command| *command == commands[0]));
    let command = commands[0].as_ref().expect("the press gives a command");
    assert_eq!(command.subject, key(1).did().as_str());
    drop(worker);
    bench.stop().await;
}

/// The press starts two runs with one text. The first that begins uses it up.
#[tokio::test]
async fn one_press_is_a_command_for_one_run() {
    let ran = run(Case {
        other: true,
        together: true,
        ..Case::new(&[
            (
                "return {",
                r#"const other = agent<{ answer: string }>(
    command === "" ? undefined : { prompt: ["Help the person.", command], key: "other", ceiling: [] },
  );
  return {
    other,"#,
            ),
        ])
    })
    .await;
    assert_eq!(ran.baked, "rye", "{ran:?}");
    let refused = "this turn holds no direct command";
    let refusals = ran.asked[2..4]
        .iter()
        .filter(|asked| asked.contains(refused));
    assert_eq!(refusals.count(), 1, "{ran:?}");
}

/// The press starts a run whose answer starts another. The first run does not
/// get the text, so the press still counts when the second one begins.
#[tokio::test]
async fn a_run_that_an_answer_starts_gets_no_command() {
    let ran = run(Case {
        other: true,
        ..Case::new(&[
            (
                r#"prompt: ["Help the person.", command], key: s.runs"#,
                r#"prompt: ["Help the person.", "Think first."], key: s.runs"#,
            ),
            (
                "return {",
                r#"const other = agent<{ answer: string }>(
    run.result === undefined ? undefined : { prompt: ["Help the person.", command], key: "other", ceiling: [] },
  );
  return {
    other,"#,
            ),
        ])
    })
    .await;
    assert_eq!(ran.text, "Think first.");
    ran.assert_no_command();
    assert!(ran.asked[3].contains("Order bread"), "{ran:?}");
    assert!(!ran.asked[3].contains(GIVEN), "{ran:?}");
    assert!(
        ran.asked[4].contains("this turn holds no direct command"),
        "{ran:?}"
    );
}

#[tokio::test]
async fn a_second_press_with_the_same_words_is_a_new_command() {
    let ran = run(Case {
        twice: true,
        ..Case::new(&[(
            r#"s.order = "Order bread";"#,
            r#"s.order = "Order bread"; s.runs = s.runs + 1;"#,
        )])
    })
    .await;
    assert_eq!(ran.baked, "ryerye", "{ran:?}");
}

/// Each person has a run of their own here. Ben's press starts no run for Ada,
/// whose run begins when she reads its value.
#[tokio::test]
async fn another_persons_press_gives_no_command() {
    let ran = run(Case {
        signer: 4,
        ..Case::new(&[(
            "agent<{ answer: string }>",
            "agent<PerUser<{ answer: string }>>",
        )])
    })
    .await;
    assert_eq!(ran.text, "Order bread");
    assert_eq!(ran.command, None);
    ran.assert_no_command();
}

/// An agent acts with the access of its person, and it cannot press for them.
/// The server gives it no page, so it signs what Ada's own page shows, with the
/// number of the control.
#[tokio::test]
async fn an_agent_cannot_press_a_control_for_its_person() {
    let mut bench = Bench::start(BAKERY, true).await;
    let mut page = bench.open(1).await;
    let now = commonfabric_core_client::now();
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        now - 1000,
        Some(now + 120_000),
    );
    let chain = [link.unwrap().encode().unwrap()];
    let (mut socket, _, session) = signed_session(bench.serving.addr, 2, &chain).await;
    socket.instance = page.socket.instance;
    let view = bench.plan.templates.values().next().unwrap().view.0;
    let space = key(10).did().digest().to_vec();
    let ask = subscribe(space, socket.instance.to_vec(), false, view);
    let ask = Message::Binary(ask.encode().unwrap().into());
    socket.send(ask).await.unwrap();
    let reply = receive(&mut socket).await;
    assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    let mut agent = SignedPage {
        socket,
        session,
        first: page.first.clone(),
        signer: 2,
        space: page.space,
        clock_ms: 0,
    };
    let press = agent.sign(bench.control(&[], None)).encode().unwrap();
    agent
        .socket
        .send(Message::Binary(press.into()))
        .await
        .unwrap();
    let reply = agent.socket.next().await.unwrap().unwrap().into_data();
    let failure = Failure::decode(&reply).unwrap();
    assert_eq!(failure.reason, Reason::StaleRender);
    let requests = bench.owner.read_named(&bench.requests, Read::default());
    assert!(prompts(&requests.await.unwrap()).is_empty());

    // The same press from the page of the person starts the run.
    let pressed = page.press(bench.control(&[], None)).await;
    assert!(matches!(pressed, Outcome::Committed { .. }), "{pressed:?}");
    let run = bench.view("run");
    let pending = bench.owner.read(&run, Read::default()).await.unwrap();
    assert_eq!(fields(&pending)["1"], true, "{pending}");
    drop((agent, page));
    bench.stop().await;
}

/// Ada approves a wish in one pattern, which starts no run.
const WISHES: &str = r#"
import { handler, pattern, UI, type CommandByAction, type Default, type PatternState } from "@commonfabric/pattern-language";
interface State {
  wish: CommandByAction<Default<string, "">, typeof approve, "Approve", "Wishes">;
}
const approve = handler<void, State>((_, s) => { s.wish = "Order bread for Saturday"; });
export const Wishes = pattern((s: PatternState<State>) => ({
  wish: s.wish,
  [UI]: <main data-ui-pattern="Wishes" data-ui-event-integrity="Wishes">
    <button data-ui-action="Approve" onClick={approve(s)}>Order bread for Saturday</button>
  </main>,
}));
"#;

/// Another pattern works on the wish and adds words of its own.
const SHOP: &str = r#"
import { agent, handler, pattern, type Default, type InstanceRef, type PatternState } from "@commonfabric/pattern-language";
type Wishes = InstanceRef<{ wish: string }>;
interface State {
  wishes?: Wishes;
  baked: Default<string, "">;
  runs: Default<number, 0>;
}
const connect = handler<{ wishes: Wishes }, State>(({ wishes }, s) => { s.wishes = wishes; });
const bake = handler<{ text: string }, State>(({ text }, s) => { s.baked = s.baked + text; });
const again = handler<{}, State>((_, s) => { s.runs = s.runs + 1; });
export const Shop = pattern((s: PatternState<State>) => {
  const { wishes } = s;
  const run = agent<{ answer: string }>(
    wishes !== undefined && wishes.wish !== ""
      ? { prompt: ["Should everybody read this?", wishes.wish], key: s.runs, ceiling: [] }
      : undefined,
  );
  return { connect: connect(s), bake: bake(s), again: again(s), baked: s.baked, run };
});
"#;

/// A later event of the shop evaluates its rule, so the press did not begin
/// the chain.
#[tokio::test]
async fn a_text_from_another_instance_is_no_command_after_a_later_event() {
    take_a_wish_from(10, false).await;
}

#[tokio::test]
async fn a_text_from_another_space_is_no_command_after_a_later_event() {
    take_a_wish_from(11, false).await;
}

#[tokio::test]
#[ignore = "a commit runs no rule of another instance that reads the changed one"]
async fn a_press_alone_gives_the_run_of_another_instance_a_command() {
    take_a_wish_from(10, true).await;
}

#[tokio::test]
async fn a_press_alone_gives_the_run_in_another_space_a_command() {
    take_a_wish_from(11, true).await;
}

/// The wishes are the root of the space `n`, and the shop is an instance in
/// the space 10. If the shop is `connected` before the press, no event of the
/// shop follows the press, so the press itself has to start the run.
async fn take_a_wish_from(n: u8, connected: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("public")).unwrap();
    let (wishes, wishes_lineage) = install_pattern(root, n, "Wishes", WISHES);
    let (_, shop_lineage) = install_pattern(root, 10, "Shop", SHOP);
    everyone_reads(root, 10);
    if n != 10 {
        everyone_reads(root, n);
    }
    home(root);
    let serving = serve_work(root, CreationPolicy::default()).await;
    let mut owner = connect(root, serving.addr, 1, 1, &[]).await;
    make_home(&mut owner).await;

    let base = request_view(serving.addr, "requests");
    let space = Address::new(
        base.authority().clone(),
        Some(key(n).did().to_string()),
        Some(Entity::Root),
        vec![],
    )
    .unwrap();
    instantiate(&mut owner, &space, &wishes_lineage, json!({}), 29).await;
    let create = at(&base, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
    let arguments = json!({"lineage": shop_lineage, "bindings": {}, "root": false});
    let created = call(&mut owner, create, arguments, 30).await;
    let app = parse_lenient(created["instance"].as_str().unwrap(), None).unwrap();
    let member = |name: &str| at(&app, app.entity().unwrap().clone(), vec![name.into()]).unwrap();
    let arguments = json!({"wishes": space.to_string()});
    if connected {
        let reply = call(&mut owner, member("connect"), arguments.clone(), 31).await;
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let template = wishes.templates.values().next().unwrap();
    let hash = executable_hash(&wishes).unwrap().0;
    let mut page = SignedPage::open(serving.addr, n, hash, template.view.0, 1).await;
    let press = Press {
        plan: &wishes,
        hash,
        template,
        node: 0,
        shown: &[],
        typed: None,
        sends: None,
        sequence: 1,
    };
    let outcome = page.press(press).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    if !connected {
        // This event of the shop evaluates its rule, which reads the wish.
        let reply = call(&mut owner, member("connect"), arguments, 31).await;
        assert_eq!(reply["status"], "committed", "{reply}");
    }

    let steps = [
        calls("bake", json!({"text": "rye"})),
        calls("submit_result", json!({"result": {"answer": "done"}})),
        says("finished"),
    ];
    let steps = std::iter::repeat_n(steps, 2).flatten().collect();
    let mut world = World::new(steps, json!({"ceiling": Label::default()}));
    let home = owner.home_address().unwrap();
    work_for(&mut world, 1, &home, &app, &["bake"], &["main"]);
    let mut command_line = world.command("serve");
    command_line.arg("--requests");
    let harness = world.serve_command(command_line);

    finish(&mut owner, &member("run"), &world, 3).await;
    let shown = owner.read(&member("baked"), Read::default()).await.unwrap();
    let baked = if connected { "rye" } else { "" };
    assert_eq!(shown_text(&shown), baked);

    let second = call(&mut owner, member("again"), json!({}), 32).await;
    assert_eq!(second["status"], "committed", "{second}");
    finish(&mut owner, &member("run"), &world, 6).await;
    let shown = owner.read(&member("baked"), Read::default()).await.unwrap();
    assert_eq!(shown_text(&shown), baked, "a later run may change nothing");

    let asked: Vec<_> = world
        .gateway
        .recorded()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect();
    let given = r#"the control \"Approve\" of \"Wishes\""#;
    let refused = "this turn holds no direct command";
    for (run, commanded) in [(0, connected), (3, false)] {
        let [prompt, answer] = [&asked[run], &asked[run + 1]];
        assert_eq!(prompt.contains(given), commanded, "{prompt}");
        assert_eq!(answer.contains(refused), !commanded, "{answer}");
    }
    drop((harness, page, owner));
    serving.stop.send(()).unwrap();
    serving.task.await.unwrap().unwrap();
}

/// Waits until the model has been asked `count` times and no run is pending.
async fn finish(owner: &mut Client, run: &Address, world: &World, count: usize) {
    let mut last = Json::Null;
    let ended = timeout(LIMIT, async {
        loop {
            last = owner.read(run, Read::default()).await.unwrap();
            if world.gateway.recorded().len() >= count && fields(&last)["1"] == false {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });
    let ended = ended.await.is_ok();
    let asked = world.gateway.recorded().len();
    assert!(ended, "asked {asked} of {count} times: {last}");
}

/// Lets everybody read the space `n`, which no server has open.
fn everyone_reads(root: &std::path::Path, n: u8) {
    let mut store = Store::open(installed::path(root, n)).unwrap();
    store
        .set_member(Subject::Everyone, Some(Role::Reader))
        .unwrap();
    store.park().unwrap();
}

/// A bakery that two people can write to, and its owner's Home.
struct Bench {
    dir: tempfile::TempDir,
    plan: commonfabric_core_ir::plan::ExecutablePlan,
    serving: Deployment,
    owner: Client,
    requests: Address,
}

impl Bench {
    /// Everybody can read the space unless it is `private`, so a harness that
    /// reads only public values finds the requests.
    async fn start(source: &str, private: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("public")).unwrap();
        let (plan, lineage) = install_work(root, source);
        installed::writer(root, 10, 4);
        if !private {
            everyone_reads(root, 10);
        }
        home(root);
        let serving = serve_work(root, CreationPolicy::default()).await;
        let mut owner = connect(root, serving.addr, 1, 1, &[]).await;
        let requests = request_view(serving.addr, "requests");
        make_home(&mut owner).await;
        instantiate(&mut owner, &requests, &lineage, json!({}), 29).await;
        Self {
            dir,
            plan,
            serving,
            owner,
            requests,
        }
    }

    /// Stops the server and serves the same files again.
    async fn restart(self) -> Self {
        drop(self.owner);
        self.serving.stop.send(()).unwrap();
        self.serving.task.await.unwrap().unwrap();
        let root = self.dir.path();
        let policy = CreationPolicy::default();
        let serving = serve_work(root, policy).await;
        let owner = connect(root, serving.addr, 1, 1, &[]).await;
        let requests = request_view(serving.addr, "requests");
        Self {
            serving,
            owner,
            requests,
            ..self
        }
    }

    fn view(&self, name: &str) -> Address {
        at(&self.requests, Entity::Root, vec![name.into()]).unwrap()
    }

    async fn open(&self, signer: u8) -> SignedPage {
        // Each of these patterns has one template.
        let template = self.plan.templates.values().next().unwrap();
        let hash = executable_hash(&self.plan).unwrap().0;
        SignedPage::open(self.serving.addr, 10, hash, template.view.0, signer).await
    }

    /// Presses the one reviewed control of the page as `signer`.
    async fn press(&self, signer: u8, shown: &[&str], typed: Option<&str>) -> Outcome {
        let mut page = self.open(signer).await;
        page.press(self.control(shown, typed)).await
    }

    /// The first press on the one reviewed control.
    fn control<'a>(&'a self, shown: &'a [&'a str], typed: Option<&'a str>) -> Press<'a> {
        Press {
            plan: &self.plan,
            hash: executable_hash(&self.plan).unwrap().0,
            template: self.plan.templates.values().next().unwrap(),
            node: 0,
            shown,
            typed,
            sends: typed,
            sequence: 1,
        }
    }

    /// Waits until this run of the owner has ended.
    async fn settled(&mut self, name: &str) {
        let run = self.view(name);
        timeout(LIMIT, async {
            loop {
                let state = self.owner.read(&run, Read::default()).await.unwrap();
                if fields(&state)["1"] == false {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the run ends");
    }

    async fn stop(self) {
        drop(self.owner);
        self.serving.stop.send(()).unwrap();
        self.serving.task.await.unwrap().unwrap();
    }
}

async fn run(case: Case) -> Ran {
    let mut bench = Bench::start(&case.source, case.private).await;
    if let Some(author) = case.author {
        let mut writer = connect(bench.dir.path(), bench.serving.addr, author, author, &[]).await;
        let draft = json!({"text": case.shown[0]});
        let reply = call(&mut writer, bench.view("write"), draft, 40).await;
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let outcome = bench.press(case.signer, case.shown, case.typed).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");

    if case.restarted {
        bench = bench.restart().await;
    }
    let run = bench.view("run");
    let pending = bench.owner.read(&run, Read::default()).await.unwrap();
    assert_eq!(fields(&pending)["1"], true, "{pending}");
    // What the harness may read, as people and as a label.
    let readers: &[u8] = if case.private { &[1] } else { &[] };
    let ceiling = Label {
        confidentiality: readers
            .iter()
            .map(|&n| vec![Atom::User(key(n).did().to_string())])
            .collect(),
        ..Label::default()
    };
    let worker = connect(bench.dir.path(), bench.serving.addr, 2, 1, readers).await;
    waiting(&worker, &bench.requests).await;
    let queued = worker
        .read_named(&bench.requests, Read::default())
        .await
        .unwrap();
    let (text, label) = prompts(&queued)[0][1].clone();
    let command = command(&label);

    let action = if case.mail {
        calls(
            "send_mail",
            json!({"to": "bob@example.test", "text": "My note"}),
        )
    } else {
        calls("bake", json!({"text": "rye"}))
    };
    let steps = [
        action,
        calls("submit_result", json!({"result": {"answer": "done"}})),
        says("finished"),
    ];
    let runs = 1 + [case.again, case.twice, case.other]
        .map(usize::from)
        .iter()
        .sum::<usize>();
    let mut steps: Vec<_> = std::iter::repeat_n(steps, runs).flatten().collect();
    if case.together {
        // Each run gets a call of `bake`, and then each submits its result.
        steps = [0, 3, 1, 4, 2, 5].map(|n| steps[n].clone()).into();
        steps[..4]
            .iter_mut()
            .for_each(|step| *step = held(step.take()));
    }
    let mut world = if case.mail {
        let mut script = serde_json::to_value(super::support::bakery()).unwrap();
        script["tools"][1]["name"] = json!("send_mail");
        script["calls"][1]["tool"] = json!("send_mail");
        let mut world = World::with_endpoint(steps, serde_json::from_value(script).unwrap(), 0);
        world.profile.ceiling = harness_records::Label(ceiling);
        let endpoint = &mut world.profile.providers[0];
        endpoint.tools = vec![harness_records::ToolName::new("send_mail").unwrap()];
        let harness_records::ProviderSource::ToolEndpoint(service) = &mut endpoint.source else {
            unreachable!()
        };
        service.recipient = harness_records::Recipient::Everyone;
        world
    } else {
        World::new(steps, json!({"ceiling": ceiling}))
    };
    let endpoint = std::mem::take(&mut world.profile.providers);
    let instance = bench.open(1).await.socket.instance;
    let app = at(&bench.requests, Entity::Row(instance), vec![]).unwrap();
    let base = bench.owner.home_address().unwrap();
    work_for(&mut world, 1, &base, &app, &["bake"], &["main"]);
    world.profile.providers.extend(endpoint);
    world.write_profiles();
    let mut command_line = world.command("serve");
    command_line.arg("--requests");
    let serving = world.serve_command(command_line);
    for step in if case.together { vec![0, 2] } else { vec![] } {
        let asked = async {
            while world.gateway.recorded().len() < step + 2 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        timeout(LIMIT, asked).await.expect("both runs ask");
        world.gateway.release(step);
        world.gateway.release(step + 1);
    }
    bench.settled("run").await;
    if case.other {
        let other = bench.view("other");
        finish(&mut bench.owner, &other, &world, 6).await;
    }
    if case.again {
        let again = bench.view("again");
        let reply = call(&mut bench.owner, again, json!({}), 60).await;
        assert_eq!(reply["status"], "committed", "{reply}");
        bench.settled("run").await;
    }
    if case.twice {
        let outcome = bench.press(case.signer, case.shown, case.typed).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        bench.settled("run").await;
    }
    let view = bench.view("baked");
    let baked = bench.owner.read(&view, Read::default()).await.unwrap();
    let ran = Ran {
        text,
        command,
        baked: shown_text(&baked),
        sent: world
            .endpoint
            .as_ref()
            .map_or(0, |endpoint| endpoint.effects("send_mail")),
        asked: world
            .gateway
            .recorded()
            .iter()
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .collect(),
    };
    drop((serving, worker));
    bench.stop().await;
    ran
}

/// The parts of the prompt of each queued request.
fn prompts(queued: &Json) -> Vec<Vec<(String, Label)>> {
    let edits = queued["edits"].as_array().unwrap();
    let rows = edits.iter().filter_map(|edit| edit["fields"].as_object());
    let prompts = rows.map(|row| &row["promptParts"]);
    let parse = |parts: &Json| serde_json::from_str(parts.as_str().unwrap()).unwrap();
    prompts.map(parse).collect()
}

/// The command that a text with this label holds.
fn command(label: &Label) -> Option<CommandCapture> {
    label.integrity.iter().find_map(|atom| match atom {
        IntegrityAtom::PromptSlotBound(capture) => Some(capture.as_ref().clone()),
        _ => None,
    })
}

/// The text that a view of one text shows.
fn shown_text(delivery: &Json) -> String {
    let edits = delivery["edits"].as_array().unwrap();
    let fields = edits.iter().find_map(|edit| edit["fields"].as_object());
    let shown = fields.unwrap().values().next().unwrap();
    shown.as_str().unwrap().to_owned()
}
