//! Opens real browser sessions and checks which directory owns each demand.

use super::*;
use crate::{
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    directory::Directory,
    exec_core::fixture,
    protocol::{EventMessage, FirstMessage, SubscribeMessage, ViewWindow},
};
use commonfabric_core_client::{
    Address, Client, Condition, Credentials, Entity, Journal, Save, SourceBundle, at,
    parse_lenient,
    releases::{Apply, Audience, Mode, Publish, Settings, Source},
    space,
};
use commonfabric_core_compiler::PlanLock;
use futures_util::SinkExt;
use serde_json::json;
use socket::key;
use tokio_tungstenite::tungstenite::Message;

#[path = "first_drawing.rs"]
mod first_drawing;
#[allow(dead_code)]
#[expect(
    clippy::duplicate_mod,
    reason = "Shares the loopback browser protocol with the directory tests"
)]
#[path = "socket.rs"]
mod socket;

const PAGE: &str = r#"
import {pattern,handler,type PatternState,UI} from "@commonfabric/pattern-language";
type State = { title:string };
const change = handler<{},State>((_,s)=>{s.title="changed";});
export const Page = pattern((s:PatternState<State>)=>({
  [UI]: <button onClick={change(s)}>{s.title}</button>
}));
"#;
const SCOPED: &str = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,type PerSession,type Text,UI} from "@commonfabric/pattern-language";
type Item = {name:string;selected:PerUser<Default<boolean,false>>;open:PerSession<Default<boolean,false>>;
  note:PerUser<Default<string,"nothing">>;draft:PerSession<Default<string,"nothing">>;
  body:PerUser<Default<Text,"nothing">>;sketch:PerSession<Default<Text,"nothing">>};
type State = {title:string;items:Default<Item[],[]>};
const change = handler<{},State>((_,s)=>{
  s.items.push({name:"item"});
  for (const item of s.items) {
    item.selected=true;
    item.open=true;
    for (const text of ["private", "private text"]) {
      item.note=text;
      item.draft=text;
      item.body=text;
      item.sketch=text;
    }
  }
});
export const Page = pattern((s:PatternState<State>)=>({
  [UI]: <section><button onClick={change(s)}>{s.title}</button>
    {s.items.map(item=><p>{item.open?"changed":item.selected?"selected":"clear"}</p>)}</section>
}));
"#;

/// The handler gives both rows their scoped fields with the row itself. Those of
/// the second row are the defaults.
const PUSHED: &str = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,type PerSession,type Text,UI} from "@commonfabric/pattern-language";
type Item = {name:string;selected:PerUser<Default<boolean,false>>;open:PerSession<Default<boolean,false>>;
  note:PerUser<Default<string,"nothing">>;draft:PerSession<Default<string,"nothing">>;
  body:PerUser<Default<Text,"nothing">>;sketch:PerSession<Default<Text,"nothing">>};
type State = {title:string;items:Default<Item[],[]>};
const change = handler<{},State>((_,s)=>{
  for (const on of [true,false]) {
    const text = on ? "private" : "nothing";
    s.items.push({name:"item", selected:on, open:on, note:text, draft:text});
  }
});
export const Page = pattern((s:PatternState<State>)=>({
  [UI]: <section><button onClick={change(s)}>{s.title}</button>
    {s.items.map(item=><p>{item.open?"changed":item.selected?"selected":"clear"}</p>)}</section>
}));
"#;

/// No field with a scope has a default, so the shared row holds none of them, not
/// even the required ones. The person and the session remove one value each.
const OPTIONAL: &str = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,type PerSession,UI} from "@commonfabric/pattern-language";
type Item = {name:string;selected?:PerUser<boolean>;open?:PerSession<boolean>;
  note:PerUser<string>;draft:PerSession<string>;old?:PerUser<string>;gone?:PerSession<string>};
type State = {title:string;items:Default<Item[],[]>};
const change = handler<{},State>((_,s)=>{
  s.items.push({name:"item",note:"private",draft:"private",old:"private",gone:"private"});
  for (const item of s.items) {
    item.selected=true;
    item.open=true;
    item.old=undefined;
    item.gone=undefined;
  }
});
export const Page = pattern((s:PatternState<State>)=>({
  [UI]: <section><button onClick={change(s)}>{s.title}</button>
    {s.items.map(item=><p>{item.old??item.gone??(item.open?"changed":item.selected?"selected":"clear")}</p>)}</section>
}));
"#;

