//! A press on a control that a pattern declares gives the run that follows a
//! command, so the run may change something (RUN-15).

use super::{
    press::{Press, SignedPage},
    stock::{
        Deployment, address, call, connect, installed, make_home, request_queue::*, serve_work,
    },
    stock::{fields, instantiate, work_for},
    support::{LIMIT, World, calls, says},
};
use commonfabric_core_client::{Address, Client, Entity, Read, at, parse_lenient};
use commonfabric_core_ir::plan::executable_hash;
use commonfabric_core_kernel::{CommandCapture, IntegrityAtom, Label};
use commonfabric_core_server::{directory::CreationPolicy, protocol::Outcome};
use commonfabric_core_store::members::{Role, Subject};
use serde_json::{Value as Json, json};
use tokio::time::timeout;

/// The surface declares that its controls give commands, and the field that
/// the press writes repeats it. The rule passes the stored text on.
const BAKERY: &str = r#"
import { agent, handler, once, pattern, UI, type Default, type PatternState, type PerUser, type TrustedActionWriteWithIntegrity } from "@commonfabric/pattern-language";
type Placed<T> = TrustedActionWriteWithIntegrity<T, typeof place, "Order", "Bakery", ["Bakery", "DirectCommand"]>;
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
    [UI]: <main data-ui-pattern="Bakery" data-ui-event-integrity="Bakery DirectCommand">
      <button data-ui-action="Order" onClick={place(s)}>Order bread</button>
    </main>,
  };
});
"#;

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
    shown: &'static [&'static str],
    typed: Option<&'static str>,
    /// Whether the same stored text starts a second run.
    again: bool,
    /// Whether the person presses the control a second time.
    twice: bool,
}

