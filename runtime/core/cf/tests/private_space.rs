//! A provider's session in a space that not everyone can read. What the space
//! governs because it has no label (D38) carries the space's readers, and
//! what the session writes keeps only the floor that is left (IDENT-26).
//! A space of the actual server decides what each session is shown.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../server/tests/support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "../../server/tests/support/request_queue.rs"]
mod request_queue;

use std::{fs, net::SocketAddr, sync::Arc};

use commonfabric_core_address::{Address, Authority, Entity, parse_lenient};
use commonfabric_core_client::{self as client, Client, Credentials, Journal, Read};
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_kernel::Atom;
use harness_fabric::{Fabric, Settings, floor};
use harness_loop::{BoxFuture, Call, Canceled, Fault, Files, Opening, Progress, Provider};
use harness_records::{
    CallContext, Class, Digest, Disposition, EffectClass, FileRef, Label, Profile, ProviderSource,
    Referent, SecretDigest, SnapshotProfile, Timestamp, ToolName, ToolOutcome,
};
use request_queue::{install_work, key};
use serde_json::{Map, Value, json};
use tokio::{sync::oneshot, task::JoinHandle};

const SOURCE: &str = r#"import { pattern, handler, type Confidential, type CurrentPrincipal, type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
interface Secret { text: Confidential<string,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]> }
interface Item { title:string; }
interface State { items:Default<Item[],[]>; note:Default<string,"">; secrets:PerUser<Default<Secret[],[]>>; }
const save=handler<{text:string},State>(({text},s)=>{s.note=text;});
const add=handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
const hide=handler<{text:string},State>(({text},s)=>{s.secrets.push({text});});
export const Work=pattern((s:PatternState<State>)=>({
 note:s.note, titles:s.items.map(i=>i.title), add:add(s), save:save(s), hide:hide(s), secrets:s.secrets.map(n=>({text:n.text}))
}));"#;

/// Person 1 owns space 10. Person 4 can also write to it. Key 2 is person 1's
/// agent.
struct Office {
    dir: tempfile::TempDir,
    addr: SocketAddr,
    lineage: String,
    stop: oneshot::Sender<()>,
    task: JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl Office {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (_, lineage) = install_work(dir.path(), SOURCE);
        installed::writer(dir.path(), 10, 4);
        request_queue::home(dir.path());
        let link = Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            client::now() - 1000,
            Some(client::now() + 600_000),
        )
        .unwrap();
        fs::write(dir.path().join("agent"), [2; 32]).unwrap();
        fs::write(dir.path().join("link"), link.encode().unwrap()).unwrap();
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let office = Self {
            dir,
            addr,
            lineage,
            stop,
            task,
        };
        let mut owner = office.person(1).await;
        let args = json!({"lineage":office.lineage,"bindings":{},"root":true});
        let space = office.at(Entity::SpaceInstance, "instantiate");
        for (n, verb, args) in [
            (1, space, args),
            (2, office.view("save"), json!({"text":"salary list"})),
            (3, office.view("hide"), json!({"text":"private pepper"})),
        ] {
            let made = owner
                .call(&verb, args, [n; 32], &mut |_| Ok(false))
                .await
                .unwrap();
            assert_eq!(made["status"], "committed", "{made}");
        }
        office
    }

    fn at(&self, entity: Entity, name: &str) -> Address {
        let authority = Authority::new("127.0.0.1", Some(self.addr.port())).unwrap();
        let tokens = if name.is_empty() {
            vec![]
        } else {
            vec![name.into()]
        };
        Address::new(
            authority,
            Some(key(10).did().to_string()),
            Some(entity),
            tokens,
        )
        .unwrap()
    }

    fn view(&self, name: &str) -> Address {
        self.at(Entity::Root, name)
    }

    /// A session of person `n` with no delegation.
    async fn person(&self, n: u8) -> Client {
        Client::connect(
            &format!("ws://{}", self.addr),
            Arc::new(Credentials {
                signer: key(n),
                chain: vec![],
                scope: None,
                deployment: Some(key(99).did().clone()),
            }),
            Journal(self.dir.path().join(format!("person-{n}"))),
            None,
        )
        .await
        .unwrap()
    }

    async fn note(&self, n: u8) -> String {
        let mut person = self.person(n).await;
        let note = person.read(&self.view("note"), Read::default()).await;
        note.unwrap().to_string()
    }

    /// The provider settings of person 1's agent.
    fn settings(&self) -> Map<String, Value> {
        let path = self.dir.path();
        let settings = json!({
            "target":self.view("").to_string(),"identity":path.join("agent"),
            "delegation":[path.join("link")],"deployment":key(99).did().as_str(),
            "journal":path.join("journal"),
        });
        settings.as_object().unwrap().clone()
    }

    async fn open(&self, ceiling: Label) -> Result<Agent, Fault> {
        let mut profile: Profile = harness_kit::scenario::kit_base_profile().unwrap();
        profile.ceiling = ceiling;
        profile.providers = serde_json::from_value(json!([{
            "name":"work","trust":"mediator","mediator":"server","required":true,
            "tools":["note","save"],
            "source":{"built_in":{"provider":"fabric","settings":self.settings()}},
        }]))
        .unwrap();
        let profile: SnapshotProfile =
            profile.map_secrets(|_| -> SecretDigest { unreachable!("no secret is configured") });
        let entry = &profile.providers[0];
        let ProviderSource::BuiltIn { settings, .. } = &entry.source else {
            unreachable!()
        };
        let provider = Fabric::new(settings)?;
        let context = CallContext {
            call: "call_0".into(),
            session: "session_1".into(),
            run: "run_1".into(),
            ceiling: profile.ceiling.clone(),
            conversation: Label::default(),
            evidence: vec![],
            delegate: None,
            deadline: Timestamp(client::now() + 60_000),
        };
        let tools = provider
            .open(Opening {
                entry,
                profile: &profile,
                session: &context.session,
                workspace: "/workspace",
                parent: None,
                hops: 0,
            })
            .await?;
        Ok(Agent {
            provider,
            context,
            calls: 0,
            tools: tools
                .into_iter()
                .map(|tool| (tool.descriptor.name.to_string(), tool.label))
                .collect(),
        })
    }

    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

