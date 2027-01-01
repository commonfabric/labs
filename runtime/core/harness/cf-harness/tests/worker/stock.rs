//! T-EFFECT-21 runs the binary against the signed directory and its outbox, with a scripted model to hold the run at its first milestone.
use super::support::{LIMIT, World, calls, held, says};
#[allow(dead_code)]
#[path = "../../../../server/tests/support/installed.rs"]
pub(super) mod installed;
#[path = "private_space.rs"]
mod private_space;
#[path = "../../../../server/tests/support/request_queue.rs"]
pub(super) mod request_queue;

use commonfabric_core_client::{Address, Client, Credentials, Entity, Journal, Read};

use commonfabric_core_identity::{Delegation, Kind, Role, Scope};
use commonfabric_core_ir::{agent::AgentFailure, plan::*};
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::Auth, connectors::Registry, directory::Directory, http::serve, protocol::ReasonClass,
};
use commonfabric_core_store::{binding::Store, events::PrincipalId};
use harness_kit::wire::{Item, read_request};
use harness_records::{EnforcementMode, WireFormat};
use request_queue::*;
use serde_json::Value as Json;
use serde_json::json;
use std::sync::Arc;
use std::{fs, net::SocketAddr, path::Path};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};

pub(super) fn address(addr: SocketAddr, instance: [u8; 32], name: &str) -> Address {
    Address::new(
        commonfabric_core_address::parse_strict(&format!("cf://{addr}"))
            .unwrap()
            .authority()
            .clone(),
        Some(key(10).did().to_string()),
        Some(Entity::Row(instance)),
        vec![name.into()],
    )
    .unwrap()
}

pub(super) async fn connect(
    dir: &Path,
    addr: SocketAddr,
    signer: u8,
    issuer: u8,
    readers: &[u8],
) -> Client {
    scoped(dir, addr, signer, issuer, Some(readers), Scope::ALL).await
}

/// A client that reads as the issuer and writes with a public bound, as the
/// harness does in a space that not everyone can read.
pub(super) async fn writes_openly(dir: &Path, addr: SocketAddr, signer: u8, issuer: u8) -> Client {
    let mut client = connect(dir, addr, signer, issuer, &[issuer]).await;
    let writer = connect(dir, addr, signer, issuer, &[]).await;
    client.submit_through(Some(writer)).unwrap();
    client
}

pub(super) async fn scoped(
    dir: &Path,
    addr: SocketAddr,
    signer: u8,
    issuer: u8,
    readers: Option<&[u8]>,
    grant: Scope,
) -> Client {
    scoped_for(dir, addr, signer, issuer, readers, grant, 2 * LIMIT).await
}

