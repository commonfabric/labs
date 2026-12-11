//! Counts executed SQLite snapshot loads while checking viewer-specific reads.

use std::{cell::Cell, collections::BTreeMap, path::Path, sync::Arc};

use serde_json::{Value, json};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{Program, Store, Turn, batch_tests::TempDirectory};
use crate::{Event, Result, sequencer::Admission};

const POLL: &str = "lunch_poll";
const HOME: &str = "home";
const CHAT: &str = "fabrichat";

thread_local! {
    static SNAPSHOT_LOADS: Cell<usize> = const { Cell::new(0) };
}

fn count_snapshot_load(sql: &str) {
    if sql
        .trim_start()
        .starts_with("SELECT relation,row_key,body FROM rows")
    {
        SNAPSHOT_LOADS.set(SNAPSHOT_LOADS.get() + 1);
    }
}

fn programs() -> BTreeMap<String, Program> {
    [
        (POLL, crate::LUNCH_POLL_PLAN, false, true),
        (HOME, crate::HOME_PLAN, true, false),
        (CHAT, crate::FABRICHAT_PLAN, false, false),
    ]
    .map(|(name, plan, private, predict)| {
        let plan = serde_json::from_str(plan).unwrap();
        let program = Program::load(plan, private, predict).unwrap();
        (name.to_owned(), program)
    })
    .into()
}

fn open(path: &Path) -> Store {
    let mut store = Store::open(path, programs()).unwrap();
    store.db.trace(Some(count_snapshot_load));
    store
}

struct Viewer {
    id: String,
    token: String,
}

impl Viewer {
    fn register(store: &Store) -> Self {
        let (id, token) = store.register().unwrap();
        Self { id, token }
    }

    fn event(
        &self,
        store: &mut Store,
        workload: &str,
        action: &str,
        args: Value,
        id: Uuid,
        instance: Option<crate::InstanceId>,
    ) -> Turn {
        let (reply, _) = oneshot::channel();
        let admission = Admission {
            fence: None,
            incoming: None,
            attachments: None,
            token: Some(self.token.clone()),
            event: Event {
                id,
                workload: workload.into(),
                action: action.into(),
                args,
                instance,
            },
            reply,
        };
        let turn = store.submit(&[admission]).unwrap().pop().unwrap().unwrap();
        assert_eq!(turn.status, 200, "{}", turn.reply);
        turn
    }

    fn read(
        &self,
        store: &mut Store,
        workload: &str,
        instance: Option<crate::InstanceId>,
        loads: usize,
    ) -> Result<Turn> {
        SNAPSHOT_LOADS.set(0);
        let turn = store.read(workload, &self.id, instance);
        assert_eq!(
            SNAPSHOT_LOADS.get(),
            loads,
            "Snapshot queries for {workload} {instance:?}",
        );
        turn
    }
}

#[test]
fn public_image_advances_without_a_rescan_and_marks_are_viewer_specific() {
    let directory = TempDirectory::new();
    let mut store = open(&directory.0.join("public.sqlite"));
    let [ada, bea, cy] = std::array::from_fn(|_| Viewer::register(&store));
    for (actor, name) in [(&ada, "Ada"), (&bea, "Bea"), (&cy, "Cy")] {
        actor.event(
            &mut store,
            POLL,
            "join",
            json!({"name":name}),
            Uuid::new_v4(),
            None,
        );
    }
    let red = json!({"optionId":"noodles","color":"red"});
    let yellow = json!({"optionId":"noodles","color":"yellow"});
    let original = Uuid::new_v4();
    let receipt = ada.event(&mut store, POLL, "cast", red.clone(), original, None);
    bea.event(
        &mut store,
        POLL,
        "cast",
        yellow.clone(),
        Uuid::new_v4(),
        None,
    );

    let a = ada.read(&mut store, POLL, None, 1).unwrap().reply;
    let b = bea.read(&mut store, POLL, None, 0).unwrap().reply;
    let c = cy.read(&mut store, POLL, None, 0).unwrap().reply;
    assert_eq!(a["view"]["ownVotes"], json!([red]));
    assert_eq!(b["view"]["ownVotes"], json!([yellow]));
    assert_eq!(c["view"]["ownVotes"], json!([]));
    for (actor, view) in [(&ada, &a), (&bea, &b), (&cy, &c)] {
        assert_eq!(view["prediction"]["actor"]["id"], actor.id);
        assert_eq!(view["prediction"]["snapshot"], a["prediction"]["snapshot"]);
        assert_eq!(view["view"]["ranking"], a["view"]["ranking"]);
        assert_eq!(
            view["view"]["tallies"],
            json!({
                "red":[{"key":"noodles","count":1}],
                "yellow":[{"key":"noodles","count":1}],
                "green":[]
            })
        );
    }

    let replay = ada.event(&mut store, POLL, "cast", red.clone(), original, None);
    assert_eq!(replay.reply, receipt.reply);
    assert!(replay.change.is_none());
    let no_change = ada.event(
        &mut store,
        POLL,
        "join",
        json!({"name":"Ada"}),
        Uuid::new_v4(),
        None,
    );
    assert!(no_change.change.is_none());
    assert_eq!(no_change.reply["revision"], a["revision"]);
    assert_eq!(cy.read(&mut store, POLL, None, 0).unwrap().reply, c);

    let green = json!({"optionId":"noodles","color":"green"});
    let saved = ada.event(
        &mut store,
        POLL,
        "cast",
        green.clone(),
        Uuid::new_v4(),
        None,
    );
    let next_b = bea.read(&mut store, POLL, None, 0).unwrap().reply;
    let next_a = ada.read(&mut store, POLL, None, 0).unwrap().reply;
    let next_c = cy.read(&mut store, POLL, None, 0).unwrap().reply;
    assert_eq!(next_b["revision"], saved.reply["revision"]);
    assert_eq!(next_b["view"]["ownVotes"], json!([yellow]));
    assert_eq!(next_a["view"]["ownVotes"], json!([green]));
    assert_eq!(next_c["view"]["ownVotes"], json!([]));
    assert_eq!(
        next_c["view"]["tallies"],
        json!({
            "red":[],
            "yellow":[{"key":"noodles","count":1}],
            "green":[{"key":"noodles","count":1}]
        })
    );

    store.reopen().unwrap();
    store.db.trace(Some(count_snapshot_load));
    assert_eq!(cy.read(&mut store, POLL, None, 1).unwrap().reply, next_c);
    assert_eq!(ada.read(&mut store, POLL, None, 0).unwrap().reply, next_a);
    assert_eq!(bea.read(&mut store, POLL, None, 0).unwrap().reply, next_b);
}