struct Unused;

impl Files for Unused {
    fn put(&self, _: Vec<u8>, _: Option<String>) -> BoxFuture<'_, Result<FileRef, Fault>> {
        unreachable!()
    }

    fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
        unreachable!()
    }
}

impl Progress for Unused {
    fn report(&self, _: &str) {}
}

/// An open provider, and the conversation that calls it.
struct Agent {
    provider: Fabric,
    context: CallContext,
    calls: u32,
    tools: Vec<(String, Option<Label>)>,
}

impl Agent {
    /// Calls `tool`, with each of `named` at its position in the input.
    async fn call(&mut self, tool: &str, input: Value, named: &[(&str, &Address)]) -> ToolOutcome {
        self.calls += 1;
        self.context.call = format!("call_{}", self.calls).into();
        self.repeat(tool, input, named).await
    }

    /// Makes the call that was made last again, under its identifier.
    async fn repeat(&self, tool: &str, input: Value, named: &[(&str, &Address)]) -> ToolOutcome {
        let references: Vec<_> = named
            .iter()
            .map(|(pointer, address)| harness_loop::Reference {
                pointer: (*pointer).into(),
                referent: Referent {
                    identity: address.to_string(),
                    kind: "instance".into(),
                    space: None,
                    label: Some(Label::default()),
                    shape: String::new(),
                },
                held: None,
            })
            .collect();
        let tool = ToolName::new(tool).unwrap();
        let call = Call {
            observations: None,
            ifc: None,
            context: &self.context,
            tool: &tool,
            input: &input,
            references: &references,
            canceled: &Canceled::new(),
            files: &Unused,
            progress: &Unused,
        };
        self.provider.invoke(call).await.unwrap()
    }

    /// Adds what an outcome holds to the conversation, as the loop does.
    fn hear(&mut self, out: &ToolOutcome) {
        let heard = out.label.as_ref().unwrap();
        self.context
            .conversation
            .0
            .confidentiality
            .extend(heard.0.confidentiality.clone());
    }
}

fn person(n: u8) -> Label {
    let mut label = Label::default();
    let user = Atom::User(key(n).did().to_string());
    label.0.confidentiality.push(vec![user]);
    label
}

