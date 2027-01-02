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

pub(super) fn agent_credentials() -> (Delegation, Scope) {
    let start = now() - 1000;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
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
    (link, scope)
}

async fn agent(server: &Server, bounded: bool) -> Socket {
    let (link, scope) = agent_credentials();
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

fn receipt(frame: &FrameMessage) -> &call::ReceivedOutcome {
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
    assert_eq!(
        receipt(&refused).observation.as_ref().unwrap().label,
        private()
    );
    assert!(
        matches!(&receipt(&refused).disposition,Disposition::Refused{reason} if reason.class()==ReasonClass::Label),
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
    // The space has no `everyone` entry, so a public bound is told no more than
    // that the outcome exists.
    for query in [&committed, &query] {
        let bytes = exchange(&mut viewer, query.clone()).await;
        let SettledState::Found(hidden) = Settled::decode(&bytes).unwrap().state else {
            panic!()
        };
        assert!(hidden.observation.is_none());
        assert!(matches!(hidden.disposition, Disposition::Undisclosed));
    }
    commit(
        &mut owner,
        target,
        13,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    let bytes = exchange(&mut viewer, committed).await;
    assert!(!bytes.windows(atom.len()).any(|b| b == atom));
    let SettledState::Found(hidden) = Settled::decode(&bytes).unwrap().state else {
        panic!()
    };
    assert!(matches!(hidden.disposition, Disposition::Undisclosed));
    assert!(hidden.observation.is_none());
    let bytes = exchange(&mut viewer, query).await;
    assert!(!bytes.windows(atom.len()).any(|b| b == atom));
    let SettledState::Found(hidden) = Settled::decode(&bytes).unwrap().state else {
        panic!()
    };
    assert!(hidden.observation.is_none());
    assert!(matches!(hidden.disposition, Disposition::Undisclosed));
    server.stop().await;
}

pub(super) fn created(frame: &FrameMessage) -> [u8; 32] {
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
        Some(key(99).did().clone()),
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

#[tokio::test]
async fn t_client_23_joins_observations_across_independent_sessions() {
    use commonfabric_core_client::{Address, Client, Credentials, Entity, Journal, Read};
    use commonfabric_core_kernel::{can_access, can_write, join_labels, make_principal};
    use commonfabric_core_protocol::payload::Edit;
    use serde_json::json;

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
    let address = |name: &str| {
        Address::new(
            commonfabric_core_address::parse_strict(&format!("cf://{}", server.addr))
                .unwrap()
                .authority()
                .clone(),
            Some(did(&target.0)),
            Some(Entity::Row(app.app.1)),
            (!name.is_empty())
                .then(|| name.to_owned())
                .into_iter()
                .collect(),
        )
        .unwrap()
    };
    let (link, scope) = agent_credentials();
    let credentials = Arc::new(Credentials {
        signer: key(2),
        chain: vec![link],
        scope: Some(scope),
        deployment: Some(key(99).did().clone()),
    });
    let journal = Journal(dir.path().join("journal"));
    let endpoint = format!("ws://{}", server.addr);
    let connect = || Client::connect(&endpoint, credentials.clone(), journal.clone(), None);
    let mut a = connect().await.unwrap();
    let mut b = connect().await.unwrap();

    let description = a
        .describe_labeled(&address(""))
        .await
        .unwrap()
        .existence
        .unwrap();
    assert_eq!(description.label, Label::default());
    let args = json!({"title":"violet"});
    let kept = a
        .call_labeled(&address("keep"), args.clone(), [11; 32], &mut |_| Ok(false))
        .await
        .unwrap();
    assert_eq!(kept.result_label, Some(private()), "{kept:?}");
    assert_eq!(kept.detail_label, None);
    let refused = a
        .call_labeled(&address("reject"), args.clone(), [12; 32], &mut |_| {
            Ok(false)
        })
        .await
        .unwrap();
    assert_eq!(refused.detail_label, Some(private()), "{refused:?}");
    assert_eq!(refused.result_label, None);

    // B sees the private result first, so its ID denotes A's public description in A.
    let retry = b.outcome_labeled([11; 32]).await.unwrap();
    assert_eq!(retry.json["result_label"]["id"], description.id);
    assert_ne!(
        retry.json["result_label"]["id"],
        kept.json["result_label"]["id"]
    );
    assert_eq!(retry.result_label, kept.result_label);
    assert_eq!(
        b.replay_labeled([12; 32]).await.unwrap().detail_label,
        refused.detail_label
    );
    let result = retry.result_label.unwrap();
    assert_eq!(join_labels(&description.label, &result), private());
    assert!(!can_write(&result, &description.label));
    assert!(can_access(
        &make_principal(0, &[Atom::User(did(&id(1)))]),
        &result
    ));

    let copies = address("copies");
    let read = a.read_labeled(&copies, Read::default()).await.unwrap();
    let field = |delivery: &commonfabric_core_client::Delivery| {
        delivery
            .changes
            .values()
            .flatten()
            .find_map(|e| match e {
                Edit::Update { fields, .. } => fields
                    .values()
                    .flatten()
                    .flat_map(|f| &f.labels)
                    .find(|l| **l == private())
                    .cloned(),
                _ => None,
            })
            .expect("private field")
    };
    assert!(
        read.changes
            .values()
            .flatten()
            .any(|e| matches!(e, Edit::Existence(_)))
    );
    assert!(
        read.changes
            .values()
            .flatten()
            .any(|e| matches!(e, Edit::Update { label: Some(_), .. }))
    );
    let combined = join_labels(&field(&read), &result);
    assert_eq!(
        combined.confidentiality,
        [private().confidentiality, private().confidentiality].concat()
    );
    assert!(combined.integrity.is_empty());
    assert!(!can_access(&make_principal(0, &[]), &combined));

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let stream = tokio::spawn(async move {
        b.follow_labeled(&copies, Read::default(), |delivery| {
            tx.send(delivery)?;
            Ok(())
        })
        .await
    });
    let first = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(first.changes, read.changes);
    assert_eq!(
        a.call_labeled(&address("keep"), args, [13; 32], &mut |_| Ok(false))
            .await
            .unwrap()
            .result_label,
        Some(private())
    );
    let delta = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(delta.json["status"], "delta");
    assert_eq!(field(&delta), result);
    stream.abort();
    drop(a);
    server.stop().await;
}

#[tokio::test]
async fn t_client_23_preserves_opaque_alternatives_across_live_descriptions() {
    use commonfabric_core_client::{Address, Client, Credentials, Entity, Journal};
    use commonfabric_core_kernel::{can_access, can_write, join_labels, make_principal};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (lock, _) = install(&mut owner, target).await;
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut request = instantiate(target, &lock, Default::default());
    let first_id = created(&invoke(&mut owner, request.clone()).await);
    request.client_event_id = vec![3; 32];
    let other_id = created(&invoke(&mut owner, request).await);
    server.stop().await;

    // Seed host commitments alongside the alternative that admits the viewer.
    let opaque = |n| Atom::Redacted { digest: [n; 32] };
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        for (instance, n) in [(first_id, 7), (other_id, 8)] {
            let mut label = private();
            label.confidentiality[0].push(opaque(n));
            let class = labels
                .write(&mut store, |tx| tx.intern_class(label))
                .unwrap();
            store
                .write(|w| {
                    w.label_instance(
                        commonfabric_core_ir::identity::Id::from_bytes(instance),
                        class,
                    )
                })
                .unwrap();
        }
    }
    let server = Server::start(dir.path(), 99).await;
    let endpoint = format!("ws://{}", server.addr);
    let credentials = Arc::new(Credentials {
        signer: key(1),
        chain: vec![],
        scope: None,
        deployment: Some(key(99).did().clone()),
    });
    let connect = || {
        Client::connect(
            &endpoint,
            credentials.clone(),
            Journal(dir.path().join("journal")),
            None,
        )
    };
    let child = |instance| {
        Address::new(
            commonfabric_core_address::parse_strict(&format!("cf://{}", server.addr))
                .unwrap()
                .authority()
                .clone(),
            Some(did(&target.0)),
            Some(Entity::Row(instance)),
            vec![],
        )
        .unwrap()
    };
    let mut a = connect().await.unwrap();
    let mut b = connect().await.unwrap();
    let first = a
        .describe_labeled(&child(first_id))
        .await
        .unwrap()
        .existence
        .unwrap();
    let other = b
        .describe_labeled(&child(other_id))
        .await
        .unwrap()
        .existence
        .unwrap();
    let same = b
        .describe_labeled(&child(first_id))
        .await
        .unwrap()
        .existence
        .unwrap();
    assert_eq!(first.id, other.id);
    assert_ne!(first.id, same.id);
    assert_eq!(first.label, same.label);
    assert_ne!(first.label, other.label);
    assert!(!can_write(&first.label, &other.label));
    assert!(can_write(&first.label, &same.label));
    let joined = join_labels(&first.label, &other.label);
    assert!(!can_access(
        &make_principal(0, &[opaque(7), opaque(8)]),
        &joined
    ));
    assert!(can_access(
        &make_principal(0, &[Atom::User(did(&id(1)))]),
        &joined
    ));
    drop((a, b));
    server.stop().await;
}

#[tokio::test]
async fn t_ident_16_and_life_25_bounded_agent_instance_lifecycle() {
    use commonfabric_core_address::{Address, Entity, parse_strict};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        20,
        SpaceVerb::Grant(person(3), Role::Owner),
    )
    .await;
    let (saved, _) = save(
        &mut owner,
        target,
        INBOX,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!()
    };
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let public = Inbox::bind(&mut owner, target, &lock).await;
    let mut bounded = agent(&server, true).await;
    let mut create = instantiate(target, &lock, [(public.input, principal(1))].into());
    create.client_event_id = vec![21; 32];
    let frame = invoke(&mut bounded, create).await;
    let child = created(&frame);
    assert_eq!(
        receipt(&frame).observation.as_ref().unwrap().label,
        private()
    );
    let name = Value::text(&"confidential".into());
    let bind_name = event(
        target,
        22,
        SpaceVerbId::Name,
        arguments(&[(1, name.clone()), (2, Value::Bytes(child.to_vec()))].into()).unwrap(),
        None,
    );
    assert_eq!(result(&invoke(&mut bounded, bind_name).await), &Value::Unit);
    let bind = |n, instance: [u8; 32]| {
        event(
            target,
            n,
            SpaceVerbId::Bind,
            arguments(
                &[
                    (1, Value::Bytes(instance.to_vec())),
                    (2, Value::Int(public.input.into())),
                    (3, principal(1)),
                ]
                .into(),
            )
            .unwrap(),
            None,
        )
    };
    assert_eq!(
        result(&invoke(&mut bounded, bind(23, child)).await),
        &Value::Unit
    );
    let remove = |n, instance| event(target, n, SpaceVerbId::Remove, one(instance), None);
    for request in [bind(24, public.app.1), remove(25, public.app.1)] {
        let denied = invoke(&mut bounded, request).await;
        assert!(
            matches!(&receipt(&denied).disposition, Disposition::Refused {reason} if reason.class() == ReasonClass::Label),
            "{denied:?}"
        );
    }
    server.stop().await;

    let server = Server::start(dir.path(), 99).await;
    let mut bounded = agent(&server, true).await;
    let mut other = server.connect(3).await;
    let description = Describe {
        request_id: 1,
        space: target.0,
        instance: child,
    }
    .encode()
    .unwrap();
    let disclosed = Described::decode(&exchange(&mut bounded, description.clone()).await).unwrap();
    assert_eq!(disclosed.existence.unwrap().label, private());
    let edits =
        commonfabric_core_abi::decode_projection(&rows(&mut bounded, target, 9, None).await, false)
            .unwrap();
    assert!(edits.values().flatten().any(|e| matches!(e, Edit::Update { id: row, label:Some(l), fields,.. }
        if row.as_bytes()==&child && *l==private() && fields[&7].as_ref().unwrap().value==Some(Value::Bytes(id(2).to_vec())))));
    assert!(!ids(&rows(&mut other, target, 9, None).await).contains(&child));
    assert!(ids(&rows(&mut other, target, 12, None).await).is_empty());
    assert_eq!(ids(&rows(&mut bounded, target, 12, None).await).len(), 1);
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut other, description).await),
        Ok(ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            ..
        }))
    ));
    let view = public.export("items");
    assert!(matches!(
        read(&mut other, (target.0, child), view, vec![], None).await,
        ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            ..
        })
    ));
    for entity in [Entity::Row(child), Entity::Name("confidential".into())] {
        let address = Address::new(
            parse_strict(&format!("cf://{}", server.addr))
                .unwrap()
                .authority()
                .clone(),
            Some(did(&target.0)),
            Some(entity),
            vec![],
        )
        .unwrap()
        .to_string();
        assert!(
            matches!(lookup_address(&mut bounded,address.clone()).await,Resolved::Found{entity,..} if entity==child)
        );
        assert!(matches!(
            lookup_address(&mut other, address).await,
            Resolved::NotFound
        ));
    }
    // A public bound may name a target it was not sent (IDENT-17), and gets
    // one answer for a private instance and for one that does not exist.
    let mut open = stated(&server, 1, &[]).await;
    for instance in [child, [9; 32]] {
        let mut verb = remove(30, instance);
        verb.instance = instance.to_vec();
        verb.plan = Some([9; 32]);
        let reply = invoke(&mut open, verb).await;
        assert!(not_found(&reply), "{reply:?}");
    }
    // A private name neither occupies the public slot nor authorizes
    // deletion of that slot after the private binding is released.
    let shared = event(
        target,
        28,
        SpaceVerbId::Name,
        arguments(&[(1, name.clone()), (2, Value::Bytes(public.app.1.to_vec()))].into()).unwrap(),
        None,
    );
    assert_eq!(result(&invoke(&mut other, shared).await), &Value::Unit);
    let unname = event(
        target,
        26,
        SpaceVerbId::Unname,
        arguments(&[(1, name)].into()).unwrap(),
        None,
    );
    assert_eq!(
        result(&invoke(&mut bounded, unname.clone()).await),
        &Value::Unit
    );
    let mut shared = unname;
    shared.client_event_id = vec![29; 32];
    let denied = invoke(&mut bounded, shared).await;
    assert!(matches!(
        &receipt(&denied).disposition,
        Disposition::Refused { reason } if reason.class() == ReasonClass::Label
    ));
    assert_eq!(ids(&rows(&mut other, target, 12, None).await).len(), 1);
    assert_eq!(
        result(&invoke(&mut bounded, remove(27, child)).await),
        &Value::Unit
    );
    assert!(!ids(&rows(&mut bounded, target, 9, None).await).contains(&child));
    server.stop().await;
}