#[tokio::test]
async fn occurrence_columns_use_the_engine_and_isolate_same_user_sessions() -> HostResult<()> {
    exercise(SCOPED, false).await
}

#[tokio::test]
async fn a_new_row_keeps_the_scoped_fields_that_its_creator_gave() -> HostResult<()> {
    exercise(PUSHED, false).await
}

#[tokio::test]
async fn a_scoped_field_of_a_row_without_a_default_is_stored_without_a_shared_value()
-> HostResult<()> {
    exercise(OPTIONAL, false).await
}

#[tokio::test]
async fn private_singletons_leave_the_public_view_on_the_engine() -> HostResult<()> {
    let source = r#"
import {pattern,handler,type Default,type PerUser,type PerSession,type Confidential,type PatternState,UI} from "@commonfabric/pattern-language";
type Private = Confidential<Default<string,"restricted">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OTHER"}]>;
type State = {title:string; personal:PerUser<Private>; draft:PerSession<Private>};
const change = handler<{},State>((_,s)=>{s.title="changed";});
export const Page = pattern((s:PatternState<State>)=>({
  [UI]: <button onClick={change(s)}>{s.title}</button>
}));
"#.replace("OTHER", key(2).did().as_ref());
    exercise(&source, false).await
}

const ROSTER: &str = r#"
import {pattern,members,myRole,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
 [UI]: <div>{s.title}{myRole()==="owner"?"administrator":"participant"}{members().map(m=><p>{m.role==="writer"?"contributor":m.role==="reader"?"visitor":"other"}</p>)}</div>
}));
"#;

const CALL: &str = r#"
import {pattern,handler,type PatternState,UI} from "@commonfabric/pattern-language";
type State = { title:string };
const change = handler<{},State>((_,s)=>{s.title="changed";});
const rename = handler<{},State>((_,s)=>{s.title="called";return "returned";});
export const Page = pattern((s:PatternState<State>)=>({
  rename:rename(s), [UI]: <button onClick={change(s)}>{s.title}</button>
}));
"#;

#[tokio::test]
async fn a_live_roster_tracks_grants_changes_and_departures() -> HostResult<()> {
    exercise(ROSTER, false).await
}

#[tokio::test]
async fn an_unsubscribed_call_returns_its_result_through_the_engine() -> HostResult<()> {
    exercise(CALL, false).await?;
    exercise(CALL, true).await
}

const PRIVATE: &str = r#"
import {pattern,type Default,type PatternState,type UserRole,type Confidential,type Principal,UI} from "@commonfabric/pattern-language";
type State = {team:Principal[]; others:Principal[]; title:Confidential<string,readonly [UserRole<"team">]>;
  link:Confidential<Default<string,"https://example.org/restricted">,readonly [UserRole<"others">]>};
export const Page = pattern((s:PatternState<State>)=>({[UI]: <p>{s.title}<a href={s.link}>Link</a></p>}));
"#;
/// The rule adds each reader of the space to the label of the title.
const RELEASED: &str = r#"
import {cfcPattern,exchangeRule,exchangeRules,pattern,THIS_POLICY,v,type Confidential,type PatternState,type PolicyOf,UI} from "@commonfabric/pattern-language";
export const read = exchangeRule({
  appliesTo: THIS_POLICY,
  pre: {integrity: [cfcPattern.hasRole(v("who"), THIS_POLICY.subject, "reader")]},
  post: {addAlternatives: [cfcPattern.user(v("who"))]},
});
export const rules = exchangeRules([read]);
type State = {title:Confidential<string,readonly [PolicyOf<typeof rules>]>};
export const Page = pattern((s:PatternState<State>)=>({[UI]: <p>{s.title}</p>}));
"#;
const LIST: &str = r#"
import {pattern,handler,type PatternState,type Members,UI} from "@commonfabric/pattern-language";
interface Card { title:string }
type State = {title:string; items:{title:string}[]; cards:Members<Card>};
const change = handler<{},State>((_,s)=>{s.items.push({title:"changed"});});
export const Page = pattern((s:PatternState<State>)=>({
 [UI]: <section><button onClick={change(s)}>{s.title}</button>{s.items.map(item=><p>{item.title}</p>)}{s.cards.map(card=><p>{card.title}</p>)}</section>
}));
"#;