/// Whether `label` has a clause that marks what a space governs.
fn names_space(label: &Label) -> bool {
    let mut clauses = label.0.confidentiality.iter().flatten();
    clauses.any(|atom| matches!(atom, Atom::SpaceReader { .. }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_ceiling_is_told_which_setting_admits_a_private_space() {
    let office = Office::start().await;
    let Err(fault) = office.open(Label::default()).await else {
        panic!("a session with a public ceiling opened a private space")
    };
    assert_eq!(fault.class, Class::configuration());
    assert!(fault.message.contains("not everyone can read"), "{fault:?}");
    office.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_space_governs_can_be_written_back_with_no_floor() {
    let office = Office::start().await;
    let mut agent = office.open(person(1)).await.unwrap();
    assert!(agent.provider.health().await.reachable);
    // Which exports there are is governed by the space too.
    let (_, label) = agent.tools.iter().find(|(name, _)| name == "note").unwrap();
    assert!(names_space(label.as_ref().unwrap()));

    let read = agent.call("note", json!({}), &[]).await;
    assert_eq!(read.disposition, Disposition::Ok, "{read:?}");
    let label = read.label.as_ref().unwrap();
    assert!(names_space(label), "{label:?}");
    assert!(floor(label, &office.view("")).unwrap().is_public());
    agent.hear(&read);

    let input = json!({"text":"shared draft"});
    let saved = agent.call("save", input.clone(), &[]).await;
    assert_eq!(saved.disposition, Disposition::Ok, "{saved:?}");
    assert!(office.note(4).await.contains("shared draft"));
    // The journal answers for a call that was sent before.
    let again = agent.repeat("save", input, &[]).await;
    assert_eq!(again.disposition, Disposition::Ok, "{again:?}");

    agent.provider.close().await;
    assert!(!agent.provider.health().await.reachable);
    office.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_personal_value_keeps_its_floor_in_what_is_written_after_it() {
    let office = Office::start().await;
    let mut agent = office.open(person(1)).await.unwrap();
    let read = agent.call("secrets", json!({}), &[]).await;
    assert_eq!(read.disposition, Disposition::Ok, "{read:?}");
    let label = read.label.as_ref().unwrap();
    assert!(!floor(label, &office.view("")).unwrap().is_public());
    agent.hear(&read);
    let saved = agent
        .call("save", json!({"text":"private pepper"}), &[])
        .await;
    assert!(
        matches!(saved.disposition, Disposition::Refused { .. }),
        "{saved:?}"
    );
    assert!(office.note(4).await.contains("salary list"));
    office.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_described_instance_of_a_private_space_is_called_and_managed() {
    let office = Office::start().await;
    let mut agent = office.open(person(1)).await.unwrap();
    let another = json!({"lineage":office.lineage,"bindings":{},"root":false});
    let mut owner = office.person(1).await;
    let made = office.at(Entity::SpaceInstance, "instantiate");
    let made = owner
        .call(&made, another.clone(), [4; 32], &mut |_| Ok(false))
        .await
        .unwrap();
    assert_eq!(made["status"], "committed", "{made}");
    let copy = client::fixed(made["result"].as_str().unwrap()).unwrap();
    let copy = office.at(Entity::Row(copy), "");

    let on = [("/instance", &copy)];
    let named = json!({"instance":copy.to_string()});
    let described = agent.call("fabric_describe", named.clone(), &on).await;
    assert_eq!(described.disposition, Disposition::Ok, "{described:?}");
    assert!(names_space(described.label.as_ref().unwrap()));

    let tool = ToolName::new("fabric_call").unwrap();
    let mut input = named.clone();
    input["verb"] = json!("save");
    input["args"] = json!({"text":"in the copy"});
    // The description tells that the verb changes only what the space holds.
    assert_eq!(
        agent.provider.effect_of(&tool, &input),
        EffectClass::Change,
        "{described:?}"
    );
    let called = agent.call("fabric_call", input, &on).await;
    assert_eq!(called.disposition, Disposition::Ok, "{called:?}");
    let note = client::at(&copy, copy.entity().unwrap().clone(), vec!["note".into()]).unwrap();
    let mut other = office.person(4).await;
    let note = other.read(&note, Read::default()).await.unwrap();
    assert!(note.to_string().contains("in the copy"), "{note}");

    // The agent makes an instance within its own ceiling, and removes it.
    let made = agent.call("fabric_instantiate", another, &[]).await;
    assert_eq!(made.disposition, Disposition::Ok, "{made:?}");
    let [own] = made.referents.as_slice() else {
        panic!("{made:?}")
    };
    let own = parse_lenient(&own.identity, None).unwrap();
    let named = json!({"instance":own.to_string()});
    let removed = agent
        .call("fabric_remove", named, &[("/instance", &own)])
        .await;
    assert_eq!(removed.disposition, Disposition::Ok, "{removed:?}");
    drop((owner, other));
    office.stop().await;
}

/// A queue's session reads what its space governs, and is told that label.
/// Only a person's own ceiling needs no second session.
#[tokio::test(flavor = "multi_thread")]
async fn a_queue_session_learns_the_label_of_a_private_space() {
    let office = Office::start().await;
    let settings: Settings = serde_json::from_value(Value::Object(office.settings())).unwrap();
    let target = office.view("");
    for (n, name, ceiling) in [(8, "person", person(1)), (9, "public", Label::default())] {
        let (mut session, governed) = settings
            .connect_queue(&ceiling, name, &target)
            .await
            .unwrap();
        assert!(names_space(&governed), "{name}: {governed:?}");
        assert_eq!(session.governed().await.unwrap(), governed);
        let note = session
            .client
            .read(&office.view("note"), Read::default())
            .await
            .unwrap();
        assert!(note.to_string().contains("salary list"), "{name}: {note}");
        let args = json!({"text":format!("written by {name}")});
        let saved = session
            .client
            .call(&office.view("save"), args, [n; 32], &mut |_| Ok(false))
            .await
            .unwrap();
        // What a public ceiling writes has no floor, and the note takes it.
        let committed = saved["status"] == "committed";
        assert_eq!(committed, name == "public", "{name}: {saved}");
    }
    assert!(office.note(4).await.contains("written by public"));
    office.stop().await;
}
