//! End-to-end observations across signed directory sessions.
use super::*;
use commonfabric_core_exec::client::views::Edit;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_store::{binding::Store, labels::LabelStore};

fn private() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(did(&id(1)))]],
        ..Default::default()
    }
}

async fn agent(server: &Server, bounded: bool) -> Socket {
    let start = now() - 1000;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let scope = Scope {
        reads: Some(vec![key(1).did().clone()]),
        ..Scope::ALL
    };
    let feature = "acts-for-write-bound";
    let (s, welcome) = open_requiring(
        server.addr,
        2,
        vec![link.encode().unwrap()],
        bounded.then(|| scope.encode().unwrap()),
        vec![feature.into()],
    )
    .await;
    assert!(
        matches!(&welcome,Control::Welcome{offers,..} if offers.iter().any(|s|s==feature)),
        "{welcome:?}"
    );
    s
}

fn receipt(frame: &FrameMessage) -> &call::Outcome {
    let Outcome::Receipt(o) = &frame.replies[0].kind else {
        panic!("{frame:?}")
    };
    o
}

fn title(app: &Inbox, n: u8, name: &str) -> EventMessage {
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments},
        describe::Type,
    };
    let mut m = app.call(n, name);
    let e = app
        .description
        .exports
        .iter()
        .find(|e| e.name == name)
        .unwrap();
    let Some(Type::Record(fields)) = &e.event else {
        panic!("{e:?}")
    };
    m.arguments =
        encode_arguments(&[(fields[0].id, Argument::Text("violet".into()))].into()).unwrap();
    m
}

const WRITES: &str = r#"
import {pattern,handler,type PatternState,type Default,type MaxConfidentiality} from '@commonfabric/pattern-language';
type State={items:Default<{title:string}[],[]>;copies:MaxConfidentiality<Default<{title:string}[],[]>,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"PERSON"}]>};
const publish=handler<{title:string},State>(({title},s)=>{s.items.push({title});});
const keep=handler<{title:string},State>(({title},s)=>{s.copies.push({title});});
const reject=handler<{title:string},State>(({title},s)=>{if(title==="violet")throw new Error("Private");s.copies.push({title});});
export const List=pattern((s:PatternState<State>)=>({items:s.items.map(r=>r.title),copies:s.copies.map(r=>r.title),publish:publish(s),keep:keep(s),reject:reject(s)}));
"#;

#[tokio::test]
async fn t_ident_16() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let app = multiplex::install_pattern(
        &mut owner,
        target,
        &WRITES.replace("PERSON", &did(&id(1))),
        None,
    )
    .await;
    let mut bounded = agent(&server, true).await;
    let refused = invoke(&mut bounded, title(&app, 10, "publish")).await;
    assert!(
        matches!(&receipt(&refused).disposition,Disposition::Refused{reason} if reason.class()==ReasonClass::Policy),
        "{refused:?}"
    );
    assert_eq!(
        result(&invoke(&mut bounded, title(&app, 11, "keep")).await),
        &Value::Unit
    );
    let mut ordinary = agent(&server, false).await;
    assert_eq!(
        result(&invoke(&mut ordinary, title(&app, 12, "publish")).await),
        &Value::Unit
    );
    let edits = commonfabric_core_abi::decode_projection(
        &rows(&mut owner, app.app, app.export("copies"), None).await,
        false,
    )
    .unwrap();
    assert!(
        edits.values().flatten().any(|e| {
            let Edit::Update { fields, .. } = e else {
                return false;
            };
            fields
                .values()
                .flatten()
                .any(|f| f.labels.contains(&private()))
        }),
        "{edits:?}"
    );
    server.stop().await;
}

#[tokio::test]
async fn t_call_15() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let app = multiplex::install_pattern(
        &mut owner,
        target,
        &WRITES.replace("PERSON", &did(&id(1))),
        None,
    )
    .await;
    let mut bounded = agent(&server, true).await;
    let frame = invoke(&mut bounded, title(&app, 11, "keep")).await;
    assert_eq!(result(&frame), &Value::Unit);
    let entry = receipt(&frame).observation.as_ref().unwrap();
    assert_ne!(entry.id, 0);
    assert_eq!(entry.label, private());
    let call = title(&app, 12, "reject");
    let refused = invoke(&mut bounded, call.clone()).await;
    let detail = receipt(&refused);
    assert!(
        matches!(&detail.disposition,Disposition::Refused{reason} if reason.detail().is_some()),
        "{detail:?}"
    );
    let label = detail.observation.as_ref().unwrap();
    assert_eq!(label.id, entry.id);
    assert_eq!(label.label, private());
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: call.outcome_target().unwrap(),
        client_event_id: [12; 32],
    }
    .encode()
    .unwrap();
    let SettledState::Found(retry) = Settled::decode(&exchange(&mut bounded, query.clone()).await)
        .unwrap()
        .state
    else {
        panic!()
    };
    assert_eq!(retry.observation, detail.observation);
    let scope = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (mut viewer, _) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    let atom = did(&id(1))
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let committed = OutcomeQuery {
        request_id: 10,
        space_id: target.0,
        target: title(&app, 11, "keep").outcome_target().unwrap(),
        client_event_id: [11; 32],
    }
    .encode()
    .unwrap();
    let bytes = exchange(&mut viewer, committed).await;
    assert!(!bytes.windows(atom.len()).any(|b| b == atom));
    let SettledState::Found(hidden) = Settled::decode(&bytes).unwrap().state else {
        panic!()
    };
    assert!(matches!(
        hidden.disposition,
        Disposition::Committed {
            result: Shown::Withheld,
            ..
        }
    ));
    assert!(hidden.observation.is_none());
    let bytes = exchange(&mut viewer, query).await;
    assert!(!bytes.windows(atom.len()).any(|b| b == atom));
    let SettledState::Found(hidden) = Settled::decode(&bytes).unwrap().state else {
        panic!()
    };
    assert!(hidden.observation.is_none());
    assert!(matches!(hidden.disposition,Disposition::Refused{reason} if reason.detail().is_none()));
    server.stop().await;
}