#[tokio::test]
async fn t_client_20_and_23_host_keyed_label_redaction() {
    use commonfabric_core_kernel::{can_write, join_labels};
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (lock, _) = install(&mut owner, target).await;
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut request = instantiate(target, &lock, Default::default());
    let first = created(&invoke(&mut owner, request.clone()).await);
    request.client_event_id = vec![3; 32];
    let second = created(&invoke(&mut owner, request.clone()).await);
    server.stop().await;
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        for (instance, n) in [(first, 2), (second, 3)] {
            let mut label = private();
            label.confidentiality[0].push(Atom::User(did(&id(n))));
            let class = labels
                .write(&mut store, |tx| tx.intern_class(label))
                .unwrap();
            store
                .write(|w| {
                    w.label_instance(
                        commonfabric_core_ir::identity::Id::from_bytes(instance),
                        class,
                    )
                })
                .unwrap();
        }
    }
    let check_wire = |bytes: &[u8]| {
        for n in [2, 3] {
            let hidden = did(&id(n));
            let wide = hidden
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            for needle in [hidden.as_bytes(), wide.as_slice()] {
                assert!(!bytes.windows(needle.len()).any(|b| b == needle));
            }
        }
    };
    let describe = |instance| {
        Describe {
            request_id: 1,
            space: target.0,
            instance,
        }
        .encode()
        .unwrap()
    };
    let mut previous = None;
    for host in [99, 99, 98] {
        let server = Server::start(dir.path(), host).await;
        let mut a = server.connect(1).await;
        let mut b = server.connect(1).await;
        let mut observations = vec![];
        for (socket, instance) in [(&mut a, first), (&mut b, first)] {
            let bytes = exchange(socket, describe(instance)).await;
            check_wire(&bytes);
            observations.push(Described::decode(&bytes).unwrap().existence.unwrap().label);
        }
        let label = &observations[0];
        assert_eq!(label, &observations[1]);
        assert!(can_write(&join_labels(label, &observations[1]), label));
        let clause = &label.confidentiality[0];
        assert_eq!(clause.len(), 2);
        assert!(clause.contains(&Atom::User(did(&id(1)))));
        let digest = clause
            .iter()
            .find_map(|a| {
                if let Atom::Redacted { digest } = a {
                    Some(*digest)
                } else {
                    None
                }
            })
            .unwrap();
        assert_ne!(digest, <[u8; 32]>::from(Sha256::digest(did(&id(2)))));
        if let Some(prior) = previous {
            assert_eq!(digest == prior, host == 99);
        }
        previous = Some(digest);
        let bytes = exchange(&mut b, describe(second)).await;
        check_wire(&bytes);
        assert_ne!(
            *label,
            Described::decode(&bytes).unwrap().existence.unwrap().label
        );
        let bytes = exchange(&mut a, subscription(target.0, target.1, 9)).await;
        check_wire(&bytes);
        let ServerMessage::First(baseline) = ServerMessage::decode(&bytes).unwrap() else {
            panic!()
        };
        let edits = commonfabric_core_abi::decode_projection(&baseline.rows, false).unwrap();
        assert!(edits.values().flatten().any(
            |e| matches!(e,Edit::Update{id,label:Some(l),..} if id.as_bytes()==&first && l==label)
        ));
        // Move the window past this row and back to force a new Frame
        // carrying both its existence and its field evidence.
        for (request_id, cursor) in [(10, first.to_vec()), (11, vec![])] {
            let window = ClientMessage::Window(WindowMessage {
                sub_id: 9,
                request_id,
                window: ViewWindow { cursor, count: 20 },
            });
            let bytes = exchange(&mut a, window.encode().unwrap()).await;
            check_wire(&bytes);
            let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
                panic!()
            };
            if request_id == 11 {
                let edits =
                    commonfabric_core_abi::decode_projection(&frame.deltas[0].delta, true).unwrap();
                assert!(edits.values().flatten().any(|e| matches!(
                    e, Edit::Update { id, label: Some(l), fields, .. }
                    if id.as_bytes() == &first && l == label
                        && fields.values().flatten().any(|f| f.labels.contains(label))
                )));
            }
        }
        let query = OutcomeQuery {
            request_id: 7,
            space_id: target.0,
            target: request.outcome_target().unwrap(),
            client_event_id: [2; 32],
        }
        .encode()
        .unwrap();
        let bytes = exchange(&mut b, query).await;
        check_wire(&bytes);
        let SettledState::Found(outcome) = Settled::decode(&bytes).unwrap().state else {
            panic!()
        };
        assert_eq!(&outcome.observation.unwrap().label, label);
        server.stop().await;
    }
}