#[test]
fn private_reads_do_not_reuse_or_replace_the_shared_snapshot() {
    let directory = TempDirectory::new();
    // This fixture checks that private rooms can never reuse the all-public
    // General preparation. The retained room predates per-actor checkboxes.
    let mut plans = programs();
    let retained: Value = serde_json::from_str(include_str!(
        "../../../../../row-patterns/playable/history/fabrichat-v7.json"
    ))
    .unwrap();
    let mut room = Program::load(retained["plan"].clone(), false, false).unwrap();
    let admission = super::room_access::Admission::OwnerSelectedRoster;
    admission.verify(&room).unwrap();
    room.room_admission = Some(admission);
    plans.insert(CHAT.to_owned(), room);
    let home = plans.get_mut(HOME).unwrap();
    let source: super::room_directory::Personal = serde_json::from_value(json!({
        "destination": CHAT,
        "relation": "privateRooms",
        "idField": "id",
        "titleField": "title",
    }))
    .unwrap();
    source.verify(home).unwrap();
    home.personal_room_source = Some(source);
    let mut store = Store::open(&directory.0.join("private.sqlite"), plans).unwrap();
    store.db.trace(Some(count_snapshot_load));
    let [ada, bea] = std::array::from_fn(|_| Viewer::register(&store));
    for (actor, name) in [(&ada, "Ada"), (&bea, "Bea")] {
        actor.event(
            &mut store,
            HOME,
            "editProfile",
            json!({"name":name,"bio":""}),
            Uuid::new_v4(),
            None,
        );
    }
    ada.event(
        &mut store,
        HOME,
        "addRoom",
        json!({"title":"Synthetic room"}),
        Uuid::new_v4(),
        None,
    );
    let home = ada.read(&mut store, HOME, None, 1).unwrap();
    let room = crate::InstanceId::try_from(
        home.reply["view"]["privateRooms"][0]["$key"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
    .unwrap();
    ada.event(
        &mut store,
        CHAT,
        "send",
        json!({"text":"Synthetic private message"}),
        Uuid::new_v4(),
        Some(room),
    );
    let general = bea.read(&mut store, CHAT, None, 1).unwrap().reply;

    for _ in 0..2 {
        let ada_home = ada.read(&mut store, HOME, None, 1).unwrap().reply;
        let bea_home = bea.read(&mut store, HOME, None, 1).unwrap().reply;
        assert_eq!(ada_home["view"]["profile"]["name"], "Ada");
        assert_eq!(bea_home["view"]["profile"]["name"], "Bea");
        assert_eq!(
            ada_home["view"]["privateRooms"][0]["$key"],
            room.to_string()
        );
        assert_eq!(bea_home["view"]["privateRooms"], json!([]));

        // The caller's room is checked by key before the one message snapshot read.
        let private = ada.read(&mut store, CHAT, Some(room), 1).unwrap().reply;
        assert_eq!(
            private["view"]["messages"][0]["text"],
            "Synthetic private message"
        );
        assert!(private.get("prediction").is_none());
        let denied = bea.read(&mut store, CHAT, Some(room), 0);
        assert!(matches!(denied, Err(failure) if failure.status.as_u16() == 404));
        assert_eq!(
            ada.read(&mut store, CHAT, None, 0).unwrap().reply["view"],
            general["view"]
        );
        assert_eq!(general["view"]["messages"], json!([]));
    }
}

#[tokio::test]
async fn ordinary_view_accepts_off_thread_demand_then_reuses_image() {
    let directory = TempDirectory::new();
    let space = Arc::new(crate::directory::Space::parked(
        directory.0.join("demand.sqlite"),
        Arc::new(programs()),
    ));
    let token = space
        .with(|store| {
            let viewer = Viewer::register(store);
            viewer.event(
                store,
                POLL,
                "join",
                json!({"name":"Ada"}),
                Uuid::new_v4(),
                None,
            );
            store.db.trace(Some(count_snapshot_load));
            Ok(viewer.token)
        })
        .unwrap();

    let mut previous = None;
    for cold in [true, false] {
        let query = crate::ViewQuery {
            workload: POLL.into(),
            instance: None,
        };
        let reply = space
            .with_view(
                query,
                Some(token.clone()),
                move |store, actor, candidate| {
                    assert_eq!(candidate.is_some(), cold);
                    SNAPSHOT_LOADS.set(0);
                    let (_, turn) = store.read_scoped_with_image(POLL, actor, None, candidate)?;
                    assert_eq!(SNAPSHOT_LOADS.get(), 0, "no writer-held row scan");
                    Ok(turn.reply)
                },
            )
            .await
            .unwrap();
        if let Some(previous) = &previous {
            assert_eq!(&reply, previous);
        }
        previous = Some(reply);
    }
}

#[test]
fn demand_snapshot_does_not_block_commit_or_publish_an_old_revision() {
    use std::{sync::mpsc, time::Duration};

    let directory = TempDirectory::new();
    let path = directory.0.join("concurrent.sqlite");
    let mut store = open(&path);
    let viewer = Viewer::register(&store);
    viewer.event(
        &mut store,
        POLL,
        "join",
        json!({"name":"Ada"}),
        Uuid::new_v4(),
        None,
    );
    let actor = crate::authenticated(&store, Some(&viewer.token)).unwrap();
    let demand = store
        .demand_view_image(POLL, &actor, None)
        .unwrap()
        .unwrap();
    let old_revision = demand.revision();
    let (opened, is_open) = mpsc::channel();
    let (resume, resumed) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        demand
            .load_with(&path, || {
                opened.send(()).unwrap();
                resumed.recv_timeout(Duration::from_secs(5)).unwrap();
            })
            .unwrap()
            .unwrap()
    });
    is_open.recv_timeout(Duration::from_secs(5)).unwrap();

    let vote = json!({"optionId":"noodles","color":"green"});
    let before_commit = std::time::Instant::now();
    let receipt = viewer.event(&mut store, POLL, "cast", vote.clone(), Uuid::new_v4(), None);
    assert!(receipt.reply["revision"].as_i64().unwrap() > old_revision);
    eprintln!(
        "Writer committed under a pinned read-only snapshot in {:?}",
        before_commit.elapsed()
    );
    resume.send(()).unwrap();
    let old_image = worker.join().unwrap();
    let (_, visible) = store
        .read_scoped_with_image(POLL, &actor, None, Some(old_image))
        .unwrap();
    assert_eq!(visible.reply["revision"], receipt.reply["revision"]);
    assert_eq!(visible.reply["view"]["ownVotes"], json!([vote]));
}