fn created(frame: &FrameMessage) -> [u8; 32] {
    let Value::Bytes(bytes) = result(frame) else {
        panic!()
    };
    bytes.as_slice().try_into().unwrap()
}

#[tokio::test]
async fn t_life_25() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (lock, _) = install(&mut owner, target).await;
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut m = instantiate(target, &lock, Default::default());
    let direct = created(&invoke(&mut owner, m.clone()).await);
    m.client_event_id = vec![3; 32];
    let mut delegated = agent(&server, false).await;
    let indirect = created(&invoke(&mut delegated, m.clone()).await);
    let start = now() - 1000;
    let device = Delegation::issue(
        &key(1),
        key(4).did().clone(),
        Kind::Represents,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut represented, welcome) = server.open(4, vec![device.encode().unwrap()]).await;
    assert!(matches!(welcome, Control::Welcome { .. }));
    m.client_event_id = vec![4; 32];
    let signed = created(&invoke(&mut represented, m).await);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let edits =
        commonfabric_core_abi::decode_projection(&rows(&mut owner, target, 9, None).await, false)
            .unwrap();
    for (instance, expected) in [
        (direct, None),
        (indirect, Some(Value::Bytes(id(2).to_vec()))),
        (signed, Some(Value::Bytes(id(4).to_vec()))),
    ] {
        let fields = edits
            .values()
            .flatten()
            .find_map(|e| match e {
                Edit::Update { id, fields, .. } if id.as_bytes() == &instance => Some(fields),
                _ => None,
            })
            .unwrap();
        let value = |n| {
            fields
                .get(&n)
                .and_then(|f| f.as_ref())
                .and_then(|f| f.value.clone())
        };
        assert_eq!(value(4), Some(Value::Bytes(id(1).to_vec())));
        assert_eq!(value(7), expected);
    }
    server.stop().await;
}

#[tokio::test]
async fn t_label_35() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, _, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", SOURCE)], |_| {
            Default::default()
        })
        .await;
    let root = created(&frame);
    let mut owner = server.connect(1).await;
    commit(
        &mut owner,
        target,
        6,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let child = [7; 32];
    server.stop().await;
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(private()))
            .unwrap();
        // Seed a confidential linked child in the same durable form as
        // composition. The application compiler emits public creations.
        let (mut instance, batch) = store
            .reader()
            .unwrap()
            .read(|s| Ok((s.root_instance()?.unwrap(), s.image_positions()?.batch)))
            .unwrap();
        instance.id = commonfabric_core_ir::identity::Id::from_bytes(child);
        store
            .write(|w| {
                w.create_linked(instance, &Default::default())?;
                w.label_instance(instance.id, class)?;
                w.record_admin(
                    batch,
                    PrincipalId(id(1)),
                    commonfabric_core_store::space::AdminChange::Instantiate {
                        id: child,
                        lineage: instance.lineage.0,
                        root: false,
                        delegate: None,
                    },
                )
            })
            .unwrap();
    }
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut viewer = server.connect(3).await;
    let describe = |instance| {
        Describe {
            request_id: 1,
            space: target.0,
            instance,
        }
        .encode()
        .unwrap()
    };
    let root_entry = Described::decode(&exchange(&mut owner, describe(root)).await)
        .unwrap()
        .existence
        .unwrap();
    assert_eq!(root_entry.label, Label::default());
    let child_entry = Described::decode(&exchange(&mut owner, describe(child)).await)
        .unwrap()
        .existence
        .unwrap();
    assert_eq!(child_entry.label, private());
    assert_ne!(child_entry.id, root_entry.id);
    assert!(Described::decode(&exchange(&mut viewer, describe(root)).await).is_some());
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut viewer, describe(child)).await),
        Ok(ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            ..
        }))
    ));
    server.stop().await;
}