#[tokio::test]
async fn t_client_20_and_89_redaction_follows_the_person_across_sessions_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        20,
        SpaceVerb::Grant(person(3), Role::Owner),
    )
    .await;
    let (lock, _) = install(&mut owner, target).await;
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut request = instantiate(target, &lock, Default::default());
    let alice = created(&invoke(&mut owner, request.clone()).await);
    request.client_event_id = vec![3; 32];
    let bob = created(&invoke(&mut owner, request).await);
    server.stop().await;

    // Each viewer sees their own atom and exactly one hidden atom.
    let hidden = Atom::User(did(&id(4)));
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        for (instance, viewer) in [(alice, 1), (bob, 3)] {
            let label = Label {
                confidentiality: vec![vec![Atom::User(did(&id(viewer))), hidden.clone()]],
                ..Default::default()
            };
            let class = labels
                .write(&mut store, |tx| tx.intern_class(label))
                .unwrap();
            store
                .write(|w| {
                    w.label_instance(
                        commonfabric_core_ir::identity::Id::from_bytes(instance),
                        class,
                    )
                })
                .unwrap();
        }
    }
    let mut previous = None;
    for _ in 0..2 {
        let server = Server::start(dir.path(), 99).await;
        let mut root = server.connect(1).await;
        let mut delegated = agent(&server, false).await;
        let mut other = server.connect(3).await;
        let mut commitments = Vec::new();
        for (socket, instance, viewer) in [
            (&mut root, alice, 1),
            (&mut delegated, alice, 1),
            (&mut other, bob, 3),
        ] {
            let describe = Describe {
                request_id: 1,
                space: target.0,
                instance,
            };
            let bytes = exchange(socket, describe.encode().unwrap()).await;
            let label = Described::decode(&bytes).unwrap().existence.unwrap().label;
            let [clause] = label.confidentiality.as_slice() else {
                panic!("{label:?}")
            };
            assert_eq!(clause.len(), 2);
            assert!(clause.contains(&Atom::User(did(&id(viewer)))));
            commitments.push(
                clause
                    .iter()
                    .find_map(|atom| match atom {
                        Atom::Redacted { digest } => Some(*digest),
                        _ => None,
                    })
                    .unwrap(),
            );
        }
        assert_eq!(commitments[0], commitments[1]);
        assert_ne!(commitments[0], commitments[2]);
        if let Some(prior) = previous {
            assert_eq!(commitments, prior);
        }
        previous = Some(commitments);
        server.stop().await;
    }
}

#[tokio::test]
async fn t_view_26_indexed_expressions_match_full_loads_under_read_bounds() {
    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use commonfabric_core_store::schema::RelationKey;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
type State={items:Default<{thread:string,at:number}[],[]>; selected:PerUser<Default<string,"a">>};
const seed=handler<void,State>((_,s)=>{
    for (const n of [9,5,5,4]) s.items.push({thread:n===9?"b":"a",at:n});
});
export const Threads=pattern((s:PatternState<State>)=>({
    seed:seed(s),
    matches:s.items.filter(r=>r.thread==="a"),
    thread:s.items.filter(r=>r.thread===s.selected).toSorted((a,b)=>b.at-a.at).slice(0,2),
    byKey:(params:{thread:string})=>s.items.filter(r=>r.thread===params.thread).toSorted((a,b)=>b.at-a.at).slice(0,2),
    missing:s.items.filter(r=>r.thread==="absent")
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "seed", 7).await;
    let description = Described::decode(
        &exchange(
            &mut owner,
            Describe {
                request_id: 1,
                space: app.0,
                instance: app.1,
            }
            .encode()
            .unwrap(),
        )
        .await,
    )
    .unwrap();
    let view = |name: &str| lock.views.active[&format!("entry#Threads.{name}")];
    assert_eq!(description.indexes.len(), 4);
    let by_key = description
        .exports
        .iter()
        .find(|e| e.name == "byKey")
        .unwrap();
    let commonfabric_core_protocol::describe::Type::Record(members) = &by_key.parameters[0].ty
    else {
        panic!("expected a record parameter");
    };
    for (key, count) in [("a", 2), ("b", 1), ("none", 0)] {
        let mut args = commonfabric_core_protocol::wire::Writer::payload();
        args.u32(1).unwrap();
        args.byte(9).unwrap(); // Record
        args.u32(1).unwrap();
        args.u32(members[0].id).unwrap();
        args.byte(4).unwrap(); // String
        args.text(&key.encode_utf16().collect::<Vec<_>>()).unwrap();
        let reply = read(&mut owner, app, view("byKey"), args.finish(), None).await;
        let ServerMessage::First(first) = reply else {
            panic!("{reply:?}")
        };
        assert_eq!(ids(&first.rows).len(), count);
    }
    let thread = description
        .indexes
        .iter()
        .find(|i| i.expression.starts_with("thread filter("))
        .unwrap();
    assert_eq!(thread.keys.len(), 4);
    assert!(thread.keys[1].ends_with(" desc"));
    for (name, count) in [("matches", 3), ("thread", 2), ("missing", 0)] {
        assert_eq!(
            ids(&rows(&mut owner, app, view(name), None).await).len(),
            count
        );
    }
    server.stop().await;
    // The same store contains a public row and a row visible only to the
    // owner. Its existence contributes to every strict membership read.
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(private()))
            .unwrap();
        let relation = RelationKey {
            lineage: LineageId([42; 32]),
            relation: RelationId(thread.relation),
        };
        let mut items = store.read(|s| s.scan_relation(relation)).unwrap();
        let row = items
            .iter_mut()
            .find(|row| row.occurrence == Some(0u64.to_be_bytes().to_vec()))
            .unwrap();
        row.labels.existence = class;
        for value in row.visibility.values_mut() {
            *value = class;
        }
        store.write(|w| w.upsert(relation, row)).unwrap();
    }
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut viewer = server.connect(2).await;
    let scope = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (mut bounded, _) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    for (name, count) in [("thread", 2), ("matches", 3), ("missing", 0)] {
        assert_eq!(
            ids(&rows(&mut owner, app, view(name), None).await).len(),
            count
        );
        assert_hidden(&mut viewer, app, view(name)).await;
        assert_hidden(&mut bounded, app, view(name)).await;
    }
    // A separate read delegation supplies the owner's clearance only
    // within the delegation's own ceiling.
    for restricted in [false, true] {
        let session = read_session(&server, &mut owner, 10, restricted).await;
        let reply = multiplex::routed(
            &mut owner,
            session,
            subscription(app.0, app.1, view("thread")),
        )
        .await;
        match ServerMessage::decode(&reply).unwrap() {
            ServerMessage::First(first) if !restricted => assert_eq!(ids(&first.rows).len(), 2),
            ServerMessage::Refusal(_) if restricted => (),
            other => panic!("unexpected delegated read {other:?}"),
        }
    }
    server.stop().await;
}