pub(super) async fn scoped_for(
    dir: &Path,
    addr: SocketAddr,
    signer: u8,
    issuer: u8,
    readers: Option<&[u8]>,
    grant: Scope,
    lifetime: std::time::Duration,
) -> Client {
    let start = commonfabric_core_client::now() - 1000;
    let (chain, scope) = if issuer == signer {
        // A person's own session states limits only if the test names some.
        (vec![], grant.reads.is_some().then_some(grant))
    } else {
        let link = Delegation::issue(
            &key(issuer),
            key(signer).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            grant.clone(),
            start,
            Some(start + lifetime.as_millis() as u64),
        )
        .unwrap();
        let reads = readers.map(|readers| {
            let mut reads = readers
                .iter()
                .map(|&n| key(n).did().clone())
                .collect::<Vec<_>>();
            reads.sort();
            reads
        });
        let scope = Scope { reads, ..grant };
        (vec![link], Some(scope))
    };
    let limited = scope.is_some();
    Client::connect(
        &format!("ws://{addr}"),
        Arc::new(Credentials {
            signer: key(signer),
            chain,
            scope,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.join(format!("journal-{issuer}-{signer}-{readers:?}-{limited}"))),
        None,
    )
    .await
    .unwrap_or_else(|error| {
        panic!("connecting signer {signer} for issuer {issuer} failed with {error:?}")
    })
}

pub(super) async fn call(client: &mut Client, addr: Address, args: Json, n: u8) -> Json {
    client
        .call(&addr, args, [n; 32], &mut |_| Ok(false))
        .await
        .unwrap()
}

pub(super) fn request_view(addr: SocketAddr, name: &str) -> Address {
    commonfabric_core_client::at(
        &address(addr, [0; 32], name),
        Entity::SpaceInstance,
        vec![name.into()],
    )
    .unwrap()
}

/// A request is ready once the connector has opened its lease.
pub(super) async fn waiting(client: &Client, view: &Address) -> String {
    let mut stream = client.follow_handle(view, Read::default()).await.unwrap();
    timeout(LIMIT, async {
        loop {
            let page = stream.next().await.unwrap();
            for edit in page.changes.into_values().flatten() {
                if let commonfabric_core_client::TypedEdit::Update(row) = edit {
                    return hex::encode(row.id);
                }
            }
        }
    })
    .await
    .expect("no request in the space")
}

/// Finds the first record that has the column `requestId`.
pub(super) fn request_row(json: &Json) -> Option<&Json> {
    match json {
        Json::Object(fields) if fields.contains_key("requestId") => Some(json),
        Json::Object(fields) => fields.values().find_map(request_row),
        Json::Array(items) => items.iter().find_map(request_row),
        _ => None,
    }
}

pub(super) fn fields(j: &Json) -> &serde_json::Map<String, Json> {
    j["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|v| v["fields"].as_object())
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_object()
        .unwrap()
}

#[tokio::test]
async fn t_effect_21() {
    run_stock(Scenario::Authored).await;
}

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    AboveCeiling,
    PrivateKey,
    Inputs,
    Authored,
    Composed,
    /// As `Composed`, with a profile that observes.
    Observed,
    OtherAuthor,
    MissingTool,
    NoHome,
    Private,
    Unbounded,
    PerUser,
    Fired,
    PassedOn,
    Delegated,
    /// The agent writes the text and the owner starts the run later.
    Recorded,
    Limit,
    Gateway,
    Canceled,
    /// Each task starts a run, and the first run adds a task.
    Chained,
    /// The profile admits only what everyone can read.
    PublicProfile,
    /// The topic decides which profile the request names.
    Profiles,
}

#[tokio::test]
async fn the_pattern_shows_the_request_limit() {
    run_stock(Scenario::Limit).await;
}

#[tokio::test]
async fn only_the_reader_of_the_conversation_sees_the_gateway_failure() {
    run_stock(Scenario::Gateway).await;
}

/// The held step can only be awaited while another thread serves the space.
#[tokio::test(flavor = "multi_thread")]
async fn t_run_17_the_requester_stops_and_removes_a_running_request() {
    run_stock(Scenario::Canceled).await;
}

#[tokio::test]
async fn a_rule_gives_another_persons_text_no_command() {
    run_stock(Scenario::Fired).await;
}

#[tokio::test]
async fn a_rule_passes_on_the_requesters_own_text_as_context() {
    run_stock(Scenario::PassedOn).await;
}

#[tokio::test]
async fn text_an_agent_stored_for_the_requester_is_only_context() {
    run_stock(Scenario::Delegated).await;
}

#[tokio::test]
async fn text_recorded_as_an_agents_is_only_context() {
    run_stock(Scenario::Recorded).await;
}

#[tokio::test]
async fn composed_context_allows_an_internal_change_but_cannot_order_from_a_site() {
    run_stock(Scenario::Composed).await;
}

#[tokio::test]
async fn a_server_worker_rejects_an_observing_request_profile() {
    run_stock(Scenario::Observed).await;
}

#[tokio::test]
async fn another_authors_task_is_quoted() {
    run_stock(Scenario::OtherAuthor).await;
}

#[tokio::test]
async fn missing_tool_settles_without_a_model_request() {
    run_stock(Scenario::MissingTool).await;
}

#[tokio::test]
async fn a_public_profile_ends_a_request_of_a_private_space() {
    run_stock(Scenario::PublicProfile).await;
}

#[tokio::test]
async fn one_harness_serves_two_profiles_and_ends_a_request_for_a_third() {
    run_stock(Scenario::Profiles).await;
}

#[tokio::test]
async fn requester_without_a_home_pattern_gets_an_answer() {
    run_stock(Scenario::NoHome).await;
}

#[tokio::test]
async fn above_ceiling_prompt_fails_before_dispatch() {
    run_stock(Scenario::AboveCeiling).await;
}

#[tokio::test]
async fn a_private_key_labels_every_prompt_part_without_changing_authorship() {
    run_stock(Scenario::PrivateKey).await;
}

#[tokio::test]
async fn private_read_raises_the_result() {
    run_stock(Scenario::Private).await;
}

#[tokio::test]
async fn omitted_ceiling_without_private_reads_stays_public() {
    run_stock(Scenario::Unbounded).await;
}

#[tokio::test]
async fn per_user_agent_issues_on_demand() {
    run_stock(Scenario::PerUser).await;
}

#[tokio::test]
async fn reads_collection_by_handle_and_refuses_unavailable_row() {
    run_stock(Scenario::Inputs).await;
}

/// The harness states the count of its request when it opens a session, so the
/// run that it causes is one step further from the person's act (VIEW-70).
#[tokio::test]
async fn a_run_counts_on_from_the_request_of_the_run_that_caused_it() {
    run_stock(Scenario::Chained).await;
}

// The model learns both opaque handles only from this turn's prompt.
async fn read_inputs(world: &World, mut command: std::process::Command) {
    use harness_kit::{
        http::{Bind, Reply, Request, Server},
        wire::{Item, WireFormat, read_request, write_reply},
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let gateway = Server::start(
        Bind::Loopback,
        Arc::new(move |request: Request| {
            let format = WireFormat::Responses;
            let view = read_request(format, &request.body).unwrap();
            let outputs = view
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Output { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let step = outputs.len();
            let response = if step < 2 {
                let name = if step == 0 { "list" } else { "task" };
                let handle = view
                    .items
                    .iter()
                    .find_map(|i| {
                        let Item::Message { text, .. } = i else {
                            return None;
                        };
                        let (_, rest) = text.split_once(&format!("\"{name}\":\""))?;
                        Some(rest.split_once('"')?.0)
                    })
                    .unwrap();
                calls("fabric_read", json!({"target":handle}))
            } else if step == 2 {
                tx.send(outputs).unwrap();
                calls("submit_result", json!({"result":{"answer":"done"}}))
            } else {
                says("finished")
            };
            let reply = serde_json::from_value(response["respond"]["message"].clone()).unwrap();
            Reply::Respond(write_reply(
                format,
                &reply,
                step,
                view.model.as_deref().unwrap(),
                view.stream,
            ))
        }),
    )
    .unwrap();
    world.configure(&json!({"gateways":{"kit":{"address":gateway.address().url().unwrap().trim_end_matches('/')}}}));
    command.arg("--requests");
    let _serving = world.serve_command(command);
    let results = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert!(results[0].contains("first"), "{results:?}");
    assert!(!results[1].contains("first"), "{results:?}");
    assert!(
        results[1].contains("refused")
            || results[1].contains("failed")
            || results[1].contains("error"),
        "{results:?}"
    );
}

/// A server of one space with a request queue.
pub(super) struct Deployment {
    pub addr: SocketAddr,
    pub stop: oneshot::Sender<()>,
    pub task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

/// Uses the agent service every deployment provides.
pub(super) async fn serve_work(
    dir: &Path,
    policy: commonfabric_core_server::directory::CreationPolicy,
) -> Deployment {
    let registry = Registry::default();
    let directory =
        Directory::with_effects(&dir.join("spaces"), policy, Arc::new(registry)).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(
        listener,
        dir.join("public"),
        Auth::new(key(99), Default::default())
            .unwrap()
            .with_system_patterns(),
        directory,
        Default::default(),
        async {
            let _ = done.await;
        },
    ));
    Deployment { addr, stop, task }
}

/// Makes the root instance of a lineage in the space of `target`.
pub(super) async fn instantiate(
    client: &mut Client,
    target: &Address,
    lineage: &str,
    bindings: Json,
    n: u8,
) {
    let verb =
        commonfabric_core_client::at(target, Entity::SpaceInstance, vec!["instantiate".into()])
            .unwrap();
    let args = json!({"lineage":lineage,"bindings":bindings,"root":true});
    let reply = call(client, verb, args, n).await;
    assert_eq!(reply["status"], "committed", "{n} {reply}");
}

/// Makes the Home of the person whose client this is.
pub(super) async fn make_home(client: &mut Client) {
    use commonfabric_core_server::directory::system::HOME_ROOT;
    let lock = &HOME_ROOT.compiled.updated_lock;
    let slot = lock.principal_input("owner").unwrap();
    let base = client.home_address().unwrap();
    let owner = client.principal().to_string();
    let bindings = json!({slot.to_string():owner});
    instantiate(client, &base, &lock.lineage, bindings, 28).await;
}

/// Lets the stock worker of `world` run the requests of `issuer`, with `tools`
/// of the instance `app`, under `profiles`. The configured target is the root
/// of their Home. The server list locates the space of each request.
pub(super) fn work_for(
    world: &mut World,
    issuer: u8,
    home: &Address,
    app: &Address,
    tools: &[&str],
    profiles: &[&str],
) {
    let path = world.place.home();
    let now = commonfabric_core_client::now();
    let link = Delegation::issue(
        &key(issuer),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        now - 1000,
        Some(now + 600_000),
    )
    .unwrap();
    fs::write(path.join("agent"), [2; 32]).unwrap();
    fs::write(path.join("link"), link.encode().unwrap()).unwrap();
    let settings = |target: &Address, journal: &str| {
        json!({
            "target": target.to_string(), "identity": path.join("agent"),
            "delegation": [path.join("link")], "deployment": key(99).did().as_str(),
            "journal": path.join(journal),
        })
    };
    let provider = json!([{
        "name": "work", "trust": "mediator", "mediator": "server", "required": true,
        "tools": tools,
        "source": {"built_in": {"provider": "fabric", "settings": settings(app, "tool-journal")}},
    }]);
    world.profile.providers = serde_json::from_value(provider).unwrap();
    world.write_profiles();
    let target = commonfabric_core_client::at(home, Entity::Root, vec![]).unwrap();
    world.configure(&json!({"requests": [{
        "home": true, "profiles": profiles, "progress_ms": 50, "unlisted_ms": 1,
        "fabric": settings(&target, "journal"),
    }]}));
}

/// The page stays readable. The expression that needs the private run
/// reveals neither a value nor a reference, even on a fresh read (VIEW-79).
async fn assert_withheld(reader: &Client, output: &Address) {
    use commonfabric_core_client::TypedEdit;

    let shown = reader.read_typed(output, Read::default()).await.unwrap();
    let mut fields = shown
        .changes
        .values()
        .flatten()
        .filter_map(|edit| match edit {
            TypedEdit::Update(row) => Some(&row.fields),
            _ => None,
        })
        .flatten();
    let field = fields.next().expect("Missing field");
    assert_eq!(field.value, None);
    assert_eq!(field.reason, Some(UnavailableReason::Error));
    assert!(field.references.is_empty());
    assert!(fields.next().is_none());
}

async fn run_stock(scenario: Scenario) {
    // Only an enforcing worker may take this request. Its first call
    // changes a field and its second would place an order at an endpoint.
    let composed = matches!(scenario, Scenario::Composed | Scenario::Observed);
    // A text that is passed on unchanged keeps its author (LABEL-116), and a
    // text that the pattern composes has none.
    let source = r#"import { pattern, agent, once, handler, type Confidential,type CurrentPrincipal,type PerUser,type AuthoredByCurrentUser, type WriteAuthorizedBy, type Default, type PatternState, type TrustedActionUiContract } from "@commonfabric/pattern-language";
interface Note { text: Confidential<string,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]> }
interface State {
 notes:PerUser<Default<Note[],[]>>;
 blocked:Default<string,"">; topic:Default<string,"">; saved:Default<string,"">;
 tasks:Default<{text:AuthoredByCurrentUser<string>}[],[]>;
 command:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof add>>;
}
const block=handler<TrustedActionUiContract<{text:string},"Publish","Board">,State>(({text},s)=>{s.blocked=text;});
const add=handler<{text:string},State>(({text},s)=>{s.tasks.push({text});s.command=text;s.notes.push({text:"private pepper"});});
const set=handler<{text:string},State>(({text},s)=>{s.topic=text;});
const save=handler<{text:string},State>(({text},s)=>{s.saved=text;});
export const Work=pattern((s:PatternState<State>)=>{
 REQUEST
 const send=save(s);
 const saved=once(send,s.topic!==""?{text:s.topic}:undefined);
 const blocked=block(s);
 const refusal=once(blocked,s.topic!==""?{text:s.topic}:undefined);
 FOLLOW
 return {notes:s.notes.map(n=>({text:n.text})),tasks:s.tasks.map(t=>({text:t.text})),add:add(s),refusal,blocked,set:set(s),send,saved:s.saved,waiting:saved.pending,run,FOLLOW_OUTPUT};
});"#;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("public")).unwrap();
    // When another writer posts first, the owner's read issues a separate
    // request. The other writer's request does not occupy the owner's slot.
    let per_user = matches!(
        scenario,
        Scenario::OtherAuthor
            | Scenario::Fired
            | Scenario::PerUser
            | Scenario::AboveCeiling
            | Scenario::PrivateKey
    );
    let request = match scenario {
        Scenario::Inputs | Scenario::Chained => r#"const run=s.tasks.map(task=>{
 const answer=agent<{answer:string}>({prompt:["Summarize",task.text,task.text+"!"],inputs:{list:s.tasks,task:task},progress:true,ceiling:[]});
 return {pending:answer.pending};});"#.to_owned(),
        Scenario::AboveCeiling => r#"const task=s.notes.at(0);
 const run=agent<PerUser<{answer:string}>>(task!==undefined?{prompt:["Summarize",task.text,task.text+"!"],inputs:{list:s.tasks},progress:true,ceiling:[]}:undefined);"#.to_owned(),
        // The agent stores the text, and the owner's later act starts the run.
        Scenario::Recorded => r#"const run=agent<{answer:string}>(s.topic!==""?{prompt:["Summarize",s.command,s.command+"!"],inputs:{list:s.tasks},progress:true,ceiling:[]}:undefined);"#.to_owned(),
        _ => {
            let result = if per_user { "PerUser<{answer:string}>" } else { "{answer:string}" };
            let command = if composed { r#"s.command+":""# } else { "s.command" };
            let options = match scenario {
                Scenario::MissingTool => r#",tools:["unavailable"],ceiling:[]"#,
                Scenario::Profiles => {
                    r#",profile:s.topic==="read"?"reader":s.topic==="cook"?"cook":"",key:s.topic==="read"?1:s.topic==="cook"?2:0,ceiling:[]"#
                }
                Scenario::Private | Scenario::Unbounded | Scenario::Gateway => "",
                Scenario::PrivateKey => r#",key:s.notes.at(0)?.text??"""#,
                _ => ",ceiling:[]",
            };
            format!(r#"const run=agent<{result}>({{prompt:["Summarize",{command},s.command+"!"],inputs:{{list:s.tasks}},progress:true{options}}});"#)
        }
    };
    let each_task = matches!(scenario, Scenario::Inputs | Scenario::Chained);
    let follow = !per_user && !each_task;
    let source = source
        .replace("FOLLOW_OUTPUT", if follow { "follow" } else { "" })
        .replace(
            "FOLLOW",
            if follow {
                r#"const follow=once(send,run.result!==undefined?{text:"settled"}:undefined);"#
            } else {
                ""
            },
        );
    let source = if matches!(scenario, Scenario::Fired | Scenario::PassedOn) {
        // The names of the requests decide the order of their rules in the scan.
        // The rule of `copy` comes before the agent's. Check the actual prompt
        // below as well as its label.
        let message = if scenario == Scenario::Fired {
            r#"message:Default<string,"">;"#
        } else {
            r#"message:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof post>>;"#
        };
        source.replace("interface State {", &format!("interface State {{ {message}"))
            .replace("const set=handler", "const post=handler<{text:string},State>(({text},s)=>{s.message=text;});\nconst set=handler")
            .replace(" REQUEST", " const addTask=add(s);\n const copy=once<PerUser<boolean>>(addTask,{text:s.message});\n REQUEST")
            .replace("add:add(s)", "add:addTask,post:post(s),copied:copy,copies:{count:s.tasks.length}")
    } else {
        source
    };
    let source = source.replace("REQUEST", &request);
    let source = if matches!(
        scenario,
        Scenario::Limit | Scenario::Gateway | Scenario::Canceled
    ) {
        source.replace(
            "run,follow",
            r#"run,shown:run.stopClass!==undefined?String(run.stopClass):"waiting",follow"#,
        )
    } else {
        source
    };
    // Both shared lists are reached through the same agent and session.
    // One permits hiding a whole row and the other shows every row.
    let source = if scenario == Scenario::Private {
        source.replace("type Confidential,", "type AllowListingSkip,type Confidential,")
            .replace("interface State {", r#"type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface State {
 hidden:AllowListingSkip<Confidential<Default<{text:string}[],[]>,Own>>;
 shared:Default<{text:string}[],[]>;"#)
            .replace("const save=", r#"const hide=handler<{text:string},State>(({text},s)=>{s.hidden.push({text});});
const share=handler<{text:string},State>(({text},s)=>{s.shared.push({text});});
const save="#)
            .replace("return {notes:", "return {share:share(s),hide:hide(s),visible:s.hidden.map(r=>({text:r.text})),shared:s.shared.map(r=>({text:r.text})),notes:")
    } else {
        source
    };
    let (plan, lineage) = install_work(dir, &source);
    installed::writer(dir, 10, 4);
    home(dir);
    // The other writer's delegation must pass the local revocation check
    // before the harness can refuse its claim on the request.
    installed::create(
        dir,
        4,
        &key(4),
        &commonfabric_core_server::directory::system::HOME_ROOT.plan,
    );
    let policy = commonfabric_core_server::directory::CreationPolicy::default();
    let readers: &[u8] = if scenario == Scenario::PrivateKey {
        &[1]
    } else {
        &[]
    };
    let Deployment { addr, stop, task } = serve_work(dir, policy).await;

    let mut owner = connect(dir, addr, 1, 1, readers).await;
    // The space's readers are persons 1 and 4, so its queue is read as one.
    let mut worker = connect(dir, addr, 2, 1, &[1]).await;
    let requests = request_view(addr, "requests");
    let base = owner.home_address().unwrap();
    if scenario != Scenario::NoHome {
        make_home(&mut owner).await;
    }
    instantiate(&mut owner, &requests, &lineage, json!({}), 29).await;
    let view = |name: &str| {
        commonfabric_core_client::at(&requests, Entity::Root, vec![name.into()]).unwrap()
    };
    let run = view("run");
    if scenario == Scenario::OtherAuthor {
        let mut other = connect(dir, addr, 4, 4, &[]).await;
        let added = call(&mut other, view("add"), json!({"text":"first"}), 20).await;
        assert_eq!(added["status"], "committed", "{added}");
    } else if matches!(scenario, Scenario::Fired | Scenario::PassedOn) {
        let author = if scenario == Scenario::Fired { 4 } else { 1 };
        let mut sender = connect(dir, addr, author, author, &[]).await;
        let posted = call(&mut sender, view("post"), json!({"text":"first"}), 20).await;
        assert_eq!(posted["status"], "committed", "{posted}");
        // When another user posted, this read fires the requester's own copy.
        owner.read(&view("copied"), Read::default()).await.unwrap();
        let copies = owner.read(&view("copies"), Read::default()).await.unwrap();
        let expected = if scenario == Scenario::Fired {
            2.0
        } else {
            1.0
        };
        assert_eq!(fields(&copies)["0"], expected, "{copies}");
    } else if matches!(scenario, Scenario::Delegated | Scenario::Recorded) {
        // The harness's tools send events through a session like this one.
        let mut agent = writes_openly(dir, addr, 2, 1).await;
        let added = call(&mut agent, view("add"), json!({"text":"first"}), 20).await;
        assert_eq!(added["status"], "committed", "{added}");
    } else {
        let added = call(&mut owner, view("add"), json!({"text":"first"}), 20).await;
        assert_eq!(added["status"], "committed", "{added}");
    }
    let accepted = call(&mut owner, view("set"), json!({"text":"first"}), 30).await;
    assert_eq!(accepted["status"], "committed", "{accepted}");
    let pending = owner.read(&run, Read::default()).await.unwrap();
    if scenario == Scenario::AboveCeiling {
        assert!(fields(&pending)["0"].is_string(), "{pending}");
        assert_eq!(fields(&pending)["1"], false);
        let queue = worker.read(&requests, Read::default()).await.unwrap();
        assert_eq!(queue["rows"].as_array().unwrap().len(), 0);
        drop((worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    if !each_task {
        assert_eq!(fields(&pending)["1"], true, "{pending}");
    }
    let saved = owner.read(&view("saved"), Read::default()).await.unwrap();
    assert!(saved.to_string().contains("first"), "{saved}");
    let again = call(&mut owner, view("set"), json!({"text":"second"}), 31).await;
    assert_eq!(again["status"], "committed", "{again}");
    let saved = owner.read(&view("saved"), Read::default()).await.unwrap();
    assert!(saved.to_string().contains("first"), "{saved}");
    let id = waiting(&worker, &requests).await;
    let queue = worker.read_named(&requests, Read::default()).await.unwrap();
    // Even when two writers made a request, this worker sees only its person's.
    assert_eq!(queue["rows"].as_array().unwrap().len(), 1, "{queue}");
    let asked = queue["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|edit| edit["fields"].as_object())
        .unwrap();
    if scenario == Scenario::Private {
        // The count belongs to the request even when the result is private.
        assert_eq!(asked["hops"], 1);
    }
    let inputs: Json = serde_json::from_str(asked["inputs"].as_str().unwrap()).unwrap();
    assert!(inputs["list"]["collection"].is_number());
    assert!(inputs["list"]["instance"].is_string());
    assert_eq!(inputs["list"]["path"], "tasks");

    let parts: Vec<(String, Label)> =
        serde_json::from_str(asked["promptParts"].as_str().unwrap()).unwrap();
    assert_eq!(
        parts[1].0,
        if composed { "first:" } else { "first" },
        "{parts:?}"
    );
    let authors = parts[1]
        .1
        .integrity
        .iter()
        .filter_map(|atom| match atom {
            IntegrityAtom::AuthoredBy { sender, .. } => Some(sender.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    match scenario {
        Scenario::Composed
        | Scenario::Observed
        | Scenario::Fired
        | Scenario::Delegated
        | Scenario::Recorded => {
            assert!(authors.is_empty(), "{parts:?}")
        }
        Scenario::OtherAuthor => assert_eq!(authors, [key(4).did().as_str()], "{parts:?}"),
        _ => assert_eq!(authors, [key(1).did().as_str()], "{parts:?}"),
    }
    let written_for = IntegrityAtom::AuthoredFor {
        principal: key(1).did().to_string(),
        delegate: key(2).did().to_string(),
    };
    assert_eq!(
        parts[1].1.integrity.contains(&written_for),
        matches!(scenario, Scenario::Recorded | Scenario::Delegated),
        "{parts:?}"
    );
    assert!(
        !parts[2]
            .1
            .integrity
            .iter()
            .any(|a| matches!(a, IntegrityAtom::AuthoredBy { .. }))
    );
    if scenario == Scenario::PrivateKey {
        let trigger = vec![vec![Atom::User(key(1).did().to_string())]];
        assert!(
            parts
                .iter()
                .all(|(_, label)| label.confidentiality == trigger)
        );
        drop((worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    let refused = owner.read(&view("refusal"), Read::default()).await.unwrap();
    assert!(fields(&refused)["0"].is_string(), "{refused}");
    assert_eq!(fields(&refused)["1"], false);
    let notices = commonfabric_core_client::at(
        &owner.home_address().unwrap(),
        Entity::SpaceInstance,
        vec!["requests".into()],
    )
    .unwrap();
    let announcement = owner.read(&notices, Read::all_requests()).await.unwrap();
    let id = id.as_str();
    assert!(announcement.to_string().contains(id), "{announcement}");
    assert!(!announcement.to_string().contains("Summarize"));
    // Both signing keys are configured workers. Neither a chain for
    // another writer nor an unnecessarily broad read bound may claim it. The
    // other writer gets the answer for a request that does not exist (DATA-61).
    for (signer, issuer, open, class) in [
        (3, 4, true, ReasonClass::NotFound),
        (2, 1, false, ReasonClass::Policy),
    ] {
        let mut denied = if open {
            writes_openly(dir, addr, signer, issuer).await
        } else {
            connect(dir, addr, signer, issuer, &[issuer]).await
        };
        let result = call(
            &mut denied,
            request_view(addr, "claim-request"),
            json!({"requestId":id,"leaseMs":30000}),
            40 + signer,
        )
        .await;
        assert!(
            matches!(result["status"].as_str(), Some("refused" | "rejected")),
            "{result}"
        );
        assert_eq!(result["class"], class.name(), "{result}");
    }
    let read_note = matches!(scenario, Scenario::Authored | Scenario::Private);
    let mut steps = vec![
        calls("report_progress", json!({"message":"started"})),
        held(calls("report_progress", json!({"message":"reading"}))),
        held(calls("report_progress", json!({"message":"working"}))),
        held(calls("submit_result", json!({"result":{"answer":"done"}}))),
        says("finished"),
    ];
    if scenario == Scenario::Private {
        for verb in ["share", "hide"] {
            steps.insert(0, calls(verb, json!({"text":"private pepper"})));
        }
    }
    if read_note {
        steps.insert(0, calls("notes", json!({})));
    }
    if scenario == Scenario::Chained {
        steps = vec![
            calls("add", json!({"text":"next"})),
            held(says("finished")),
            held(says("finished")),
        ];
    }
    let change = matches!(
        scenario,
        Scenario::Authored
            | Scenario::OtherAuthor
            | Scenario::Composed
            | Scenario::Observed
            | Scenario::Fired
            | Scenario::PassedOn
            | Scenario::Delegated
            | Scenario::Recorded
    );
    if composed {
        steps.insert(0, calls("place_order", json!({"loaves":2})));
    }
    if change {
        steps.insert(0, calls("send", json!({"text":"acted"})));
    }
    let acts = usize::from(change)
        + usize::from(composed)
        + 2 * usize::from(scenario == Scenario::Private);
    if scenario == Scenario::Profiles {
        steps = ["ordered", "read"]
            .into_iter()
            .flat_map(|answer| {
                let result = json!({"result":{"answer":answer}});
                [calls("submit_result", result), says("finished")]
            })
            .collect();
    }
    // The model service accepts private data, but a declared public
    // ceiling must still prevent a private read.
    let accepts = if scenario == Scenario::PublicProfile {
        json!({})
    } else {
        json!({"ceiling":Label {
            confidentiality: vec![vec![Atom::User(key(1).did().to_string())]], ..Default::default()
        }})
    };
    if scenario == Scenario::Gateway {
        steps = vec![
            calls("notes", json!({})),
            json!({"respond":{"status":{"code":503}}}),
        ];
    }
    let mut world = if composed {
        World::with_changed_bakery(steps, accepts)
    } else {
        World::new(steps, accepts)
    };
    let endpoint = std::mem::take(&mut world.profile.providers);
    if scenario == Scenario::Observed {
        world.profile.enforcement = EnforcementMode::Observe;
    } else if composed {
        world.profile.enforcement = EnforcementMode::EnforceExplicit;
    }

    let app = commonfabric_core_client::at(
        &requests,
        Entity::Row(
            commonfabric_core_client::fixed(inputs["list"]["instance"].as_str().unwrap()).unwrap(),
        ),
        vec![],
    )
    .unwrap();
    work_for(
        &mut world,
        1,
        &base,
        &app,
        if scenario == Scenario::Private {
            &["send", "notes", "fabric_read", "share", "hide"]
        } else if scenario == Scenario::Chained {
            &["add", "notes", "fabric_read"]
        } else {
            &["send", "notes", "fabric_read"]
        },
        if scenario == Scenario::Profiles {
            &["main", "reader"]
        } else {
            &["main"]
        },
    );
    if scenario == Scenario::Limit {
        world.profile.limits.model_requests = 1;
    }
    if scenario == Scenario::Gateway {
        world.profile.limits.model_attempts = std::num::NonZeroU32::MIN;
    }
    world.profile.providers.extend(endpoint);
    world.write_profiles();
    let mut reader = world.profile.clone();
    reader.model.model = "reading-model".into();
    if scenario == Scenario::Profiles {
        world.write_named(&[("main", &world.profile), ("reader", &reader)]);
        world.configure(&json!({"gateways":{"kit":{"models":{
            &reader.model.model: { "native_tools": {} },
        }}}}));
    }
    if scenario == Scenario::Inputs {
        assert_eq!(inputs["task"]["space"], requests.space().unwrap());
        assert_eq!(inputs["task"]["relation"], inputs["list"]["collection"]);
        read_inputs(&world, world.command("serve")).await;
        drop((worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    let mut command = world.command("serve");
    command.arg("--requests");
    if scenario == Scenario::Observed {
        let output = command.arg("--stdio").output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && errors.contains("requires an enforcing profile"),
            "{errors}"
        );
        assert!(world.gateway.recorded().is_empty());
        drop((worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    let mut stream = owner.follow_handle(&run, Read::default()).await.unwrap();
    let serving = world.serve_command(command);
    use commonfabric_core_client::{TypedEdit, TypedValue as V};
    if scenario == Scenario::Chained {
        let mut listed = worker
            .follow_handle(&requests, Read::default())
            .await
            .unwrap();
        let counts = timeout(LIMIT, async {
            let mut counts = std::collections::BTreeMap::new();
            while counts.len() < 2 {
                let delivery = listed.next().await.unwrap();
                for edit in delivery.changes.into_values().flatten() {
                    if let TypedEdit::Update(row) = edit {
                        for field in row.fields {
                            if field.field_id == 22
                                && let Some(V::Int(hops)) = field.value
                            {
                                counts.insert(hex::encode(row.id), hops);
                            }
                        }
                    }
                }
            }
            counts
        })
        .await
        .expect("the run causes a second request");
        assert_eq!(counts[id], 1);
        for (request, hops) in counts {
            assert_eq!(hops, if request == id { 1 } else { 2 });
        }
        drop((listed, stream, serving, worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    if matches!(scenario, Scenario::Limit | Scenario::Gateway) {
        let class = if scenario == Scenario::Limit {
            AgentFailure::Limit
        } else {
            AgentFailure::Gateway
        };
        timeout(LIMIT, async {
            loop {
                let delivery = stream.next().await.unwrap();
                for edit in delivery.changes.into_values().flatten() {
                    if let TypedEdit::Update(row) = edit {
                        for field in row.fields {
                            if let Some(V::Record(run)) = field.value && run.get(&1) == Some(&V::Bool(false)) {
                                assert_eq!(run.get(&4), Some(&V::Enum(class as u32)), "{run:?}");
                                assert!(matches!(run.get(&0), Some(V::Text(error)) if error.starts_with("The agent failed.")));
                                assert!(!run.contains_key(&3));
                                return;
                            }
                        }
                    }
                }
            }
        }).await.unwrap();
        let shown = owner.read(&view("shown"), Read::default()).await.unwrap();
        assert!(shown.to_string().contains(class.name()), "{shown}");
        let sent = world.gateway.recorded();
        assert_eq!(sent.len(), if scenario == Scenario::Limit { 1 } else { 2 });
        if scenario == Scenario::Gateway {
            assert!(String::from_utf8_lossy(&sent[1].body).contains("private pepper"));
            let other = connect(dir, addr, 4, 4, &[]).await;
            for output in [&run, &view("shown")] {
                assert_withheld(&other, output).await;
            }
        }
        drop((stream, serving, worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    let reason = match scenario {
        Scenario::MissingTool => {
            Some("Your agent did not run. Its profile lacks a tool that this asks for.")
        }
        Scenario::PublicProfile => Some(
            "Your agent did not run. Not everyone can read this space, and your agent's settings \
             admit only what everyone can read. To let it work here, name yourself in the \
             profile's `ceiling`. The command `cf-harness \
             config person` names you.",
        ),
        _ => None,
    };
    if let Some(reason) = reason {
        let reason = V::Text(reason.into());
        timeout(LIMIT,async {
            loop {
                let delivery=stream.next().await.unwrap();
                for edit in delivery.changes.into_values().flatten(){
                    if let TypedEdit::Update(row)=edit && row.fields.iter().any(|f| matches!(&f.value,Some(V::Record(v)) if v.get(&0)==Some(&reason)&&v.get(&1)==Some(&V::Bool(false)))) {return;}
                }
            }
        }).await.unwrap();
        assert!(world.gateway.recorded().is_empty());
        drop((stream, serving, worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    if scenario == Scenario::Profiles {
        let mut settled = async |expected: Option<&str>| {
            timeout(LIMIT, async {
                loop {
                    let delivery = stream.next().await.unwrap();
                    for edit in delivery.changes.into_values().flatten() {
                        let TypedEdit::Update(row) = edit else {
                            continue;
                        };
                        for field in row.fields {
                            let Some(V::Record(run)) = field.value else {
                                continue;
                            };
                            let answer = match run.get(&3) {
                                Some(V::Record(result)) => result.get(&0).cloned(),
                                _ => None,
                            };
                            if run.get(&1) == Some(&V::Bool(false))
                                && run.contains_key(&0) == expected.is_none()
                                && run.get(&4).cloned()
                                    == expected
                                        .is_none()
                                        .then_some(V::Enum(AgentFailure::Configuration as u32))
                                && answer == expected.map(|text| V::Text(text.into()))
                            {
                                return;
                            }
                        }
                    }
                }
            })
            .await
            .unwrap_or_else(|_| panic!("Never settled as {expected:?}"));
        };
        settled(Some("ordered")).await;
        for (n, topic, expected) in [(80, "read", Some("read")), (81, "cook", None)] {
            let changed = call(&mut owner, view("set"), json!({"text":topic}), n).await;
            assert_eq!(changed["status"], "committed", "{changed}");
            settled(expected).await;
        }
        let models: Vec<_> = world
            .gateway
            .recorded()
            .iter()
            .map(|entry| {
                let view = read_request(WireFormat::Responses, &entry.body).unwrap();
                view.model.unwrap()
            })
            .collect();
        let [main, reader] = [&world.profile, &reader].map(|profile| &profile.model.model);
        assert_eq!(models, [main, main, reader, reader].map(String::as_str));
        drop((stream, serving, worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    if scenario == Scenario::Canceled {
        assert!(tokio::task::block_in_place(|| world
            .gateway
            .wait_for_step(1, LIMIT)));
        let mut listed = owner
            .follow_handle(&notices, Read::all_requests())
            .await
            .unwrap();
        let mut status = async |expected: Option<&str>| {
            timeout(LIMIT, async {
                loop {
                    let delivery = listed.next().await.unwrap();
                    for edit in delivery.changes.into_values().flatten() {
                        match edit {
                            TypedEdit::Remove(_) if expected.is_none() => return,
                            TypedEdit::Update(row) if row.fields.iter().any(|f|
                                f.field_id == 2 && matches!(&f.value, Some(V::Text(status)) if Some(status.as_str()) == expected)) => return,
                            _ => {}
                        }
                    }
                }
            }).await.unwrap_or_else(|_| panic!("The list never showed {expected:?}"));
        };
        status(Some("claimed")).await;
        let request = json!({"requestId":id});
        let mut authorized = writes_openly(dir, addr, 3, 1).await;
        let canceled = call(
            &mut authorized,
            request_view(addr, "cancel-request"),
            request.clone(),
            91,
        )
        .await;
        assert_eq!(canceled["status"], "committed", "{canceled}");
        assert!(tokio::task::block_in_place(|| world
            .gateway
            .wait_for_close(1, LIMIT)));
        status(Some("canceled")).await;
        let runs =
            commonfabric_core_client::at(&base, Entity::Root, vec!["agentRuns".into()]).unwrap();
        let mut changes = owner.follow_list(&runs).await.unwrap();
        timeout(LIMIT, async {
            while changes.next().await.unwrap().is_empty() {}
        })
        .await
        .unwrap();
        let removed = call(
            &mut owner,
            request_view(addr, "remove-request"),
            request,
            92,
        )
        .await;
        assert_eq!(removed["status"], "committed", "{removed}");
        status(None).await;
        timeout(LIMIT, async {
            while !changes.next().await.unwrap().is_empty() {}
        })
        .await
        .unwrap();
        let history = owner
            .read_named(&notices, Read::request_history())
            .await
            .unwrap();
        let gone = request_row(&history).unwrap();
        assert_eq!(gone["requestId"], id);
        assert_eq!(gone["state"], "removed");
        assert!(!history.to_string().contains("Summarize"));
        let settled = owner.read(&run, Read::default()).await.unwrap();
        assert!(fields(&settled)["0"].is_string(), "{settled}");
        assert_eq!(fields(&settled)["1"], false, "{settled}");
        assert!(fields(&settled).contains_key("4"));
        let shown = owner.read(&view("shown"), Read::default()).await.unwrap();
        assert!(shown.to_string().contains("canceled"), "{shown}");
        drop((listed, stream, serving, worker, owner));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        return;
    }
    let mut outsider = connect(dir, addr, 4, 4, &[]).await;
    for (index, expected) in ["started", "reading", "working", "done"]
        .into_iter()
        .enumerate()
    {
        timeout(LIMIT, async {
            loop {
                let delivery = stream.next().await.unwrap();
                for edit in delivery.changes.into_values().flatten() {
                    let TypedEdit::Update(row) = edit else {
                        continue;
                    };
                    for field in row.fields {
                        let Some(V::Record(run)) = field.value else {
                            continue;
                        };
                        assert!(!run.contains_key(&0) && !run.contains_key(&4), "{run:?}");
                        let Some(V::Record(progress)) = run.get(&2) else {
                            continue;
                        };
                        let sequence = (index + 1).min(3);
                        if progress.get(&1) != Some(&V::Number(sequence as f64)) {
                            continue;
                        }
                        assert_eq!(
                            progress.get(&0),
                            Some(&V::Text(
                                if expected == "done" {
                                    "working"
                                } else {
                                    expected
                                }
                                .into()
                            ))
                        );

                        if expected != "done" {
                            assert_eq!(run.get(&1), Some(&V::Bool(true)));
                            return;
                        }
                        if let Some(V::Record(result)) = run.get(&3) {
                            assert_eq!(run.get(&1), Some(&V::Bool(false)));
                            assert_eq!(result.get(&0), Some(&V::Text("done".into())));
                            return;
                        }
                    }
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Missing {expected}"));
        if scenario == Scenario::Private {
            assert_withheld(&outsider, &run).await;
        }
        if expected != "done" {
            if index == 0 {
                let mut other = writes_openly(dir, addr, 3, 1).await;
                let late = call(
                    &mut other,
                    request_view(addr, "report-request"),
                    json!({"requestId":id,"message":"late"}),
                    76,
                )
                .await;
                assert_ne!(late["status"], "committed", "{late}");
            }
            if index == 0 && change {
                let saved = owner.read(&view("saved"), Read::default()).await.unwrap();
                assert!(saved.to_string().contains("acted"), "{saved}");
                if composed {
                    world.refused(2, "this turn holds no direct command");
                }
                let asked = String::from_utf8_lossy(&world.gateway.recorded()[0].body).into_owned();
                assert_eq!(
                    asked.contains("material to read"),
                    scenario == Scenario::OtherAuthor,
                    "{asked}"
                );
            }
            world
                .gateway
                .release(index + 1 + acts + usize::from(read_note));
        }
    }
    if scenario == Scenario::Private {
        // The list that can skip rows keeps this row private. An ordinary
        // list would disclose its presence to the other member.
        let own = owner.read(&view("visible"), Read::default()).await.unwrap();
        assert!(own.to_string().contains("private pepper"), "{own}");
        let denied = outsider
            .read(&view("visible"), Read::default())
            .await
            .unwrap_err();
        assert_eq!(
            denied
                .downcast_ref::<commonfabric_core_client::Failure>()
                .unwrap()
                .0["class"],
            "not-found",
            "{denied:?}"
        );
        let shared = owner.read(&view("shared"), Read::default()).await.unwrap();
        assert!(!shared.to_string().contains("private pepper"), "{shared}");
        // The server reports this refused append as a policy decision.
        world.refused(3, r#"\"class\":\"policy\""#);
    }
    if read_note {
        assert_eq!(
            world
                .gateway
                .recorded()
                .iter()
                .any(|entry| String::from_utf8_lossy(&entry.body).contains("private pepper")),
            scenario == Scenario::Private
        );
    }
    // The pattern's result type names the member `answer`. The words of the
    // type are the pattern's, so the model reads them in the prompt.
    for entry in world.gateway.recorded() {
        let view = read_request(WireFormat::Responses, &entry.body).unwrap();
        assert!(!view.instructions.unwrap_or_default().contains("answer"));
        for tool in &view.tools {
            assert!(!tool.parameters.to_string().contains("answer"), "{tool:?}");
        }
        let holders: Vec<_> = view
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Message { role, text, .. } if text.contains("\"answer\"") => {
                    Some(role.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(holders, ["user"], "{:?}", view.items);
    }
    if scenario != Scenario::Private {
        let mut other = outsider.read(&run, Read::default()).await.unwrap();
        let public = !per_user;
        assert_eq!(other.to_string().contains("done"), public, "{other}");
        assert_eq!(other.to_string().contains("working"), public, "{other}");
        if scenario == Scenario::PerUser {
            // The reply to a first read is built before the read sends this
            // person's own request, and delivered once that has settled.
            assert_eq!(fields(&other)["1"], true, "{other}");
            other = outsider.read(&run, Read::default()).await.unwrap();
        }
        if !public {
            // The request of this person waits for a harness of their own.
            assert_eq!(fields(&other)["1"], true, "{other}");
            let queue = worker.read(&requests, Read::default()).await.unwrap();
            assert_eq!(queue["rows"].as_array().unwrap().len(), 1, "{queue}");
        }
    }
    drop(outsider);
    if follow && scenario != Scenario::Private {
        let settled = owner.read(&view("saved"), Read::default()).await.unwrap();
        assert!(settled.to_string().contains("settled"), "{settled}");
    }
    let history = owner
        .read_named(&notices, Read::all_requests())
        .await
        .unwrap();
    assert!(history.to_string().contains("settled"), "{history}");
    assert!(!history.to_string().contains("Summarize"));
    if scenario != Scenario::NoHome {
        let runs =
            commonfabric_core_client::at(&base, Entity::Root, vec!["agentRuns".into()]).unwrap();
        let mut changes = owner.follow_handle(&runs, Read::default()).await.unwrap();
        // Read the name of the status. Its numeric union case belongs to
        // the installed version of Home.
        timeout(LIMIT, async {
            loop {
                changes.next().await.unwrap();
                let page = owner.read_named(&runs, Read::default()).await.unwrap();
                if let Some(run) = request_row(&page)
                    && run["status"] == "completed"
                {
                    assert_eq!(run["requestId"], id, "{run}");
                    return;
                }
            }
        })
        .await
        .unwrap();
    }
    drop(serving);
    if composed {
        check_acts(&world);
    }
    drop((worker, owner));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    if change {
        let store = Store::open(installed::path(dir, 10)).unwrap();
        let verb = plan
            .interface
            .verbs
            .iter()
            .find(|(_, v)| String::from_utf16(&v.name.current.to_utf16()).unwrap() == "send")
            .unwrap()
            .0
            .0;
        let target = commonfabric_core_store::events::EventTarget {
            instance: commonfabric_core_client::fixed(inputs["list"]["instance"].as_str().unwrap())
                .unwrap(),
            handler: verb,
            owning_row: None,
        }
        .encode();
        let events = logged(&store);
        let sent = events
            .iter()
            .filter(|e| e.target == target)
            .filter(|e| store.event_provenance(e.ingress).unwrap().is_some())
            .count();
        assert_eq!(sent, 1, "The events the run sent");
    }
}

/// The server accepts the local edit. No order reaches the endpoint.
fn check_acts(world: &World) {
    assert_eq!(world.endpoint.as_ref().unwrap().effects("place_order"), 0);
    let session: String = rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row("SELECT id FROM session", [], |row| row.get(0))
        .unwrap();
    let records = world.export_directory("records");
    let records = records.to_str().unwrap();
    let run = |name: &str, arguments: &[&str]| {
        let output = world.output(name, arguments);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        output.stdout
    };
    run("export", &["--session", &session, "--to", records]);
    let verified: Json = serde_json::from_slice(&run("audit", &[records])).unwrap();
    assert_eq!(verified["gaps"], json!([]), "{verified}");
    assert_eq!(verified["reduced_assurance"], false, "{verified}");
}

fn logged(store: &Store) -> Vec<commonfabric_core_store::log::LoggedEvent> {
    store
        .reader()
        .unwrap()
        .read(|s| {
            let head = s.image_positions()?;
            let mut events = vec![];
            for batch in 1..=head.batch {
                if let Some(log) =
                    commonfabric_core_store::log::read_batch(s, head.generation, batch)?
                {
                    events.extend(log.events);
                }
            }
            Ok(events)
        })
        .unwrap()
}

#[tokio::test]
async fn t_lang_30_task_keys_and_user_demand() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (plan, lineage) = install_work(
        dir,
        r#"import { pattern, once, handler, type Default, type PerUser, type PatternState } from "@commonfabric/pattern-language";
interface State {
 tasks:Default<{text:string}[],[]>;
 version:Default<number,0>;
 recorded:Default<string,"">;
 seen:PerUser<Default<string,"">>;
}
const edit=handler<{version:number},State>(({version},s)=>{
 if(s.tasks.length<2) s.tasks.push({text:s.tasks.length===0?"a":"b"});
 s.version=version;
});
const save=handler<{text:string},State>(({text},s)=>{s.recorded=s.recorded+text;});
const remove=handler<{},State>((_,s)=>{const row=s.tasks.at(0);if(row!==undefined)s.tasks.remove(row);});
const remember=handler<{text:string},State>(({text},s)=>{s.seen=s.seen+text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const rememberTask=remember(s);
 return {
   edit:edit(s),remove:remove(s),send,rememberTask,recorded:s.recorded,seen:s.seen,
   tasks:s.tasks.map(task=>once(send,{text:task.text},s.version)),
   mine:once<PerUser<boolean>>(rememberTask,s.version>0?{text:"x"}:undefined,s.version)
 };
});"#,
    );
    installed::writer(dir, 10, 4);
    installed::writer(dir, 10, 5);
    installed::writer(dir, 10, 6);
    installed::writer(dir, 10, 7);
    for issuer in [5, 6, 7] {
        installed::create(
            dir,
            issuer,
            &key(issuer),
            &commonfabric_core_server::directory::system::HOME_ROOT.plan,
        );
    }
    let (addr, stop, task) = installed::serve(dir).await;
    let mut ana = connect(dir, addr, 1, 1, &[]).await;
    let mut ben = connect(dir, addr, 4, 4, &[]).await;
    let base = address(addr, [0; 32], "tasks");
    let view =
        |name: &str| commonfabric_core_client::at(&base, Entity::Root, vec![name.into()]).unwrap();
    let instantiate =
        commonfabric_core_client::at(&base, Entity::SpaceInstance, vec!["instantiate".into()])
            .unwrap();
    let result = call(
        &mut ana,
        instantiate,
        json!({"lineage":lineage,"bindings":{},"root":true}),
        21,
    )
    .await;
    assert_eq!(result["status"], "committed", "{result}");
    for (n, version) in [(22, 1), (23, 1), (24, 1), (25, 2)] {
        let result = call(&mut ana, view("edit"), json!({"version":version}), n).await;
        assert_eq!(result["status"], "committed", "{result}");
        let records = ana.read(&view("recorded"), Read::default()).await.unwrap();
        let text = records["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|e| e["fields"].as_object())
            .unwrap()
            .values()
            .next()
            .unwrap()
            .as_str()
            .unwrap();
        for letter in ['a', 'b'] {
            let expected = if n == 22 && letter == 'b' { 0 } else { version };
            assert_eq!(text.matches(letter).count(), expected, "{records}");
        }
        let own = ana.read(&view("mine"), Read::default()).await.unwrap();
        assert_eq!(fields(&own)["2"], true, "{own}");
    }
    let mut delegate = connect(dir, addr, 3, 5, &[5]).await;
    delegate.read(&view("mine"), Read::default()).await.unwrap();
    let mut cy = connect(dir, addr, 5, 5, &[]).await;
    let bounded = cy.read(&view("seen"), Read::default()).await.unwrap();
    assert!(
        !bounded.to_string().contains("\"x\""),
        "bounded issue wrote public data: {bounded}"
    );
    drop((delegate, cy));
    let mut restricted = scoped(
        dir,
        addr,
        2,
        6,
        None,
        Scope {
            verbs: commonfabric_core_identity::Covered::Only(vec![(
                plan.header.lineage.0,
                "edit".into(),
            )]),
            ..Scope::ALL
        },
    )
    .await;
    restricted
        .read(&view("mine"), Read::default())
        .await
        .unwrap();
    // The list of verbs does not hold for what the pattern sends (IDENT-14).
    let mut reader = connect(dir, addr, 6, 6, &[]).await;
    for _ in 0..2 {
        let done = reader.read(&view("mine"), Read::default()).await.unwrap();
        assert_eq!(fields(&done)["2"], true, "{done}");
        let seen = reader.read(&view("seen"), Read::default()).await.unwrap();
        assert!(seen.to_string().contains("\"x\""), "{seen}");
    }
    drop((reader, restricted));
    // A person who may write reads through a session that may only read. The
    // pattern sends nothing because of it (VIEW-90).
    let limits = Scope {
        role: Role::Reader,
        ..Scope::ALL
    };
    let mut capped = scoped(dir, addr, 2, 7, None, limits).await;
    for _ in 0..2 {
        let own = capped.read(&view("mine"), Read::default()).await.unwrap();
        assert_ne!(fields(&own).get("2"), Some(&json!(true)), "{own}");
        let seen = capped.read(&view("seen"), Read::default()).await.unwrap();
        assert!(!seen.to_string().contains("\"x\""), "{seen}");
    }
    drop(capped);
    let first = ben.read(&view("mine"), Read::default()).await.unwrap();
    assert_eq!(fields(&first)["1"], true, "{first}");
    let again = ben.read(&view("mine"), Read::default()).await.unwrap();
    assert_eq!(fields(&again)["2"], true, "{again}");
    for (user, want) in [(&mut ana, "xx"), (&mut ben, "x")] {
        let seen = user.read(&view("seen"), Read::default()).await.unwrap();
        assert!(
            seen["edits"].as_array().unwrap().iter().any(|e| e["fields"]
                .as_object()
                .is_some_and(|f| f.values().any(|s| s == want))),
            "{seen}"
        );
    }
    let removed = call(&mut ana, view("remove"), json!({}), 32).await;
    assert_eq!(removed["status"], "committed", "{removed}");
    drop((ana, ben));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let mut store = Store::open(installed::path(dir, 10)).unwrap();
    let events = logged(&store);
    let person = installed::id(7);
    assert!(events.iter().all(|event| event.principal != person));
    for (issuer, signer) in [(5, 3), (6, 2)] {
        let writes = events
            .iter()
            .filter(|e| e.principal == installed::id(issuer))
            .filter_map(|e| store.event_provenance(e.ingress).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1, "one marker event per reader");
        assert_eq!(writes[0].delegate, PrincipalId(installed::id(signer)));
    }
    let marker = plan
        .rules
        .iter()
        .find(|(_, r)| {
            matches!(
                r.principal,
                RulePrincipal::Writer {
                    scope: commonfabric_core_ir::plan::Scope::PerSpace,
                    ..
                }
            )
        })
        .unwrap()
        .0;
    let relation = commonfabric_core_store::schema::RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(marker.0),
    };
    let removed = store
        .reader()
        .unwrap()
        .read(|s| {
            assert_eq!(
                s.scan_relation(relation)?.len(),
                2,
                "removing one task removes both of its markers"
            );
            Ok(s.image_positions()?.batch)
        })
        .unwrap();
    let mut admission =
        commonfabric_core_store::events::EventAdmission::open(store, Default::default(), 0, |_| {
            Ok(())
        })
        .unwrap();
    let next = admission
        .reserve_internal(
            principal(),
            commonfabric_core_store::events::EventTarget {
                instance: [0; 32],
                handler: 0,
                owning_row: None,
            },
        )
        .unwrap();
    store = admission.into_store();
    let restored = commonfabric_core_store::history::undo(
        &mut store,
        removed,
        commonfabric_core_store::history::Input {
            actor: principal(),
            ingress: next.ingress(),
            now_ms: commonfabric_core_client::now() as i64,
            plan_hash: executable_hash(&plan).unwrap().0,
        },
    )
    .unwrap();
    assert!(restored.skipped.is_empty());
    store
        .reader()
        .unwrap()
        .read(|s| {
            let rows = s.scan_relation(relation)?;
            assert_eq!(rows.len(), 4);
            let owners = rows
                .iter()
                .map(|r| r.owner)
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(owners.len(), 2, "one owner per task");
            let head = s.image_positions()?;
            let replay = commonfabric_core_store::log::rebuild_at_batch(
                s,
                head.generation,
                head.batch,
                &[relation],
            )?;
            assert_eq!(replay[&relation].len(), rows.len());
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn t_view_27_restart_drains_pending_writer_before_first_read() {
    use commonfabric_core_store::{
        events::{EventAdmission, EventTarget, pending_internal},
        log::EventOutcome,
        sequencer::{EventOverlay, OverlayView, QueuedEvent, RuleFiring, Sequencer},
    };
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (plan, lineage) = install_work(
        dir,
        r#"import {pattern,once,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {saved:Default<string,"">}
const save=handler<{text:string},State>(({text},s)=>{s.saved=s.saved+text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {send,saved:s.saved,fired:once(send,{text:"x"})};
});"#,
    );
    let (addr, stop, task) = installed::serve(dir).await;
    let mut owner = connect(dir, addr, 1, 1, &[]).await;
    let base = address(addr, [0; 32], "saved");
    let instantiate =
        commonfabric_core_client::at(&base, Entity::SpaceInstance, vec!["instantiate".into()])
            .unwrap();
    let creation = call(
        &mut owner,
        instantiate,
        json!({"lineage":lineage,"bindings":{},"root":true}),
        11,
    )
    .await;
    assert_eq!(creation["status"], "committed", "{creation}");
    drop(owner);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let store = Store::open(installed::path(dir, 10)).unwrap();
    let actor = principal();
    let instance = *store
        .reader()
        .unwrap()
        .read(|s| s.root_instance())
        .unwrap()
        .unwrap()
        .id
        .as_bytes();
    let hash = executable_hash(&plan).unwrap().0;
    let mut admission = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
    let target = EventTarget {
        instance,
        handler: u32::MAX - 4,
        owning_row: Some(hash),
    };
    let cause = admission
        .reserve_internal(
            actor,
            EventTarget {
                instance,
                handler: 0,
                owning_row: None,
            },
        )
        .unwrap();
    let pending = admission.reserve_internal(actor, target).unwrap();
    let mut store = admission.into_store();
    let now = commonfabric_core_client::now() as i64;
    let event = QueuedEvent {
        ingress: cause.ingress(),
        principal: actor.0,
        target: cause.target().encode(),
        retry_key: None,
        plan_hash: hash,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: now,
        random_seed: [0; 32],
        provenance: None,
    };
    Sequencer::open(&mut store, Default::default())
        .unwrap()
        .submit(
            vec![event],
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.rule_firings.push(RuleFiring {
                    source_ingress: event.ingress,
                    rule: target.handler,
                    ingress: pending.ingress(),
                    principal: actor.0,
                    target: target.encode(),
                });
                Ok(overlay)
            },
            commonfabric_core_store::sequencer::BatchOptions {
                coarse_time_ms: now,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(pending_internal)
            .unwrap()
            .len(),
        1
    );
    store.park().unwrap();
    for _ in 0..2 {
        let (addr, stop, task) = installed::serve(dir).await;
        let mut owner = connect(dir, addr, 1, 1, &[]).await;
        let saved = owner
            .read(&address(addr, instance, "saved"), Read::default())
            .await
            .unwrap();
        assert!(saved.to_string().contains("\"x\""), "{saved}");
        drop(owner);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let store = Store::open(installed::path(dir, 10)).unwrap();
        assert!(
            store
                .reader()
                .unwrap()
                .read(pending_internal)
                .unwrap()
                .is_empty()
        );
        store.park().unwrap();
    }
}
