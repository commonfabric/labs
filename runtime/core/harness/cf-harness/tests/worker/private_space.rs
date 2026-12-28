//! An agent in a space that not everyone can read. What the space governs
//! because it has no label (D38) reaches the harness with the space's readers
//! on it, from an instance of a real directory.

use super::*;
use commonfabric_core_client as client;
use harness_records::SessionId;

const SOURCE: &str = r#"import { pattern, handler, type Confidential, type CurrentPrincipal, type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
interface Secret { text: Confidential<string,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]> }
interface Item { title:string; }
interface State { items:Default<Item[],[]>; note:Default<string,"">; secrets:PerUser<Default<Secret[],[]>>; }
const save=handler<{text:string},State>(({text},s)=>{s.note=text;});
const add=handler<{text:string},State>(({text},s)=>{s.items.push({title:text});});
const rename=handler<{item:Item},State>(({item})=>{item.title="renamed";});
const hide=handler<{text:string},State>(({text},s)=>{s.secrets.push({text});});
export const Work=pattern((s:PatternState<State>)=>({
 note:s.note, items:s.items, titles:s.items.map(i=>i.title), add:add(s), rename:rename(s), save:save(s), hide:hide(s), secrets:s.secrets.map(n=>({text:n.text}))
}));"#;

/// Person 1 owns space 10. Person 4 can also write to it. Key 2 is person 1's
/// agent.
struct Office {
    dir: tempfile::TempDir,
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
    owner: Client,
}