/// Lets the second person read `space` for the first.
pub(super) fn read_grant(space: u8, restricted: bool) -> Vec<u8> {
    read_grant_for(&[space], restricted)
}

/// Lets the second person read `spaces` for the first.
pub(super) fn read_grant_for(spaces: &[u8], restricted: bool) -> Vec<u8> {
    read_grant_to(2, spaces, restricted.then(Vec::new))
}

/// Lets `reader` read `spaces` for the first person.
pub(super) fn read_grant_to(
    reader: u8,
    spaces: &[u8],
    reads: Option<Vec<commonfabric_core_identity::MlDsa65Did>>,
) -> Vec<u8> {
    use commonfabric_core_identity::{Covered, ReadDelegation, ReadsFor};
    ReadDelegation::issue(
        &key(1),
        key(reader).did().clone(),
        Some(key(99).did().clone()),
        ReadsFor,
        Scope {
            spaces: Covered::Only(spaces.iter().map(|&n| key(n).did().clone()).collect()),
            role: Ceiling::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads,
        },
        now() - 1000,
        Some(now() + 60000),
    )
    .unwrap()
    .encode()
    .unwrap()
}

async fn read_session(server: &Server, owner: &mut Socket, space: u8, restricted: bool) -> u32 {
    let grant = read_grant(space, restricted);
    let (session, welcome) =
        multiplex::further_at(owner, server.addr, vec![multiplex::control()], Some(&grant)).await;
    assert!(matches!(welcome, Control::Welcome { .. }), "{welcome:?}");
    session
}

async fn indexed_with_unmatched_note(
    dir: &Path,
    label: Label,
    expiry: Option<u64>,
) -> (Space, u32) {
    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use commonfabric_core_store::{TimestampSecs, schema::RelationKey};

    let server = Server::start(dir, 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type State={items:Default<{key:string,note:string}[],[]>; count?:Wish<number,"home","count">};
const seed=handler<void,State>((_,s)=>{
    for (const key of ["a","b"]) s.items.push({key,note:key});
});
const total=handler<void,Pick<State,"items">>((_,s)=>s.items.filter(r=>r.key==="a").length);
const found=handler<void,Pick<State,"items">>((_,s)=>s.items.filter(r=>r.note==="b").length);
export const List=pattern((s:PatternState<State>)=>({
    seed:seed(s), total:total(s), found:found(s), count:s.count, matches:s.items.filter(r=>r.key==="a")
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let view = lock.views.active["entry#List.matches"];
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "seed", 7).await;
    assert_eq!(ids(&rows(&mut owner, app, view, None).await).len(), 1);
    server.stop().await;

    let mut store =
        Store::open(sharded_path(&dir.join("directory/data"), target.0).join("space.sqlite"))
            .unwrap();
    let number = lock.relations.active["entry#List.items"];
    let relation = RelationKey {
        lineage: LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap()),
        relation: RelationId(number),
    };
    let mut row = store
        .read(|s| s.scan_relation(relation))
        .unwrap()
        .into_iter()
        .find(|row| {
            row.fields[&lock.fields[&number].active["key"]]
                == commonfabric_core_store::schema::Value::text(&"b".into())
        })
        .unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let class = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class(label)?;
            row.field_labels
                .insert(lock.fields[&number].active["note"], class);
            row.expiry = expiry.map(|t| TimestampSecs(t as i64));
            Ok(class)
        })
        .unwrap();
    assert_eq!(labels.label(class).is_none(), expiry.is_some());
    // An index has the labels of the fields that it holds, as after an event.
    let plans = store.retained_plans().unwrap();
    let plan = plans.iter().find(|p| p.header.lineage == relation.lineage);
    let def = &plan.unwrap().relations[&relation.relation];
    for index in row.visibility.keys().copied().collect::<Vec<_>>() {
        let label = row.index_label(def, index, |id| labels.class_shape(id));
        let class = labels.find_class(&label.unwrap()).unwrap();
        row.visibility.insert(index, class);
    }
    labels
        .write(&mut store, |tx| tx.upsert_row(relation, &row))
        .unwrap();
    (app, view)
}

#[tokio::test]
async fn t_view_26_unloaded_field_requires_an_expiry_binding() {
    let dir = tempfile::tempdir().unwrap();
    let deadline = now() / 1000 + 3600;
    let label = Label {
        confidentiality: vec![vec![Atom::Expires(deadline)]],
        ..Default::default()
    };
    let (app, view) = indexed_with_unmatched_note(dir.path(), label, Some(deadline)).await;
    let server = Server::start(dir.path(), 99).await;
    assert_hidden(&mut server.connect(1).await, app, view).await;
    server.stop().await;
}

#[tokio::test]
async fn t_view_26_home_grant_checks_clearance_on_unloaded_fields() {
    let dir = tempfile::tempdir().unwrap();
    let (app, view) = indexed_with_unmatched_note(dir.path(), private(), None).await;
    let server = Server::start(dir.path(), 99).await;
    // Without a Home fallback, the grant contributes no clearance check.
    let mut owner = server.connect(1).await;
    let count = unit_event(&mut owner, app, "total", 8).await;
    let session = read_session(&server, &mut owner, 1, false).await;
    let reply = multiplex::routed(
        &mut owner,
        session,
        ClientMessage::Event(count).encode().unwrap(),
    )
    .await;
    assert_eq!(
        result(&FrameMessage::decode_batch(&reply).unwrap().0),
        &Value::Number(1f64.to_bits())
    );
    let reply = multiplex::routed(&mut owner, session, subscription(app.0, app.1, view)).await;
    let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
        panic!("expected the public match")
    };
    assert_eq!(ids(&first.rows).len(), 1);
    drop(owner);

    let (home, _, _) = install_instance(
        &server,
        1,
        "main.tsx",
        &[("main.tsx", SOURCE)],
        |_| Default::default(),
        true,
    )
    .await;
    assert!(matches!(result(&home), Value::Bytes(_)));
    let mut owner = server.connect(1).await;
    let count = unit_event(&mut owner, app, "total", 9).await;
    let session = read_session(&server, &mut owner, 1, false).await;
    let reply = multiplex::routed(
        &mut owner,
        session,
        ClientMessage::Event(count).encode().unwrap(),
    )
    .await;
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    assert!(
        matches!(&frame.replies[0].kind,Outcome::Rejected { reason } if reason.class() == ReasonClass::NotFound),
        "{frame:?}"
    );
    let reply = multiplex::routed(&mut owner, session, subscription(app.0, app.1, view)).await;
    assert!(matches!(
        ServerMessage::decode(&reply).unwrap(),
        ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            ..
        })
    ));
    server.stop().await;
}