#[tokio::test]
async fn same_lineage_keeps_inputs_and_writes_separate() -> HostResult<()> {
    exercise(PAGE, false).await
}

#[tokio::test]
async fn role_rosters_limit_the_same_view_independently() -> HostResult<()> {
    exercise(PRIVATE, false).await
}

#[tokio::test]
async fn a_module_policy_admits_a_reader_of_the_space_to_the_page() -> HostResult<()> {
    exercise(RELEASED, false).await
}

#[tokio::test]
async fn the_browser_core_draws_a_partly_hidden_page_as_the_directory_does() -> HostResult<()> {
    exercise_on(PRIVATE, false, Route::Directory).await
}

/// The directory does not give the space of an instance to the policies that
/// its pattern exports (change 2 in
/// `docs/plans/runtime-layers/02-space-label-and-writes.md`). So it refuses the
/// page also to the owner, and sends no drawing.
#[tokio::test]
async fn the_directory_refuses_a_page_with_a_module_policy() -> HostResult<()> {
    exercise_on(RELEASED, false, Route::Directory).await
}

#[tokio::test]
async fn collection_and_member_contracts_use_the_engine() -> HostResult<()> {
    exercise(LIST, false).await
}

#[tokio::test]
async fn followed_root_resolves_inputs_without_source() -> HostResult<()> {
    exercise(PAGE, true).await
}

fn contains(bytes: &[u8], text: &str) -> bool {
    let encoded = commonfabric_core_abi::space::arguments(
        &[(1, crate::protocol::call::Value::text(&text.into()))].into(),
    )
    .unwrap();
    bytes.windows(encoded.len() - 8).any(|v| v == &encoded[8..])
}

/// What delivers the first view of a page to a browser.
#[derive(Clone, Copy, PartialEq)]
enum Route {
    Engine,
    /// The directory delivers a page that reads an instance.
    Directory,
}

impl Route {
    /// Adds a lookup that finds nothing to a page for the directory.
    fn page(self, source: &str) -> String {
        if self == Self::Engine {
            return source.into();
        }
        let mut page = source.to_owned();
        for (from, to) in [
            (
                "type PatternState",
                "type PatternState,type Wish,type InstanceRef",
            ),
            (
                "type State = {",
                "type Profile = {name:string};\ntype State = {profile?:Wish<InstanceRef<Profile>,\"space\",\"profile\">; ",
            ),
            ("{s.title}", "{s.title}{s.profile?.name}"),
        ] {
            assert_eq!(page.matches(from).count(), 1, "{from}");
            page = page.replace(from, to);
        }
        page
    }
}

async fn exercise(source: &str, follow: bool) -> HostResult<()> {
    exercise_on(source, follow, Route::Engine).await
}

