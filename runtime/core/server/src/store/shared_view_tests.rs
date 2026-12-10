//! Counts executed SQLite snapshot loads while checking viewer-specific reads.

use std::{cell::Cell, path::Path};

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

fn open(path: &Path) -> Store {
    let programs = [
        (
            POLL,
            include_str!("../../../workloads/lunch_poll/plan.json"),
            false,
            true,
        ),
        (
            HOME,
            include_str!("../../../workloads/home/plan.json"),
            true,
            false,
        ),
        (CHAT, crate::FABRICHAT_PLAN, false, false),
    ]
    .map(|(name, plan, private, predict)| {
        let plan = serde_json::from_str(plan).unwrap();
        let program = Program::load(plan, private, predict).unwrap();
        (name.to_owned(), program)
    })
    .into();
    let mut store = Store::open(path, programs).unwrap();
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
fn public_snapshot_loads_once_per_revision_but_marks_are_viewer_specific() {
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
    let next_b = bea.read(&mut store, POLL, None, 1).unwrap().reply;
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
    let mut store = open(&directory.0.join("private.sqlite"));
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

        // Opening a room checks the caller's Home snapshot before reading its messages.
        let private = ada.read(&mut store, CHAT, Some(room), 2).unwrap().reply;
        assert_eq!(
            private["view"]["messages"][0]["text"],
            "Synthetic private message"
        );
        assert!(private.get("prediction").is_none());
        let denied = bea.read(&mut store, CHAT, Some(room), 1);
        assert!(matches!(denied, Err(failure) if failure.status.as_u16() == 404));
        assert_eq!(
            ada.read(&mut store, CHAT, None, 0).unwrap().reply["view"],
            general["view"]
        );
        assert_eq!(general["view"]["messages"], json!([]));
    }
}