/// A press reads the space as the session's views do: also what only the person
/// may read who lent the session their access.
#[tokio::test]
async fn a_press_reads_what_the_session_may_read_for_a_person() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = indexed_with_unmatched_note(dir.path(), private(), None).await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let found = unit_event(&mut owner, app, "found", 8).await;
    let press = |n: u8| EventMessage {
        client_event_id: vec![n; 32],
        ..found.clone()
    };
    let one = Value::Number(1f64.to_bits());
    assert_eq!(result(&invoke(&mut owner, press(8)).await), &one);
    // Person 2 can write to the space, but the note is private to person 1.
    let frame = invoke(&mut server.connect(2).await, press(9)).await;
    assert!(
        matches!(receipt(&frame).disposition, Disposition::Undisclosed),
        "{frame:?}"
    );
    let session = read_session(&server, &mut owner, 10, false).await;
    let event = ClientMessage::Event(press(10)).encode().unwrap();
    let reply = multiplex::routed(&mut owner, session, event).await;
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    // The receipt goes to the sender. The comparison depends on the private
    // note, so the receipt discloses neither its outcome nor the count (CALL-16).
    assert!(
        matches!(receipt(&frame).disposition, Disposition::Undisclosed),
        "{frame:?}"
    );
    server.stop().await;

    // The grant lets the handler read the note. Check what it actually counted
    // in the labeled receipt before delivery to the sender (IDENT-24).
    let store = Store::open(instance_bindings::database(dir.path(), app.0)).unwrap();
    let batch = store
        .read(|s| {
            let head = s.image_positions()?;
            commonfabric_core_store::log::read_batch(s, head.generation, head.batch)
        })
        .unwrap()
        .unwrap();
    let [event] = batch.events.as_slice() else {
        panic!("Expected one press")
    };
    assert_eq!(event.principal, id(2));
    let commonfabric_core_store::log::EventOutcome::Invocation { receipt, .. } = &event.outcome
    else {
        panic!("{:?}", event.outcome)
    };
    assert!(
        matches!(&receipt.disposition, Disposition::Committed { result: Shown::Value(n), .. } if *n == one),
        "{receipt:?}"
    );
}

#[tokio::test]
async fn t_core_18_sqlite_row_seek_observes_staged_changes_and_withheld_nonmatches() {
    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use commonfabric_core_store::schema::{RelationKey, Value as Column};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={items:Default<{key:string,n:number}[],[]>};
const seed=handler<void,State>((_,s)=>{
    for (const key of ["a","a","other"]) s.items.push({key,n:1});
});
const edit=handler<void,State>((_,s)=>{
    const a=s.items.find(r=>r.key==="a");
    if (a===undefined) throw new Error("missing first");
    a.n=2;
    a.key="b";
    const second=s.items.find(r=>r.key==="a");
    if (second===undefined) throw new Error("missing second");
    s.items.remove(second);
    s.items.push({key:"b",n:3});
    const both=s.items.filter(r=>r.key==="b");
    if (both.length!==2) throw new Error("wrong count");
    let expected=2;
    for (const item of both) {
        if (item.n!==expected) throw new Error("wrong order");
        expected=expected+1;
    }
    if (s.items.find(r=>r.key==="a")!==undefined) throw new Error("stale key");
});
const count=handler<void,State>((_,s)=>s.items.filter(r=>r.key==="b").length);
export const List=pattern((s:PatternState<State>)=>({seed:seed(s),edit:edit(s),count:count(s)}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "seed", 7).await;
    invoke_unit(&mut owner, app, "edit", 8).await;
    server.stop().await;

    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let number = lock.relations.active["entry#List.items"];
        let relation = RelationKey {
            lineage: LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap()),
            relation: RelationId(number),
        };
        let plan = store
            .retained_plans()
            .unwrap()
            .into_iter()
            .find(|p| p.header.lineage == relation.lineage)
            .unwrap();
        for name in ["edit", "count"] {
            let verb = plan
                .interface
                .verbs
                .values()
                .find(|v| v.name.current.index_key() == name.as_bytes())
                .unwrap();
            let seeks = commonfabric_core_exec::eval::indexed::handler_reads(
                &plan,
                &plan.handlers[&verb.handler],
            )
            .unwrap()
            .seeks;
            assert!(seeks.iter().any(|(r, _)| *r == relation.relation), "{name}");
        }
        let key = lock.fields[&number].active["key"];
        let mut rows = store.read(|s| s.scan_relation(relation)).unwrap();
        rows.sort_by_key(|r| r.occurrence.clone());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].fields[&key], Column::text(&"b".into()));
        assert_eq!(rows[2].fields[&key], Column::text(&"b".into()));
        let row = &mut rows[1];
        assert_eq!(row.fields[&key], Column::text(&"other".into()));
        let class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(private()))
            .unwrap();
        row.labels.existence = class;
        assert!(!row.visibility.is_empty());
        for visibility in row.visibility.values_mut() {
            *visibility = class;
        }
        store.write(|w| w.upsert(relation, row)).unwrap();
    }
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let count = unit_event(&mut owner, app, "count", 9).await;
    assert_eq!(
        result(&invoke(&mut owner, count).await),
        &Value::Number(2f64.to_bits())
    );
    // A public bound is sent only what everyone may read.
    commit(
        &mut owner,
        target,
        11,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    let (mut bounded, _) = server
        .scoped(
            1,
            vec![],
            Some(
                Scope {
                    reads: Some(vec![]),
                    ..Scope::ALL
                }
                .encode()
                .unwrap(),
            ),
        )
        .await;
    let mut viewer = server.connect(2).await;
    let count = unit_event(&mut viewer, app, "count", 11).await;
    let hidden = invoke(&mut viewer, count).await;
    assert!(
        matches!(receipt(&hidden).disposition, Disposition::Undisclosed),
        "{hidden:?}"
    );
    let count = unit_event(&mut bounded, app, "count", 10).await;
    let hidden = invoke(&mut bounded, count).await;
    assert!(
        matches!(receipt(&hidden).disposition, Disposition::Undisclosed),
        "{hidden:?}"
    );
    server.stop().await;
}