#[test]
fn demand_build_stops_at_row_and_byte_limits() {
    let directory = TempDirectory::new();
    let path = directory.0.join("demand-limit.sqlite");
    let mut store = open(&path);
    let viewer = Viewer::register(&store);
    viewer.event(
        &mut store,
        POLL,
        "join",
        json!({"name":"Ada"}),
        Uuid::new_v4(),
        None,
    );
    let actor = crate::authenticated(&store, Some(&viewer.token)).unwrap();
    store
        .db
        .execute_batch(
            "WITH RECURSIVE seq(i) AS (
             SELECT 1 UNION ALL SELECT i + 1 FROM seq WHERE i < 8193
         )
         INSERT INTO rows(workload,scope,relation,row_key,body)
         SELECT 'lunch_poll','','demand-test-invalid',CAST(i AS TEXT),'{}' FROM seq;",
        )
        .unwrap();
    let oversized = store
        .demand_view_image(POLL, &actor, None)
        .unwrap()
        .unwrap();
    assert!(oversized.load(&path).unwrap().is_none());

    store
        .db
        .execute(
            "DELETE FROM rows WHERE relation = 'demand-test-invalid'",
            [],
        )
        .unwrap();
    store
        .db
        .execute(
            "INSERT INTO rows(workload,scope,relation,row_key,body)
         VALUES ('lunch_poll','','demand-test-invalid','over-large',?)",
            [json!({"text":"a".repeat(8 * 1024 * 1024)}).to_string()],
        )
        .unwrap();
    let oversized = store
        .demand_view_image(POLL, &actor, None)
        .unwrap()
        .unwrap();
    assert!(oversized.load(&path).unwrap().is_none());
}