async fn exercise_on(source: &str, follow: bool, route: Route) -> HostResult<()> {
    let scoped = [SCOPED, PUSHED, OPTIONAL].contains(&source);
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(
        dir.path(),
        CreationPolicy {
            default: Some(5),
            ..Default::default()
        },
    )?;
    let shared = directory.shared.clone();
    let public = tempfile::tempdir()?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("ws://{}", listener.local_addr()?);
    let stop = tokio_util::sync::CancellationToken::new();
    let server = tokio::spawn(crate::http::serve(
        listener,
        public.path().into(),
        Auth::new(key(99), Default::default())?,
        directory,
        CompileConfig {
            mode: CompileMode::InProcess,
            ..Default::default()
        },
        stop.clone().cancelled_owned(),
    ));
    let mut client = Client::connect(
        &endpoint,
        Arc::new(Credentials {
            signer: key(1),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.path().join("journal")),
        None,
    )
    .await?;
    let base = |created: serde_json::Value| -> HostResult<Address> {
        let a = parse_lenient(created["space_instance"].as_str().unwrap(), None)?;
        Ok(Address::new(
            a.authority().clone(),
            a.space().map(str::to_owned),
            None,
            vec![],
        )?)
    };
    let mut address = base(client.create(false, None, [10; 32]).await?)?;
    let saved = client
        .send_save(
            &address,
            Save {
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), route.page(source))].into(),
                    lock: None,
                },
                condition: Condition::First,
                check: false,
                update_lock: false,
                edits: vec![],
                event_id: [11; 32],
            },
        )
        .await?;
    assert_eq!(saved["status"], "committed", "{saved}");
    let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
    let lineage = crate::auth::decode_hex(saved["lineage"].as_str().unwrap()).unwrap();
    if follow {
        client
            .publish(
                &address,
                lineage,
                Publish {
                    audience: Some(Audience::Everyone),
                    base: 0,
                    offer_source: false,
                },
                [12; 32],
                |_| {},
            )
            .await?;
        let publisher = Source {
            address,
            lineage,
            publisher: key(1).did().clone(),
        };
        address = base(client.create(false, Some(lineage), [13; 32]).await?)?;
        client
            .follow_releases(
                &address,
                Some(&publisher),
                Settings {
                    mode: Mode::Review,
                    hold_ms: 0,
                    keeps_source: false,
                },
                [14; 32],
            )
            .await?;
        let applied = client
            .apply(&address, lineage, Apply::Release(1), [15; 32])
            .await?;
        assert_eq!(applied["status"], "committed", "{applied}");
    }
    let space = space(&address)?;
    let verb = at(&address, Entity::SpaceInstance, vec!["instantiate".into()])?;
    let input = |name: &str| lock.exports.active[&format!("input:entry#Page.{name}")].to_string();
    let mut instances = vec![];
    for (i, text) in ["first-title", "second-title"].into_iter().enumerate() {
        let bindings = match source {
            PRIVATE => {
                // The first person may read only the first title, which the
                // second may read too, and neither link.
                let people = [1, 2, 3].map(|n| key(n).did().to_string());
                json!({(input("team")):people[i..2],(input("others")):people[2..],(input("title")):text})
            }
            LIST => json!({(input("cards")):[],(input("items")):[],(input("title")):text}),
            _ => json!({(input("title")):text}),
        };
        let app = client
            .call(
                &verb,
                json!({"lineage":saved["lineage"],"bindings":bindings,"root":false}),
                [20 + i as u8; 32],
                &mut |_| Ok(false),
            )
            .await?;
        assert_eq!(app["status"], "committed", "{app}");
        let target = parse_lenient(app["instance"].as_str().unwrap(), None)?;
        let Some(Entity::Row(instance)) = target.entity() else {
            panic!()
        };
        instances.push(*instance);
    }
    if follow {
        let result = client.set_root(&address, instances[0], [31; 32]).await?;
        assert_eq!(result["status"], "committed", "{result}");
    }
    let view = lock.views.active["entry#Page.[UI]"];
    let subscribe = async |instance: [u8; 32], viewer| -> HostResult<_> {
        let mut tab = socket::authenticate_url(format!("{endpoint}/ws"), viewer).await;
        tab.send(Message::Binary(
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 42,
                space: space.to_vec(),
                instance: instance.to_vec(),
                view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: true,
                session_values: vec![],
            })
            .encode()?
            .into(),
        ))
        .await?;
        let reply = socket::receive(&mut tab).await;
        if let ServerMessage::First(first) = &reply {
            assert!(first.changes.is_some());
            // The page numbers the deliveries of a core from 1.
            let first = FirstMessage {
                seq: 1,
                ..first.clone()
            };
            first_drawing::check(&ServerMessage::First(first).encode()?);
        }
        Ok((tab, reply))
    };
    let refused = |i| match source {
        PRIVATE => i == 1,
        RELEASED => route == Route::Directory,
        _ => false,
    };
    let mut sockets = vec![];
    for (i, &instance) in instances.iter().enumerate() {
        let (tab, reply) = subscribe(instance, 1).await?;
        if refused(i) {
            assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
        } else {
            let ServerMessage::First(first) = reply else {
                panic!("{reply:?}")
            };
            if source == ROSTER {
                assert!(contains(&first.rows, "administrator"));
            }
            assert!(contains(&first.rows, ["first-title", "second-title"][i]));
            assert!(!contains(&first.rows, ["second-title", "first-title"][i]));
            assert!(!contains(&first.rows, "restricted"));
            if [PRIVATE, RELEASED].contains(&source) {
                assert!(first_drawing::redacts(&first.rows, key(1).did().as_str()));
            }
            if source == PRIVATE {
                assert!(first_drawing::withholds_an_address(&first.rows));
            }
        }
        sockets.push(tab);
    }
    let plan = {
        let turn = shared.turn(space).await.unwrap();
        let live = turn.slot.live.as_ref().unwrap();
        let demands: usize = live.subscribers.values().map(|s| s.demands.len()).sum();
        if route == Route::Engine {
            assert_eq!(demands, 0);
            assert_eq!(live.engine.as_ref().unwrap().active(), 2);
        } else {
            assert_eq!(demands, (0..2).filter(|&i| !refused(i)).count());
        }
        let store = live.core.store();
        let row = store
            .read(|s| s.instance(commonfabric_core_ir::identity::Id::from_bytes(instances[0])))?
            .unwrap();
        if source == LIST {
            use commonfabric_core_ir::plan::{RefKind, TypeDef, decode_executable};
            let plan = decode_executable(&live.core.executable_bytes(row.plan)?.unwrap()).unwrap();
            assert!(!plan.interface.requires.is_empty());
            assert!(plan.inputs.values().any(|i| matches!(
                plan.types[i.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Collection { .. }
                }
            )));
            assert!(plan.inputs.values().any(|i| matches!(
                plan.types[i.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Members { .. }
                }
            )));
        }
        if follow {
            assert!(store.read(|s| s.has_root_event())?);
            assert_eq!(store.read(|s| s.root_instance())?, Some(row));
            assert!(store.source_bundle(row.plan)?.is_none());
            assert!(store.installation(row.lineage)?.is_none());
            assert!(
                commonfabric_core_exec::space_instance::following::release_lock(store, row.plan)?
                    .is_some()
            );
        }
        row.plan
    };
    if source == ROSTER {
        use commonfabric_core_exec::space_instance::{ReviewSurface, Role};
        assert!(matches!(
            subscribe(instances[0], 2).await?.1,
            ServerMessage::Refusal(_)
        ));
        for (n, role, expected) in [
            (40, Some(Role::Reader), Some("visitor")),
            (41, Some(Role::Writer), Some("contributor")),
            (42, None, None),
        ] {
            let name = if role.is_some() { "grant" } else { "revoke" };
            let action = at(&address, Entity::SpaceInstance, vec![name.into()])?;
            let mut args = json!({"subject":socket::hex(&key(2).did().digest())});
            if let Some(role) = role {
                args["role"] = json!(role as u8);
            }
            let reply = client
                .call_reviewed(&action, args, [n; 32], ReviewSurface::Native, &mut |_| {
                    Ok(true)
                })
                .await?;
            assert_eq!(reply.json["status"], "committed", "{}", reply.json);
            let (_, reply) = subscribe(instances[0], 2).await?;
            if role.is_some() {
                let ServerMessage::First(first) = reply else {
                    panic!("{reply:?}")
                };
                assert!(contains(&first.rows, "participant"));
                assert!(!contains(&first.rows, "administrator"));
            } else {
                assert!(matches!(reply, ServerMessage::Refusal(_)));
            }
            let ServerMessage::Frame(frame) = socket::receive(&mut sockets[0]).await else {
                panic!("Expected membership update")
            };
            assert!(!frame.deltas.is_empty());
            if let Some(word) = expected {
                assert!(
                    frame.deltas.iter().any(|d| contains(&d.delta, word)),
                    "{frame:?}"
                );
            }
        }
    }
    let observed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    if source == CALL || scoped {
        let count = observed.clone();
        shared
            .turn(space)
            .await
            .unwrap()
            .slot
            .live
            .as_ref()
            .unwrap()
            .with_space_engine(|core| {
                core.observe_commits(move |n, _| {
                    count.fetch_add(n, std::sync::atomic::Ordering::SeqCst);
                });
                Ok(())
            })?;
    }
    if source == CALL {
        let call = at(&address, Entity::Row(instances[1]), vec!["rename".into()])?;
        let result = client
            .call(&call, json!({}), [55; 32], &mut |_| Ok(false))
            .await?;
        assert_eq!(result["result"], "returned", "{result}");
        assert_eq!(observed.load(std::sync::atomic::Ordering::SeqCst), 1);
        let ServerMessage::Frame(frame) = socket::receive(&mut sockets[1]).await else {
            panic!("Expected rename")
        };
        assert!(frame.deltas.iter().any(|d| contains(&d.delta, "called")));
    }
    if ![PRIVATE, RELEASED, ROSTER].contains(&source) {
        let event = ClientMessage::Event(EventMessage {
            space: space.to_vec(),
            instance: instances[1].to_vec(),
            handler: lock.handlers.active["entry#change"],
            client_event_id: vec![77; 32],
            plan: Some(plan.0),
            created_at_ms: crate::lifecycle::now() as f64,
            arguments: vec![0; 4],
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        });
        sockets[1]
            .send(Message::Binary(event.encode()?.into()))
            .await?;
        let reply = socket::receive(&mut sockets[1]).await;
        let ServerMessage::Frame(frame) = reply else {
            panic!("{reply:?}")
        };
        assert!(
            frame.deltas.iter().any(|d| contains(&d.delta, "changed")),
            "{frame:?}"
        );
        if scoped {
            assert_eq!(observed.load(std::sync::atomic::Ordering::SeqCst), 1);
            let (_tab, reply) = subscribe(instances[1], 1).await?;
            let ServerMessage::First(first) = reply else {
                panic!("{reply:?}")
            };
            assert!(contains(&first.rows, "selected"));
            assert!(!contains(&first.rows, "changed"));
        }
        let (_tab, reply) = subscribe(instances[0], 1).await?;
        let ServerMessage::First(first) = reply else {
            panic!("{reply:?}")
        };
        assert!(contains(&first.rows, "first-title"));
        assert!(!contains(&first.rows, "changed"));
        let turn = shared.turn(space).await.unwrap();
        let live = turn.slot.live.as_ref().unwrap();
        let rows = live.core.store().read(|s| {
            let mut rows = vec![];
            for k in s.relations().into_iter().filter(|k| k.lineage.0 == lineage) {
                rows.extend(s.scan_relation(k)?);
            }
            Ok(rows)
        })?;
        assert_eq!(rows.len(), if source == PUSHED { 2 } else { 1 });
        assert!(rows.iter().all(|row| row.owner == instances[1]));
        if scoped {
            let fields = &lock.fields[&lock.relations.active["entry#Page.items"]].active;
            use commonfabric_core_store::schema::Value;
            let text = || Some(Value::Text(b"nothing".to_vec()));
            let defaults = if source == OPTIONAL {
                ["selected", "open", "note", "draft", "old", "gone"].map(|name| (name, None))
            } else {
                [
                    ("selected", Some(Value::Bool(false))),
                    ("open", Some(Value::Bool(false))),
                    ("note", text()),
                    ("draft", text()),
                    ("body", text()),
                    ("sketch", text()),
                ]
            };
            for (name, default) in defaults {
                for row in &rows {
                    assert_eq!(row.fields.get(&fields[name]), default.as_ref(), "{name}");
                }
            }
            // Only one row has values of the person who pressed.
            use commonfabric_core_ir::{
                identity::Id,
                plan::{FieldId, FieldUse, LineageId, RelationId, decode_executable},
            };
            let plan = decode_executable(&live.core.executable_bytes(plan)?.unwrap()).unwrap();
            let ids: Vec<_> = rows.iter().map(|row| Id::from_bytes(row.id)).collect();
            // The person removed the value of `old`, which its entry records.
            let removed = (source == OPTIONAL).then_some("old");
            for name in ["selected", "note"].into_iter().chain(removed) {
                let column = FieldUse {
                    relation: RelationId(lock.relations.active["entry#Page.items"]),
                    field: FieldId(fields[name]),
                };
                let own = live.core.store().read(|s| {
                    let key = commonfabric_core_store::instances::StateKey {
                        site: crate::exec_core::columns::flag_key(&plan, &column),
                        lineage: LineageId(lineage),
                        partition: &key(1).did().digest(),
                    };
                    s.owned_state(key, &ids)
                })?;
                assert_eq!(own.len(), 1, "{name} {own:?}");
                let absent = Value::Union(u32::MAX, None);
                assert!(
                    own.values()
                        .all(|own| (own.value == absent) == (name == "old"))
                );
            }
        }
    }
    drop(sockets);
    drop(client);
    stop.cancel();
    server.await??;
    Ok(())
}