/// A private connector list keeps its source caveat through a sorted page.
#[tokio::test]
async fn a_sorted_window_delivers_caveated_rows_only_to_their_reader() {
    use commonfabric_core_kernel::{
        Access, Clearance, LabelDictionary, PROMPT_RISK, Recipient, make_principal,
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerSpace,
    type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Readers = readonly [
    {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal},
    {type:"https://commonfabric.org/cfc/atom/Caveat";kind:"prompt-injection-risk-unscreened";
     source:"cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a"}
];
type Item = {until:number;at:number;title:string};
type State = {items:PerSpace<Confidential<Default<Item[],[]>,Readers>>};
const seed = handler<void,State>((_,s)=>{
    s.items.push({until:0,at:1,title:"old"});
    s.items.push({until:0,at:3,title:"newest"});
    s.items.push({until:1,at:4,title:"other"});
    s.items.push({until:0,at:2,title:"second"});
});
export const List = pattern((s:PatternState<State>)=>({
    seed:seed(s),
    recent:s.items.filter(r=>r.until===0).toSorted((a,b)=>b.at-a.at).slice(0,2)
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let view = lock.views.active["entry#List.recent"];
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "seed", 7).await;
    let request = Describe {
        request_id: 1,
        space: app.0,
        instance: app.1,
    };
    let description =
        Described::decode(&exchange(&mut owner, request.encode().unwrap()).await).unwrap();
    assert!(
        description
            .indexes
            .iter()
            .any(|i| i.expression.starts_with("recent filter(")
                && i.keys.iter().any(|key| key.ends_with(" desc")))
    );

    let user = Atom::User(did(&id(1)));
    let reader = |person| {
        Clearance::new(
            &make_principal(0, &[Atom::User(did(&id(person)))]),
            &[],
            Default::default(),
            None,
        )
    };
    let check = |page: &[u8], reader: Clearance| {
        let display = reader.clone().for_labeled_delivery();
        let mut list = super::older_indexes::Lists::default();
        list.apply(page, false);
        assert_eq!(list.texts(), ["newest", "second"]);
        let edits = commonfabric_core_abi::decode_projection(page, false).unwrap();
        let mut labels = LabelDictionary::new();
        let mut titles = 0;
        for edit in edits.values().flatten() {
            let Edit::Update { fields, .. } = edit else {
                continue;
            };
            for field in fields.values().flatten() {
                if matches!(&field.value, Some(Value::Text(_))) {
                    titles += 1;
                    let label = &field.labels[0];
                    assert!(label.confidentiality.contains(&vec![user.clone()]));
                    assert!(label.confidentiality.contains(&vec![Atom::Caveat {
                        kind: PROMPT_RISK.into(),
                        source: [42; 32],
                    }]));
                    assert!(!label.fits_unlabeled_action());
                    let stored = labels.intern(label.clone()).unwrap();
                    assert!(
                        labels.can_access_id(&display, &stored).unwrap(),
                        "{label:?}"
                    );
                    assert!(!labels.can_access_id(&reader, &stored).unwrap());
                    assert!(matches!(
                        labels.may_send(&display, &stored, Recipient::Service),
                        Ok(Access::Refused(_))
                    ));
                }
            }
        }
        assert_eq!(titles, 2);
    };
    check(&rows(&mut owner, app, view, None).await, reader(1));
    let mut other = server.connect(2).await;
    assert_hidden(&mut other, app, view).await;
    for restricted in [false, true] {
        let session = read_session(&server, &mut owner, 10, restricted).await;
        let reply = multiplex::routed(&mut owner, session, subscription(app.0, app.1, view)).await;
        match ServerMessage::decode(&reply).unwrap() {
            ServerMessage::First(first) if !restricted => {
                check(
                    &first.rows,
                    reader(2).or_as(std::slice::from_ref(&user), None),
                );
            }
            ServerMessage::Refusal(_) if restricted => (),
            other => panic!("unexpected delegated read {other:?}"),
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn personal_windows_and_handler_seeks_use_only_the_callers_rows() {
    use commonfabric_core_exec::eval::indexed::{handler_reads, sorted_window};
    use commonfabric_core_ir::plan::{LineageId, RelationId, ViewId};
    use commonfabric_core_store::{
        binding::{RowScope, Window},
        schema::{Index, RelationKey, Value as Column},
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
type Item={key:string,n:number,body:string};
type State={items:PerUser<Default<Item[],[]>>};
const seed=handler<{n:number},State>(({n},s)=>{s.items.push({key:"hit",n,body:""});});
const find=handler<void,State>((_,s)=>{const item=s.items.find(r=>r.key==="hit"); if(item===undefined) throw new Error("absent"); const before=item.n; item.n=before+10; return before;});
export const List=pattern((s:PatternState<State>)=>({
    seed:seed(s), find:find(s),
    recent:s.items.filter(r=>r.key==="hit").toSorted((a,b)=>b.n-a.n).slice(0,3)
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let view = lock.views.active["entry#List.recent"];
    for viewer in [1, 2] {
        let mut socket = server.connect(viewer).await;
        super::part_lookups::call(
            &mut socket,
            app,
            "seed",
            7,
            vec![(
                "n",
                commonfabric_core_protocol::argument::Argument::Number(
                    commonfabric_core_ir::plan::Number::new(f64::from(viewer)),
                ),
            )],
        )
        .await;
    }
    server.stop().await;
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let number = lock.relations.active["entry#List.items"];
        let key = RelationKey {
            lineage: LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap()),
            relation: RelationId(number),
        };
        let plan = store
            .retained_plans()
            .unwrap()
            .into_iter()
            .find(|p| p.header.lineage == key.lineage)
            .unwrap();
        let recent = sorted_window(&plan, plan.views[&ViewId(view)].query).unwrap();
        let verb = plan
            .interface
            .verbs
            .values()
            .find(|v| v.name.current.index_key() == b"find")
            .unwrap();
        let reads = handler_reads(&plan, &plan.handlers[&verb.handler]).unwrap();
        let (_, index) = reads
            .seeks
            .iter()
            .find(|(r, _)| *r == key.relation)
            .unwrap();
        let key_field = lock.fields[&number].active["key"];
        let number_field = lock.fields[&number].active["n"];
        let seeds = store.read(|s| s.scan_relation(key)).unwrap();
        assert_eq!(seeds.len(), 2);
        assert_ne!(seeds[0].owner, seeds[1].owner);
        let mut item = seeds[0].clone();
        let scope = RowScope {
            owner: item.owner,
            partition: item.partition,
        };
        assert_ne!(scope.partition, 0);
        item.fields.insert(key_field, Column::text(&"miss".into()));
        // The bodies alone exceed 32 MiB. Neither the window nor the
        // handler needs to materialize any of the nonmatching rows.
        let body = "x".repeat(3_500);
        item.fields.insert(
            lock.fields[&number].active["body"],
            Column::text(&body.as_str().into()),
        );
        for start in (1..=10_000u64).step_by(100) {
            store
                .write(|writer| {
                    for n in start..start + 100 {
                        item.id[..8].copy_from_slice(&n.to_be_bytes());
                        item.occurrence = Some(n.to_be_bytes().to_vec());
                        item.fields.insert(number_field, Column::number(n as f64));
                        writer.upsert(key, &item)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let prefix = [Some(Column::text(&"hit".into()))];
        let (page, cost) = store
            .read_counted(|s| recent.seek(s, key, scope, 0, &prefix, |_| true))
            .unwrap();
        assert_eq!(page.unwrap(), [seeds[0].clone()]);
        eprintln!("10,001 personal rows, filtered window {cost:?}");
        assert!(
            cost.rows_read < 32 && cost.read_sorts == 0 && cost.read_steps < 1000,
            "{cost:?}"
        );
        let index = Index::Declared(index.0);
        let (matches, cost) = store
            .read_counted(|s| {
                let classes = s.projection_classes(key, index, 0, scope)?;
                assert_eq!(classes.len(), 1);
                s.scoped_window(
                    key,
                    Window {
                        index,
                        class: classes[0],
                        prefix: &prefix,
                        reverse: false,
                        limit: 1,
                    },
                    Some((scope, 0)),
                )
            })
            .unwrap();
        assert_eq!(matches, [seeds[0].clone()]);
        eprintln!("10,001 personal rows, handler index {cost:?}");
        assert!(
            cost.rows_read < 16 && cost.read_sorts == 0 && cost.read_steps < 500,
            "{cost:?}"
        );
    }
    let server = Server::start(dir.path(), 99).await;
    for (viewer, nonce, number) in [(1, 8, 1.), (2, 9, 2.), (1, 10, 11.)] {
        let mut socket = server.connect(viewer).await;
        let expected = Value::Number(f64::to_bits(number));
        let page = rows(&mut socket, app, view, None).await;
        assert_eq!(ids(&page).len(), 1);
        assert_value(&page, expected.clone());
        let find = unit_event(&mut socket, app, "find", nonce).await;
        assert_eq!(result(&invoke(&mut socket, find).await), &expected);
    }
    server.stop().await;
}

#[tokio::test]
async fn t_view_26_first_rows_use_full_comparators_and_fall_back_for_nan() {
    use commonfabric_core_exec::eval::indexed::sorted_window;
    use commonfabric_core_ir::plan::{LineageId, RelationId, ViewId};
    use commonfabric_core_store::schema::{RelationKey, Value as Column};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Item { group:string; name:string; priority:number; sentAt:number }
type State={items:Default<Item[],[]>};
const seed=handler<void,State>((_,s)=>{
    for (const sentAt of [1,2,3,4]) {
        const name=sentAt===1?"first":sentAt===2?"alpha":sentAt===3?"winner":"last";
        const priority=sentAt===1 || sentAt===4 ? 1 : 2;
        s.items.push({group:"x",name,priority,sentAt});
    }
});
const recent=(a:Item,b:Item)=>b.sentAt-a.sentAt;
const priority=(a:Item,b:Item)=>b.priority-a.priority || b.sentAt-a.sentAt;
const byName=(a:Item,b:Item)=>a.name<b.name?-1:a.name>b.name?1:0;
export const List=pattern((s:PatternState<State>)=>{
    const {items}=s;
    const groups=[...new Set(items.map(r=>r.group))];
    return {
        seed:seed(s),
        recent:groups.map(g=>items.filter(r=>r.group===g).toSorted(recent)[0]).map(r=>r.name),
        priority:groups.map(g=>items.filter(r=>r.group===g).toSorted(priority)[0]).map(r=>r.name),
        byName:groups.map(g=>items.filter(r=>r.group===g).toSorted(byName)[0]).map(r=>r.name)
    };
});
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "seed", 7).await;
    let view = |name: &str| lock.views.active[&format!("entry#List.{name}")];
    for (name, winner) in [
        ("priority", "winner"),
        ("byName", "alpha"),
        ("recent", "last"),
    ] {
        let page = rows(&mut owner, app, view(name), None).await;
        assert_eq!(ids(&page).len(), 1);
        assert_value(&page, Value::text(&winner.into()));
    }
    server.stop().await;
    {
        let mut store = Store::open(
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite"),
        )
        .unwrap();
        let number = lock.relations.active["entry#List.items"];
        let key = RelationKey {
            lineage: LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap()),
            relation: RelationId(number),
        };
        let plan = store
            .retained_plans()
            .unwrap()
            .into_iter()
            .find(|p| p.header.lineage == key.lineage)
            .unwrap();
        let window = |name| sorted_window(&plan, plan.views[&ViewId(view(name))].query);
        assert!(window("priority").is_none() && window("byName").is_none());
        let recent = window("recent").unwrap();
        assert!(recent.first.is_some() && !recent.sorted && recent.rows.is_none());
        let seek = |store: &Store| {
            store
                .read(|s| {
                    recent.seek(
                        s,
                        key,
                        commonfabric_core_store::binding::RowScope::space(app.1),
                        0,
                        &[],
                        |_| true,
                    )
                })
                .unwrap()
        };
        assert_eq!(seek(&store).unwrap().len(), 1);
        let mut first = store
            .read(|s| s.scan_relation(key))
            .unwrap()
            .into_iter()
            .min_by_key(|r| r.occurrence.clone())
            .unwrap();
        first.fields.insert(
            lock.fields[&number].active["sentAt"],
            Column::number(f64::NAN),
        );
        store.write(|w| w.upsert(key, &first)).unwrap();
        assert!(seek(&store).is_none());
    }
    let server = Server::start(dir.path(), 99).await;
    let page = rows(&mut server.connect(1).await, app, view("recent"), None).await;
    assert_eq!(ids(&page).len(), 1);
    assert_value(&page, Value::text(&"first".into()));
    server.stop().await;
}

async fn stated(server: &Server, signer: u8, reads: &[u8]) -> Socket {
    let scope = Scope {
        reads: Some(reads.iter().map(|&n| key(n).did().clone()).collect()),
        ..Scope::ALL
    };
    let (socket, welcome) = server
        .scoped(signer, vec![], Some(scope.encode().unwrap()))
        .await;
    assert!(matches!(welcome, Control::Welcome { .. }), "{welcome:?}");
    socket
}

/// D38, IDENT-17 and CALL-16. Data written with no label is governed by its
/// space, so a session's bound has to admit the space's readers.
#[tokio::test]
async fn a_bound_below_the_spaces_readers_is_sent_nothing_the_space_governs() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,searchText,type PatternState,type Default,type AdmitsSender}
    from "@commonfabric/pattern-language";
type State={notes:Default<{text:string}[],[]>};
const add=handler<AdmitsSender<void>,State>((_,s)=>{s.notes.push({text:"note"});});
const count=handler<void,State>((_,s)=>s.notes.length);
export const Notes=pattern((s:PatternState<State>)=>({
    add:add(s),count:count(s),notes:s.notes.map(n=>n.text),
    hits:searchText(s.notes,"note",{fields:n=>[n.text]}).map(hit=>hit.score)
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let notes = lock.views.active["entry#Notes.notes"];
    let hits = lock.views.active["entry#Notes.hits"];
    let mut owner = server.connect(1).await;
    let add = unit_event(&mut owner, app, "add", 0).await;
    let count = unit_event(&mut owner, app, "count", 0).await;
    let call = |m: &EventMessage, n: u8| EventMessage {
        client_event_id: vec![n; 32],
        ..m.clone()
    };
    let lookup = |m: &EventMessage, n: u8| {
        OutcomeQuery {
            request_id: 10,
            space_id: app.0,
            target: m.outcome_target().unwrap(),
            client_event_id: [n; 32],
        }
        .encode()
        .unwrap()
    };
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    let mut expected = 0;

    // Person 1 owns the space and person 2 writes to it. Person 7 has no role.
    for (n, bound, admitted) in [
        (20, &[][..], false),
        (30, &[7][..], false),
        (40, &[1][..], true),
        (50, &[2][..], true),
        (60, &[7, 2][..], true),
    ] {
        let mut s = stated(&server, 1, bound).await;
        let described = Described::decode(&exchange(&mut s, describe.clone()).await);
        assert_eq!(described.is_some(), admitted, "{bound:?}");
        for (at, view) in [(app, notes), (app, hits), (target, 1), (target, 2)] {
            if admitted {
                subscribe(&mut s, at, view).await;
            } else {
                assert_hidden(&mut s, at, view).await;
            }
        }

        // The write is accepted under every bound. Its outcome is data of the
        // space, both in the reply and in a later lookup.
        let frame = invoke(&mut s, call(&add, n)).await;
        expected += 1;
        let reply = invoke(&mut s, call(&count, n + 1)).await;
        let found = Settled::decode(&exchange(&mut s, lookup(&add, n)).await);
        let state = found.unwrap().state;
        let SettledState::Found(found) = state else {
            panic!("{bound:?} {state:?} {frame:?}")
        };
        for outcome in [receipt(&frame), receipt(&reply), &found] {
            assert_eq!(
                matches!(outcome.disposition, Disposition::Undisclosed),
                !admitted,
                "{bound:?} {outcome:?}"
            );
        }
        assert_eq!(
            ids(&rows(&mut owner, app, notes, None).await).len(),
            expected
        );
    }

    // A read delegation has a bound of its own. Person 2 holds it, and would
    // read the space directly while still its writer.
    commit(&mut owner, target, 69, SpaceVerb::Revoke(person(2))).await;
    for restricted in [false, true] {
        // Its live updates stay off the connection the other steps use.
        let mut carrier = server.connect(1).await;
        let session = read_session(&server, &mut carrier, 10, restricted).await;
        let bytes = subscription(app.0, app.1, notes);
        let reply = multiplex::routed(&mut carrier, session, bytes).await;
        match ServerMessage::decode(&reply).unwrap() {
            ServerMessage::First(_) => assert!(!restricted),
            ServerMessage::Refusal(_) => assert!(restricted),
            other => panic!("{other:?}"),
        }
    }

    // A `sender` is no reader, and is still shown its own outcome (SHARE-15).
    let sender = SpaceVerb::Grant(person(3), Role::Sender);
    commit(&mut owner, target, 70, sender).await;
    let mut s = stated(&server, 3, &[3]).await;
    let frame = invoke(&mut s, call(&add, 71)).await;
    assert_eq!(result(&frame), &Value::Unit);
    let mut s = stated(&server, 3, &[]).await;
    let frame = invoke(&mut s, call(&add, 72)).await;
    assert!(matches!(
        receipt(&frame).disposition,
        Disposition::Undisclosed
    ));

    // A public bound follows the `everyone` entry, on a held subscription too.
    let everyone = |role| match role {
        Some(role) => SpaceVerb::Grant(Subject::Everyone, role),
        None => SpaceVerb::Revoke(Subject::Everyone),
    };
    commit(&mut owner, target, 80, everyone(Some(Role::Reader))).await;
    let mut held = stated(&server, 1, &[]).await;
    assert!(Described::decode(&exchange(&mut held, describe).await).is_some());
    let first = subscribe(&mut held, app, notes).await;
    assert_value(&first.rows, Value::text(&"note".into()));
    commit(&mut owner, target, 81, everyone(None)).await;
    assert_eq!(
        result(&invoke(&mut owner, call(&add, 82)).await),
        &Value::Unit
    );
    // The refusal of this request ends what the session was sent before it.
    let marker = Describe {
        space: app.0,
        instance: app.1,
        request_id: 99,
    }
    .encode()
    .unwrap();
    held.send(Message::Binary(marker.into())).await.unwrap();
    loop {
        let bytes = receive(&mut held).await;
        assert!(!contains_value(&bytes, Value::text(&"note".into())));
        if let Ok(ServerMessage::Refusal(r)) = ServerMessage::decode(&bytes)
            && r.request_id == 99
        {
            break;
        }
    }
    server.stop().await;
}

/// Whether the reply to an event says that its target was not found.
fn not_found(frame: &FrameMessage) -> bool {
    matches!(
        &frame.outcomes[0].kind,
        Outcome::Refused { reason } | Outcome::Rejected { reason }
            if reason.class() == ReasonClass::NotFound
    )
}

/// The root is no exception to what a bounded session may write to. A person
/// with no role is refused as before.
#[tokio::test]
async fn a_public_bound_writes_to_the_root_of_a_private_space() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={notes:Default<{text:string}[],[]>};
const add=handler<void,State>((_,s)=>{s.notes.push({text:"note"});});
export const Notes=pattern((s:PatternState<State>)=>({add:add(s),notes:s.notes.map(n=>n.text)}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        true,
    )
    .await;
    let app = (target.0, created(&frame));
    let notes = lock.views.active["entry#Notes.notes"];
    let mut owner = server.connect(1).await;
    let add = unit_event(&mut owner, app, "add", 90).await;
    let mut open = stated(&server, 1, &[]).await;
    assert_hidden(&mut open, app, notes).await;
    let frame = invoke(&mut open, add.clone()).await;
    assert!(matches!(
        receipt(&frame).disposition,
        Disposition::Undisclosed
    ));
    assert_eq!(ids(&rows(&mut owner, app, notes, None).await).len(), 1);

    // The verbs of the space itself still need a bound that names the person.
    let mut name = unit_event(&mut owner, target, "leave", 91).await;
    name.handler = SpaceVerbId::Name as u32;
    let notebook = Value::text(&"notebook".into());
    name.arguments = arguments(&[(1, notebook), (2, Value::Bytes(app.1.to_vec()))].into()).unwrap();
    assert!(not_found(&invoke(&mut open, name).await));

    let mut stranger = stated(&server, 7, &[]).await;
    assert!(not_found(&invoke(&mut stranger, add).await));
    server.stop().await;
}

/// A verb can send an event to the instance that an input names. Whether the
/// input names one, and whether that instance is there, is data of the space.
#[tokio::test]
async fn a_bound_below_the_spaces_readers_hides_where_a_verb_sends_its_event() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
interface Counter {n:number;put:Verb<{by:number}>}
type CountState={n:Default<number,0>};
const put=handler<{by:number},CountState>(({by},s)=>{s.n=s.n+by;});
export const Count=pattern<CountState,Counter>((s:PatternState<CountState>)=>({
    n:s.n,put:put(s),[UI]:<p>{s.n}</p>
}));
type State={count?:InstanceRef<Counter>};
const start=handler<void,State>((_,s)=>{
    const count: InstanceRef<Counter> = Count({n:0});
    s.count=count;
});
const add=handler<void,State>((_,{count})=>{
    if (count===undefined) throw new Error("Not started.");
    count.put({by:1});
});
export const Board=pattern((s:PatternState<State>)=>({
    n:s.count?.n??0,start:start(s),add:add(s)
}));
"#;
    let (frame, _, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let path = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let instances = || -> std::collections::BTreeSet<[u8; 32]> {
        let db = rusqlite::Connection::open(&path).unwrap();
        let mut query = db.prepare("SELECT id FROM instances").unwrap();
        let ids = query.query_map([], |row| row.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    };
    let before = instances();
    let mut owner = server.connect(1).await;
    let add = unit_event(&mut owner, app, "add", 0).await;
    let call = |n: u8| EventMessage {
        client_event_id: vec![n; 32],
        ..add.clone()
    };
    let hidden = async |server: &Server, n: u8| {
        let mut open = stated(server, 1, &[]).await;
        let frame = invoke(&mut open, call(n)).await;
        assert!(
            matches!(receipt(&frame).disposition, Disposition::Undisclosed),
            "{frame:?}"
        );
    };

    hidden(&server, 20).await;
    invoke_unit(&mut owner, app, "start", 21).await;
    hidden(&server, 22).await;
    assert_eq!(result(&invoke(&mut owner, call(23)).await), &Value::Unit);
    let made: Vec<_> = instances().difference(&before).copied().collect();
    let [counter] = made[..] else {
        panic!("{made:?}")
    };
    server.stop().await;

    // Only person 2 may know of the counter now.
    {
        let mut store = Store::open(&path).unwrap();
        let label = Label {
            confidentiality: vec![vec![Atom::User(did(&id(2)))]],
            ..Default::default()
        };
        let class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(label))
            .unwrap();
        let counter = commonfabric_core_ir::identity::Id::from_bytes(counter);
        store.write(|w| w.label_instance(counter, class)).unwrap();
    }
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    // The session learns the instance's address again before it names it.
    unit_event(&mut owner, app, "add", 0).await;
    assert!(not_found(&invoke(&mut owner, call(24)).await));
    hidden(&server, 25).await;
    server.stop().await;
}

/// Sends a request about a file of space 10.
pub(super) async fn post(
    addr: SocketAddr,
    token: &[u8],
    path: &str,
    body: &[u8],
) -> (u16, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "POST /api/{path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nAuthorization: Bearer {}\r\nX-CF-Space: {}\r\nContent-Type: image/png\r\nConnection: close\r\n\r\n",
        body.len(),
        hex::encode(token),
        hex::encode(id(10)),
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    let end = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap() + 4;
    let status = std::str::from_utf8(&bytes[9..12]).unwrap();
    (status.parse().unwrap(), bytes[end..].to_vec())
}

/// A file is fetched over HTTP through a view the session was sent. The fetch
/// tests the session's bound again.
#[tokio::test]
async fn a_public_bound_loses_a_delivered_file_when_the_space_becomes_private() {
    use commonfabric_core_protocol::argument::{Argument, BlobRef, encode_arguments};

    let dir = tempfile::tempdir().unwrap();
    let policy = serde_json::json!({
        "creators": {(did(&id(1))): 2},
        "max_file_bytes": 16,
        "max_pending_file_bytes": 16,
        "upload_lifetime_ms": 60_000,
    });
    fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type BlobRef,type PatternState,type Default}
    from "@commonfabric/pattern-language";
type State={files:Default<{file:BlobRef}[],[]>};
const add=handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file});});
export const Files=pattern((s:PatternState<State>)=>({
    add:add(s),files:s.files.map(f=>({file:f.file}))
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let app = (target.0, created(&frame));
    let view = lock.views.active["entry#Files.files"];
    let (mut owner, welcome) = server.open(1, vec![]).await;
    let Control::Welcome { token, .. } = welcome else {
        panic!("{welcome:?}")
    };
    let (status, reply) = post(server.addr, token.as_ref(), "upload", b"picture").await;
    assert_eq!(status, 200);
    let reply: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    let file = BlobRef {
        space: id(10),
        hash: content_hash(b"picture"),
        size: 7,
        media_type: "image/png".into(),
        upload: None,
    };
    let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
    let mut add = unit_event(&mut owner, app, "add", 7).await;
    add.arguments = encode_arguments(&[(0, Argument::Blob(Box::new(file), code))].into()).unwrap();
    assert_eq!(result(&invoke(&mut owner, add).await), &Value::Unit);

    let everyone = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
    commit(&mut owner, target, 8, everyone).await;
    let scope = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (mut bounded, welcome) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    let Control::Welcome { token, .. } = welcome else {
        panic!("{welcome:?}")
    };
    let first = subscribe(&mut bounded, app, view).await;
    let edits = commonfabric_core_abi::decode_projection(&first.rows, false).unwrap();
    let (row, column, path) = edits
        .values()
        .flatten()
        .find_map(|edit| {
            let Edit::Update { id, fields, .. } = edit else {
                return None;
            };
            fields
                .iter()
                .find_map(|(column, field)| match field.as_ref()?.value.as_ref()? {
                    Value::Blob(_) => Some((*id, *column, vec![])),
                    Value::Record(_) => Some((*id, *column, vec![0])),
                    _ => None,
                })
        })
        .unwrap();
    let at = serde_json::json!({
        "space": hex::encode(app.0),
        "instance": hex::encode(app.1),
        "view": view,
        "row": hex::encode(row.as_bytes()),
        "column": column,
        "path": path,
    })
    .to_string();
    let fetched = post(server.addr, token.as_ref(), "fetch", at.as_bytes()).await;
    assert_eq!(fetched, (200, b"picture".to_vec()));

    commit(&mut owner, target, 9, SpaceVerb::Revoke(Subject::Everyone)).await;
    let (status, body) = post(server.addr, token.as_ref(), "fetch", at.as_bytes()).await;
    assert_eq!(status, 404);
    assert!(!body.windows(7).any(|w| w == b"picture"));
    server.stop().await;
}