impl Office {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (_, lineage) = install_work(dir.path(), SOURCE);
        installed::writer(dir.path(), 10, 4);
        installed::create(
            dir.path(),
            1,
            &key(1),
            &commonfabric_core_server::directory::system::HOME_ROOT.plan,
        );
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let mut owner = connect(dir.path(), addr, 1, 1, &[]).await;
        let instantiate = commonfabric_core_client::at(
            &address(addr, [0; 32], "note"),
            Entity::SpaceInstance,
            vec!["instantiate".into()],
        )
        .unwrap();
        let args = json!({"lineage":lineage,"bindings":{},"root":true});
        let made = call(&mut owner, instantiate, args, 1).await;
        assert_eq!(made["status"], "committed", "{made}");
        let mut office = Self {
            dir,
            addr,
            stop,
            task,
            owner,
        };
        for (n, verb, text) in [
            (2, "save", "salary list"),
            (3, "hide", "private pepper"),
            (4, "add", "first"),
        ] {
            let view = office.view(verb);
            let done = call(&mut office.owner, view, json!({"text":text}), n).await;
            assert_eq!(done["status"], "committed", "{done}");
        }
        office
    }

    fn view(&self, name: &str) -> Address {
        let base = address(self.addr, [0; 32], name);
        commonfabric_core_client::at(&base, Entity::Root, vec![name.into()]).unwrap()
    }

    /// The profile's change for an agent of person 1 with the ceiling
    /// `readers`.
    fn profile(&self, readers: &[u8]) -> Json {
        let now = commonfabric_core_client::now();
        let link = Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            now - 1000,
            Some(now + 600_000),
        )
        .unwrap();
        let path = self.dir.path();
        fs::write(path.join("agent"), [2; 32]).unwrap();
        fs::write(path.join("link"), link.encode().unwrap()).unwrap();
        let target =
            commonfabric_core_client::at(&self.view("note"), Entity::Root, vec![]).unwrap();
        json!({
            "ceiling": ceiling(readers),
            "providers": [{"name":"work","trust":"mediator","mediator":"server","required":true,
                "tools":["note","save","secrets"],
                "source":{"built_in":{"provider":"fabric","settings":{
                    "target":target.to_string(),"identity":path.join("agent"),
                    "delegation":[path.join("link")],"deployment":key(99).did().as_str(),
                    "journal":path.join("tool-journal")}}}}],
        })
    }

    /// What person `n` reads in the view `name`.
    async fn read(&self, n: u8, name: &str) -> String {
        let mut client = connect(self.dir.path(), self.addr, n, n, &[]).await;
        let read = client.read(&self.view(name), Read::default()).await;
        read.unwrap().to_string()
    }

    async fn stop(self) {
        drop(self.owner);
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

fn ceiling(readers: &[u8]) -> Label {
    Label {
        confidentiality: readers
            .iter()
            .map(|&n| vec![Atom::User(key(n).did().to_string())])
            .collect(),
        ..Default::default()
    }
}

/// Runs one turn and returns its events.
fn turn(steps: Vec<Json>, profile: Json) -> (World, Vec<Json>) {
    let world = World::new(steps, profile);
    let mut serving = world.serve();
    let control = &mut serving.client;
    let session: SessionId = control.open(None).unwrap().session;
    control.order(&session, "Update the note.").unwrap();
    control.after_runs(&session, 1);
    // Only an export carries the labels.
    let export = control.export(&session, &world.export_directory("turn"));
    let events = String::from_utf8_lossy(&export["events.jsonl"])
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    drop(serving);
    (world, events)
}

fn states(events: &[Json]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| {
            e.pointer("/body/record/outcome/disposition/state")?
                .as_str()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlabeled_value_of_a_private_space_carries_its_readers() {
    let office = Office::start().await;
    let profile = office.profile(&[1]);
    let steps = vec![calls("note", json!({})), says("Done.")];
    let (world, events) = tokio::task::block_in_place(|| turn(steps, profile));
    assert_eq!(states(&events), ["ok"], "{events:#?}");
    let sent = world.gateway.recorded();
    assert!(String::from_utf8_lossy(&sent[1].body).contains("salary list"));
    let ended = events.iter().find(|e| e["kind"] == "run-completed");
    let label = &ended.unwrap()["labels"]["conversation"];
    // The clause names the space's readers. The person alone could not be
    // told from a value whose own label names them.
    let clauses = label["confidentiality"].as_array().unwrap();
    assert_eq!(clauses.len(), 1, "{label}");
    let named = clauses[0].to_string();
    assert!(named.contains(key(1).did().as_str()), "{label}");
    assert!(named.contains("space_reader"), "{label}");
    assert!(office.read(1, "note").await.contains("salary list"));
    office.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_of_what_the_space_governs_stays_readable_by_its_members() {
    let office = Office::start().await;
    let profile = office.profile(&[1]);
    let steps = vec![
        calls("note", json!({})),
        calls("save", json!({"text":"shared draft"})),
        says("Done."),
    ];
    let (_, events) = tokio::task::block_in_place(|| turn(steps, profile));
    assert_eq!(states(&events), ["ok", "ok"], "{events:#?}");
    for person in [1, 4] {
        let note = office.read(person, "note").await;
        assert!(note.contains("shared draft"), "{person}: {note}");
    }
    office.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_after_a_personal_read_reaches_no_other_member() {
    let office = Office::start().await;
    let profile = office.profile(&[1]);
    let steps = vec![
        calls("secrets", json!({})),
        calls("save", json!({"text":"private pepper"})),
        says("Done."),
    ];
    let (world, events) = tokio::task::block_in_place(|| turn(steps, profile));
    let sent = world.gateway.recorded();
    assert!(String::from_utf8_lossy(&sent[1].body).contains("private pepper"));
    assert_eq!(states(&events), ["ok", "refused"], "{events:#?}");
    let note = office.read(4, "note").await;
    assert!(note.contains("salary list"), "{note}");
    office.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_ceiling_opens_no_session_in_a_private_space() {
    let office = Office::start().await;
    let profile = office.profile(&[]);
    tokio::task::block_in_place(|| {
        let world = World::new(vec![says("Done.")], profile);
        let mut serving = world.serve();
        let error = serving.client.open(None).unwrap_err();
        assert!(error.message.contains("not everyone can read"), "{error:?}");
        assert!(world.gateway.recorded().is_empty());
    });
    office.stop().await;
}

/// The session that sends a write into a private space is shown nothing of it.
/// The reading session learns the outcome.
#[tokio::test]
async fn a_public_bound_writes_through_a_session_that_reads() {
    let office = Office::start().await;
    let path = office.dir.path();
    let mut client = writes_openly(path, office.addr, 2, 1).await;
    let items = client
        .read(&office.view("items"), Read::default())
        .await
        .unwrap()
        .to_string();
    let args = json!({"text":"second"});
    let added = call(&mut client, office.view("add"), args, 50).await;
    assert_eq!(added["status"], "committed", "{added}");
    let shown = office.read(4, "titles").await;
    assert!(shown.contains("second"), "{shown}");

    // A reference has to have been sent to the session that passes it.
    let row = items.rsplit_once("cfrow1:").unwrap().1;
    let row = client::at(
        &office.view("items"),
        Entity::Row(client::fixed(&row[..64]).unwrap()),
        vec![],
    )
    .unwrap();
    let args = json!({"item":row.to_string()});
    let passed = call(&mut client, office.view("rename"), args, 51).await;
    assert_ne!(passed["status"], "committed", "{passed}");

    let mut alone = connect(path, office.addr, 2, 1, &[]).await;
    let hidden = alone.read(&office.view("items"), Read::default()).await;
    assert!(hidden.is_err(), "{hidden:?}");
    drop((client, alone));
    office.stop().await;
}