impl Case {
    fn new(changes: &[(&str, &str)]) -> Self {
        Self {
            source: bakery(changes),
            signer: 1,
            shown: &[],
            typed: None,
            again: false,
            twice: false,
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
    let given = r#"the control \"Order\" of \"Bakery\""#;
    assert!(ran.asked[0].contains(given), "{ran:?}");
}

#[tokio::test]
async fn a_disclosed_text_in_a_list_and_a_condition_is_a_command() {
    let ran = run(Case {
        shown: &["Order rye"],
        ..Case::new(&[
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
    assert_eq!(ran.text, "Order rye");
    assert_eq!(ran.baked, "rye", "{ran:?}");
}

/// A stored record has one label, so no part of it has a claim of its own.
#[tokio::test]
async fn a_text_inside_a_stored_record_is_no_command() {
    let ran = run(Case::new(&[
        (
            r#"order: Placed<Default<string, "">>;"#,
            "order?: Placed<{ text: string; urgent: boolean }>;",
        ),
        (
            r#"s.order = "Order bread";"#,
            r#"s.order = { text: "Order bread", urgent: true };"#,
        ),
        (
            "const command = s.order;",
            r#"const command = s.order === undefined ? "" : s.order.text;"#,
        ),
    ]))
    .await;
    assert_eq!(ran.text, "Order bread");
    assert_eq!(ran.command, None);
    ran.assert_no_command();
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

#[tokio::test]
async fn a_control_that_does_not_declare_it_gives_no_command() {
    let ran = run(Case::new(&[
        (r#"["Bakery", "DirectCommand"]"#, r#"["Bakery"]"#),
        (r#""Bakery DirectCommand""#, r#""Bakery""#),
    ]))
    .await;
    assert_eq!(ran.command, None);
    ran.assert_no_command();
}

#[tokio::test]
async fn a_press_is_a_command_for_one_run_only() {
    let ran = run(Case {
        again: true,
        ..Case::new(&[])
    })
    .await;
    assert_eq!(ran.baked, "rye", "{ran:?}");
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

#[tokio::test]
async fn another_persons_press_is_quoted() {
    let ran = run(Case {
        signer: 4,
        ..Case::new(&[(
            "agent<{ answer: string }>",
            "agent<PerUser<{ answer: string }>>",
        )])
    })
    .await;
    assert_eq!(ran.command.as_ref().unwrap().subject, key(4).did().as_str());
    ran.assert_no_command();
    assert!(ran.asked[0].contains("material to read"), "{ran:?}");
}

/// A deployment can admit only the controls of the plans that it lists.
#[tokio::test]
async fn an_unlisted_plan_gives_no_command_where_the_deployment_lists_plans() {
    let bench = Bench::start(BAKERY, |_| CreationPolicy {
        require_plan_endorsement: true,
        ..Default::default()
    })
    .await;
    let outcome = bench.press(1, &[], None).await;
    assert!(matches!(outcome, Outcome::Refused { .. }), "{outcome:?}");
    bench.stop().await;
}

/// Ada approves a wish in one pattern, which starts no run.
const WISHES: &str = r#"
import { handler, pattern, UI, type Default, type PatternState, type TrustedActionWriteWithIntegrity } from "@commonfabric/pattern-language";
interface State {
  wish: TrustedActionWriteWithIntegrity<Default<string, "">, typeof approve, "Approve", "Wishes", ["Wishes", "DirectCommand"]>;
}
const approve = handler<void, State>((_, s) => { s.wish = "Order bread for Saturday"; });
export const Wishes = pattern((s: PatternState<State>) => ({
  wish: s.wish,
  [UI]: <main data-ui-pattern="Wishes" data-ui-event-integrity="Wishes DirectCommand">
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

#[tokio::test]
async fn a_rule_of_another_instance_takes_a_command_once() {
    take_a_wish_from(10, false).await;
}

#[tokio::test]
async fn a_rule_in_another_space_takes_a_command_once() {
    take_a_wish_from(11, false).await;
}

#[tokio::test]
#[ignore = "a commit runs no rule of another instance that reads the changed one; see #11068 and #11112"]
async fn a_press_alone_starts_the_run_of_another_instance() {
    take_a_wish_from(10, true).await;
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
    let (shop, shop_lineage) = install_pattern(root, 10, "Shop", SHOP);
    // Everybody can read the wishes. Where the shop is in another space, it
    // stores what the run bakes for fewer people.
    let file = installed::path(root, n);
    let mut store = commonfabric_core_store::binding::Store::open(file).unwrap();
    store
        .set_member(Subject::Everyone, Some(Role::Reader))
        .unwrap();
    store.park().unwrap();
    let queue = install_queue(root);
    home(root);
    let serving = serve_work(root, &shop, queue, &[], CreationPolicy::default()).await;
    let mut owner = connect(root, serving.addr, 1, 1, &[]).await;
    make_home(&mut owner).await;

    let base = address(serving.addr, queue, "requests");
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
    work_for(&mut world, 1, &home, &app, &["bake"]);
    let mut command_line = world.command("serve");
    command_line.arg("--requests");
    let harness = world.serve_command(command_line);

    finish(&mut owner, &member("run"), &world, 3).await;
    let shown = owner.read(&member("baked"), Read::default()).await.unwrap();
    assert_eq!(shown_text(&shown), "rye");

    let second = call(&mut owner, member("again"), json!({}), 32).await;
    assert_eq!(second["status"], "committed", "{second}");
    finish(&mut owner, &member("run"), &world, 6).await;
    let shown = owner.read(&member("baked"), Read::default()).await.unwrap();
    assert_eq!(shown_text(&shown), "rye", "one press is for one run");

    let asked: Vec<_> = world
        .gateway
        .recorded()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect();
    let given = r#"the control \"Approve\" of \"Wishes\""#;
    // Both runs read who gave the text and where. Only the first may act on it.
    for prompt in [&asked[0], &asked[3]] {
        assert!(prompt.contains(given), "{prompt}");
    }
    let refused = "this turn holds no direct command";
    assert!(!asked[1].contains(refused), "{}", asked[1]);
    assert!(asked[4].contains(refused), "{}", asked[4]);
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

/// A server with one installed bakery, its request queue, and the Homes of
/// the two people who can write.
struct Bench {
    dir: tempfile::TempDir,
    plan: commonfabric_core_ir::plan::ExecutablePlan,
    serving: Deployment,
    owner: Client,
    requests: Address,
}

impl Bench {
    async fn start(source: &str, policy: impl FnOnce([u8; 32]) -> CreationPolicy) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("public")).unwrap();
        let (plan, lineage) = install_work(root, source);
        let queue = install_queue(root);
        home(root);
        let policy = policy(executable_hash(&plan).unwrap().0);
        let serving = serve_work(root, &plan, queue, &[], policy).await;
        let mut owner = connect(root, serving.addr, 1, 1, &[]).await;
        let requests = address(serving.addr, queue, "requests");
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
        let template = self.plan.templates.values().next().unwrap();
        self.open(signer)
            .await
            .press(Press {
                plan: &self.plan,
                hash: executable_hash(&self.plan).unwrap().0,
                template,
                node: 0,
                shown,
                typed,
                sequence: 1,
            })
            .await
    }

    /// Waits until the run of the owner has ended.
    async fn settled(&mut self) {
        let run = self.view("run");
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
    let mut bench = Bench::start(&case.source, |_| CreationPolicy::default()).await;
    let outcome = bench.press(case.signer, case.shown, case.typed).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");

    let run = bench.view("run");
    let pending = bench.owner.read(&run, Read::default()).await.unwrap();
    assert_eq!(fields(&pending)["1"], true, "{pending}");
    let mut worker = connect(bench.dir.path(), bench.serving.addr, 2, 1, &[]).await;
    let queued = worker.read(&bench.requests, Read::default()).await.unwrap();
    let parts: Vec<(String, Label)> =
        serde_json::from_str(fields(&queued)["9"].as_str().unwrap()).unwrap();
    let (text, label) = parts[1].clone();
    let command = label.integrity.into_iter().find_map(|atom| match atom {
        IntegrityAtom::PromptSlotBound(capture) => Some(*capture),
        _ => None,
    });

    let steps = [
        calls("bake", json!({"text": "rye"})),
        calls("submit_result", json!({"result": {"answer": "done"}})),
        says("finished"),
    ];
    let runs = 1 + usize::from(case.again) + usize::from(case.twice);
    let mut world = World::new(
        std::iter::repeat_n(steps, runs).flatten().collect(),
        json!({"ceiling": Label::default()}),
    );
    let instance = bench.open(1).await.socket.instance;
    let app = at(&bench.requests, Entity::Row(instance), vec![]).unwrap();
    let base = bench.owner.home_address().unwrap();
    work_for(&mut world, 1, &base, &app, &["bake"]);
    let mut command_line = world.command("serve");
    command_line.arg("--requests");
    let serving = world.serve_command(command_line);
    bench.settled().await;
    if case.again {
        let again = bench.view("again");
        let reply = call(&mut bench.owner, again, json!({}), 60).await;
        assert_eq!(reply["status"], "committed", "{reply}");
        bench.settled().await;
    }
    if case.twice {
        let outcome = bench.press(case.signer, case.shown, case.typed).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        bench.settled().await;
    }
    let view = bench.view("baked");
    let baked = bench.owner.read(&view, Read::default()).await.unwrap();
    let ran = Ran {
        text,
        command,
        baked: shown_text(&baked),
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

/// The text that a view of one text shows.
fn shown_text(delivery: &Json) -> String {
    let edits = delivery["edits"].as_array().unwrap();
    let fields = edits.iter().find_map(|edit| edit["fields"].as_object());
    let shown = fields.unwrap().values().next().unwrap();
    shown.as_str().unwrap().to_owned()
}
