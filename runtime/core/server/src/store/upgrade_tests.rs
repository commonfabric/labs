use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use rusqlite::hooks::Action;
use tokio::sync::oneshot;
use uuid::Uuid;

use super::*;
use crate::{
    Event,
    sequencer::Admission,
    store::{batch_tests::TempDirectory, locked_primitive, open_space, row_storage},
};

const NAME: &str = "upgrade-fixture";

fn identity(index: usize) -> String {
    format!("{index:064x}")
}

fn artifact(old: bool) -> Artifact {
    let field = |index, name, kind| {
        json!({
            "id":identity(index), "name":name, "storage":name, "type":kind
        })
    };
    let mut update = json!({ "title":{"$":"arg","name":"title"} });
    let mut fields = json!({ "title":"string","issuer":"string" });
    let mut history = vec![field(2, "title", "string"), field(3, "issuer", "string")];
    let mut retired = field(4, "oldFlag", "boolean");
    if old {
        update["oldFlag"] = json!(true);
        fields["oldFlag"] = json!("boolean");
    } else {
        update["marked"] = json!(true);
        fields["marked"] = json!("boolean");
        retired["retired"] = json!(true);
        history.push(field(5, "marked", "boolean"));
        history[0]["name"] = json!("heading");
        history[0]["previousNames"] = json!(["title"]);
    }
    history.push(retired);
    Artifact {
        session_plan: None,
        session_inputs: Vec::new(),
        session_transfers: BTreeMap::new(),
        plan: json!({
            "tables":{"entries":{"fields":fields,"write":"issuer","read":"all"}},
            "initial":{},
            "events":{"append":[{"op":"put","table":"entries","fields":update,
                "key":{"$":"key","parts":[{"$":"actor"},{"$":"eventId"}]}}]},
            "view":{"count":{"$":"count","rows":{"$":"rows","table":"entries"}}},
        }),
        collections: json!({}),
        source: None,
        display: None,
        observation: None,
        embedding: None,
        attachment_view: None,
        room_admission: None,
        room_directory: None,
        civil_calendar: false,
        boolean_undo: None,
        collection_inputs: Box::default(),
        field_lock: json!({
            "format":1,"lineage":"test lineage","revision": if old {1} else {2},
            "relations":[{"id":identity(1),"name":"entries","write":"issuer","read":"all","fields":history}]
        }),
    }
}

#[test]
fn declared_successor_selects_one_verified_step_by_digest() {
    let version = |revision, verbs: &[&str]| {
        let mut artifact = artifact(true);
        artifact.field_lock["revision"] = json!(revision);
        for verb in verbs {
            artifact.plan["events"][verb] = json!([{
                "op":"delete","table":"entries",
                "key":{"$":"key","parts":[{"$":"actor"},{"$":"arg","name":"entry"}]}
            }]);
        }
        Program::load(artifact.plan, false, false)
            .unwrap()
            .with_field_lock(&artifact.field_lock.to_string())
            .unwrap()
    };
    let oldest = version(1, &[]);
    let middle = version(2, &["removeEntry"]);
    let mut current = version(3, &["removeEntry", "discardEntry"]);
    let digest = oldest.digest.clone();
    let next = middle.digest.clone();
    assert!(
        current
            .add_predecessor(&digest, Some(next.clone()), oldest.clone())
            .is_err()
    );
    current
        .add_predecessor(&next, None, middle.clone())
        .unwrap();
    let mut self_link = current.clone();
    assert_eq!(
        self_link
            .add_predecessor(&digest, Some(digest.clone()), oldest.clone())
            .unwrap_err()
            .message,
        "Register the retained intermediate plan first"
    );
    let mut direct = current.clone();
    direct
        .add_predecessor(&digest, None, oldest.clone())
        .unwrap();
    assert_eq!(direct.packaged_upgrade(&digest).unwrap().plan, current.plan);
    current
        .add_predecessor(&digest, Some(next.clone()), oldest.clone())
        .unwrap();
    assert_eq!(current.packaged_upgrade(&digest).unwrap().plan, middle.plan);
    assert_eq!(current.packaged_upgrade(&next).unwrap().plan, current.plan);
    assert_eq!(
        current
            .add_predecessor(&digest, None, oldest)
            .unwrap_err()
            .message,
        "Duplicate retained predecessor digest"
    );
}

fn builtins() -> BTreeMap<String, Program> {
    let old = artifact(true);
    let fixture = Program::load(old.plan, false, false)
        .unwrap()
        .with_field_lock(&old.field_lock.to_string())
        .unwrap();
    let poll = Program::load(
        serde_json::from_str(crate::LUNCH_POLL_PLAN).unwrap(),
        false,
        true,
    )
    .unwrap();
    [(NAME.to_owned(), fixture), ("lunch_poll".to_owned(), poll)].into()
}

fn populate(store: &mut Store, count: usize) {
    let program = &store.programs[NAME];
    let tx = store.db.transaction().unwrap();
    for name in ["", "private-room"] {
        open_space(&tx, NAME, name, program).unwrap();
    }
    for index in 0..count {
        let row = json!({"title":format!("Note {index}"),"issuer":"ada","oldFlag":true});
        crate::store::row_storage::write(
            &tx,
            NAME,
            if index % 2 == 0 { "" } else { "private-room" },
            "entries",
            &format!("{index:06}"),
            row.as_object(),
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

fn state(store: &Store) -> (String, String, u64) {
    let digest = store
        .db
        .query_row(
            "SELECT plan_hash FROM spaces WHERE workload=?1 LIMIT 1",
            [NAME],
            |row| row.get(0),
        )
        .unwrap();
    let rows = store
        .db
        .query_row(
            "SELECT group_concat(body, '
') FROM (SELECT body FROM row_values WHERE workload=?1 ORDER BY scope,row_key)",
            [NAME],
            |row| row.get(0),
        )
        .unwrap();
    let history = store
        .db
        .query_row("SELECT count(*) FROM crr_plan_versions", [], |row| {
            row.get(0)
        })
        .unwrap();
    (digest, rows, history)
}

fn defaults() -> Map<String, Value> {
    [(identity(5), json!(false))].into_iter().collect()
}

fn submit_event(store: &mut Store, token: &str, event: Event) -> Result<crate::store::Turn> {
    let (reply, _) = oneshot::channel();
    store
        .submit(&[Admission {
            fence: None,
            incoming: None,
            attachments: None,
            token: Some(token.to_owned()),
            event,
            reply,
        }])?
        .pop()
        .expect("one admission produces one outcome")
}

fn submit(store: &mut Store, token: &str, action: &str, args: Value) -> u16 {
    submit_event(
        store,
        token,
        Event {
            id: Uuid::new_v4(),
            workload: "lunch_poll".into(),
            action: action.into(),
            args,
            instance: None,
        },
    )
    .unwrap()
    .status
}

#[test]
fn migrates_one_hundred_thousand_rows_in_all_scopes_while_a_peer_votes() {
    let directory = TempDirectory::new();
    let path = directory.0.join("target.sqlite");
    let mut store = Store::open(&path, builtins()).unwrap();
    populate(&mut store, 100_000);

    let (entered, migrating) = mpsc::channel();
    let (done, voted) = mpsc::channel();
    let peer_path = directory.0.join("peer.sqlite");
    let (ready, peer_ready) = mpsc::channel();
    let peer = thread::spawn(move || {
        let mut store = Store::open(&peer_path, builtins()).unwrap();
        let (_, token) = store.register().unwrap();
        assert_eq!(
            submit(&mut store, &token, "join", json!({"name":"Peer"})),
            200
        );
        ready.send(()).unwrap();
        migrating.recv_timeout(Duration::from_secs(30)).unwrap();
        let mut latency = Vec::new();
        for index in 0..12 {
            let start = Instant::now();
            let color = if index % 2 == 0 { "green" } else { "yellow" };
            assert_eq!(
                submit(
                    &mut store,
                    &token,
                    "cast",
                    json!({"optionId":"noodles","color":color})
                ),
                200
            );
            latency.push(start.elapsed());
        }
        latency.sort();
        done.send(latency).unwrap();
    });
    peer_ready.recv_timeout(Duration::from_secs(30)).unwrap();
    let mut observed = false;
    store.db.update_hook(Some(
        move |action, _database: &str, table: &str, _row_id| {
            if !observed && action == Action::SQLITE_UPDATE && table == "rows" {
                observed = true;
                entered.send(()).unwrap();
                let latency = voted.recv_timeout(Duration::from_secs(30)).unwrap();
                eprintln!(
                    "12 peer votes committed during target transaction; slowest {:?}",
                    latency[11]
                );
            }
        },
    ));
    let start = Instant::now();
    let report = store
        .upgrade_workload(NAME, artifact(false), defaults())
        .unwrap();
    eprintln!(
        "100,000-row local cutover completed in {:?}",
        start.elapsed()
    );
    peer.join().unwrap();

    assert_eq!(report["instances"], 2);
    assert_eq!(report["rewrittenRows"], 100_000);
    assert_eq!(report["retainedFields"], 100_000);
    assert_ne!(report["from"], report["to"]);
    let active: u64 = store
        .db
        .query_row(
            "SELECT count(*) FROM rows WHERE workload=?1 AND json_type(body,'$.marked')='false'
         AND json_type(body,'$.oldFlag') IS NULL AND json_extract(body,'$.issuer')='ada'",
            [NAME],
            |row| row.get(0),
        )
        .unwrap();
    let archive: u64 = store.db.query_row(
        "SELECT count(*) FROM crr_retired_columns WHERE workload=?1 AND issuer='ada' AND json_extract(values_json,?2)=1",
        params![NAME,format!("$.{}",identity(4))], |row| row.get(0),
    ).unwrap();
    assert_eq!((active, archive), (100_000, 100_000));
    let scopes: u64 = store
        .db
        .query_row(
            "SELECT count(*) FROM spaces WHERE workload=?1 AND plan_hash=?2",
            params![NAME, report["to"].as_str().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(scopes, 2);
    drop(store);
    let mut reopened = Store::open(&path, builtins()).unwrap();
    assert_eq!(
        reopened.programs[NAME].digest,
        report["to"].as_str().unwrap()
    );
    let view = reopened.read(NAME, "bea", None).unwrap();
    assert_eq!(view.reply["view"]["count"], 50_000);
}

#[test]
fn changes_to_labeled_data_and_external_contracts_are_refused_without_writes() {
    let directory = TempDirectory::new();
    let mut store = Store::open(&directory.0.join("refuse.sqlite"), builtins()).unwrap();
    populate(&mut store, 4);
    let before = state(&store);
    let mut bad = artifact(false);
    bad.plan["view"] = json!({"count":0});
    assert!(
        matches!(store.upgrade_workload(NAME, bad, defaults()), Err(error) if error.status.as_u16() == 409)
    );
    assert_eq!(state(&store), before);

    store
        .db
        .execute(
            "INSERT INTO crr_confidentiality(space,id,meaning) VALUES ('protected',1,X'0001')",
            [],
        )
        .unwrap();
    assert!(matches!(
        store.upgrade_workload(NAME, artifact(false), defaults()),
        Err(error) if error.status.as_u16() == 409
    ));
    assert_eq!(state(&store), before);
}

#[test]
fn failure_partway_through_cutover_rolls_back_rows_history_archive_and_digest() {
    let directory = TempDirectory::new();
    let mut store = Store::open(&directory.0.join("rollback.sqlite"), builtins()).unwrap();
    populate(&mut store, 6);
    let before = state(&store);
    store
        .db
        .execute_batch(
            "CREATE TRIGGER fail_migration BEFORE UPDATE OF body ON rows
         WHEN NEW.row_key='000004' BEGIN SELECT RAISE(ABORT,'migration fault'); END;",
        )
        .unwrap();
    assert!(
        store
            .upgrade_workload(NAME, artifact(false), defaults())
            .is_err()
    );
    assert_eq!(state(&store), before);
    let archived: usize = store
        .db
        .query_row("SELECT count(*) FROM crr_retired_columns", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(archived, 0);
    store
        .db
        .execute_batch("DROP TRIGGER fail_migration")
        .unwrap();
    assert_eq!(
        store
            .upgrade_workload(NAME, artifact(false), defaults())
            .unwrap()["rewrittenRows"],
        6
    );
}

#[test]
fn identical_view_expressions_cannot_expose_new_columns_accidentally() {
    let full_rows = json!({"entries":{"$":"rows","table":"entries"}});
    let mut original = artifact(true);
    original.plan["view"] = full_rows.clone();
    let old = original.verified_program(false, false).unwrap();
    let mut candidate = artifact(false);
    candidate.plan["view"] = full_rows;
    let next = candidate.verified_program(false, false).unwrap();
    let old_lock = check_lock(&original.field_lock, &old).unwrap();
    let new_lock = check_lock(&candidate.field_lock, &next).unwrap();
    assert!(matches!(
        check_interfaces(&old, &next, &compare(&old_lock, &new_lock).unwrap()),
        Err(error) if error.message == "An unprojected row would change shape under the upgrade"
    ));
}

#[test]
fn a_verified_candidate_cannot_renumber_an_existing_site() {
    let mut original = artifact(true);
    original.field_lock["declarations"] = json!([
        {"id":identity(6),"path":["output","count"]},
        {"id":identity(7),"path":["verb","append"]},
        {"id":identity(8),"path":["write","append","entries"]},
    ]);
    let program = original.verified_program(false, false).unwrap();
    let old = check_lock(&original.field_lock, &program).unwrap();
    let mut candidate = artifact(false);
    candidate.field_lock["declarations"] = original.field_lock["declarations"].clone();
    candidate.field_lock["declarations"][2]["id"] = json!(identity(9));
    let program = candidate.verified_program(false, false).unwrap();
    let next = check_lock(&candidate.field_lock, &program).unwrap();
    assert!(matches!(
        compare(&old, &next),
        Err(error) if error.message == "An upgrade changes an existing export or write-site identity"
    ));
}

#[test]
fn an_installed_pattern_upgrade_keeps_its_catalog_and_archives_its_source() {
    let directory = TempDirectory::new();
    let path = directory.0.join("catalog.sqlite");
    let mut store = Store::open(&path, BTreeMap::new()).unwrap();
    let view = json!({"latest":{"$":"rows","table":"entries","project":["$key","title"],
        "sort":[{"field":"$key","desc":true}],"limit":2}});
    let mut initial = artifact(true);
    initial.plan["view"] = view.clone();
    initial.source = Some("old source".to_owned());
    initial.display = Some(json!({"title":"My pattern"}));
    store.install_pattern(NAME, initial).unwrap();
    populate(&mut store, 4);
    let (writer, token) = store
        .register_session(crate::session_role::Role::Writer)
        .unwrap();
    let event_id = Uuid::new_v4();
    let append = || Event {
        id: event_id,
        workload: NAME.into(),
        action: "append".into(),
        args: json!({"title":"Persisted β"}),
        instance: None,
    };
    let receipt = submit_event(&mut store, &token, append()).unwrap().reply;
    let before = state(&store);
    let layout = crate::store::locked_primitive::lookup(&store.db, NAME, "entries")
        .unwrap()
        .unwrap();
    let table = layout.table(NAME);
    let window_indexes = |store: &Store| -> Vec<String> {
        let mut statement = store.db.prepare(
            "SELECT name FROM sqlite_schema WHERE tbl_name=? AND name LIKE 'window_%' ORDER BY name",
        ).unwrap();
        statement
            .query_map([&table], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let indexes = window_indexes(&store);
    assert_eq!(indexes.len(), 1);

    let mut candidate = artifact(false);
    candidate.plan["view"] = view;
    assert!(matches!(
        store.upgrade_workload(NAME, candidate.clone(), defaults()),
        Err(error) if error.message == "An upgrade must include the rewritten authoring source"
    ));
    candidate.source = Some("new source".to_owned());
    assert!(matches!(
        store.upgrade_workload(NAME, candidate.clone(), [(identity(5),json!("false"))].into_iter().collect()),
        Err(error) if error.message == "A new field lacks a typed default"
    ));

    store
        .db
        .execute_batch(
            "CREATE TRIGGER fail_typed_cutover BEFORE INSERT ON crr_plan_cutovers
         BEGIN SELECT RAISE(ABORT,'cutover fixture fault'); END;",
        )
        .unwrap();
    assert!(
        store
            .upgrade_workload(NAME, candidate.clone(), defaults())
            .is_err()
    );
    assert_eq!(state(&store), before);
    assert_eq!(window_indexes(&store), indexes);
    let archived: u64 = store
        .db
        .query_row("SELECT count(*) FROM crr_retired_columns", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(archived, 0);
    store
        .db
        .execute_batch("DROP TRIGGER fail_typed_cutover")
        .unwrap();
    let report = store.upgrade_workload(NAME, candidate, defaults()).unwrap();
    assert_eq!(report["instances"], 2);
    assert_eq!(report["rewrittenRows"], 5);
    assert_eq!(report["retainedFields"], 5);
    assert_eq!(window_indexes(&store), indexes);
    drop(store);

    let mut reopened = Store::open(&path, BTreeMap::new()).unwrap();
    let active = reopened.pattern_artifact(NAME).unwrap().unwrap();
    assert_eq!(active.source.as_deref(), Some("new source"));
    assert_eq!(active.display.unwrap()["title"], "My pattern");
    let retry = submit_event(&mut reopened, &token, append()).unwrap();
    assert_eq!(retry.reply, receipt);
    assert!(retry.change.is_none());
    assert_eq!(window_indexes(&reopened), indexes);
    assert!(
        reopened.programs[NAME]
            .windows
            .as_ref()
            .is_some_and(|windows| windows.len() == 1)
    );
    assert_eq!(
        reopened.read(NAME, &writer.id, None).unwrap().reply["view"]["latest"][0]["title"],
        "Persisted β"
    );
    let (legacy, typed): (u64, u64) = reopened
        .db
        .query_row(
            &format!(
                "SELECT (SELECT count(*) FROM rows WHERE workload=?1),
                  (SELECT count(*) FROM {table} WHERE typeof(f_{})='blob' AND f_{}=0)",
                identity(2),
                identity(5)
            ),
            [NAME],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((legacy, typed), (0, 5));
    let scopes = reopened
        .db
        .prepare(
            "SELECT scope,count(*) FROM row_values WHERE workload=?1 GROUP BY scope ORDER BY scope",
        )
        .unwrap()
        .query_map([NAME], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(scopes, [("".into(), 3), ("private-room".into(), 2)]);
    let retained: u64 = reopened.db.query_row(
        "SELECT count(*) FROM crr_retired_columns WHERE workload=?1 AND issuer=?2 AND json_type(values_json,?3)='true'",
        params![NAME, writer.id, format!("$.{}",identity(4))], |row| row.get(0),
    ).unwrap();
    assert_eq!(retained, 1);
    let previous: String = reopened
        .db
        .query_row(
            "SELECT artifact FROM crr_plan_versions WHERE workload=?1 AND revision=1",
            [NAME],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Artifact>(&previous)
            .unwrap()
            .source
            .as_deref(),
        Some("old source")
    );
}

#[test]
fn presentation_upgrade_preserves_the_executable_digest_and_populated_store() {
    let directory = TempDirectory::new();
    let path = directory.0.join("presentation.sqlite");
    let mut store = Store::open(&path, BTreeMap::new()).unwrap();
    let mut initial = artifact(true);
    initial.display = Some(json!({"title":"My pattern"}));
    initial.source = Some("plain source".to_owned());
    store.install_pattern(NAME, initial.clone()).unwrap();
    populate(&mut store, 4);
    let mut candidate = initial;
    candidate.field_lock["revision"] = json!(2);
    candidate.source = Some("source with template".to_owned());
    candidate.display = Some(json!({"template":[
        {"tag":"section","attrs":{},"children":[{"slot":"count"}]}
    ]}));
    let report = store.upgrade_workload(NAME, candidate, Map::new()).unwrap();
    assert_eq!(report["from"], report["to"]);
    assert_eq!(report["rewrittenRows"], 0);
    drop(store);

    let reopened = Store::open(&path, BTreeMap::new()).unwrap();
    let active = reopened.pattern_artifact(NAME).unwrap().unwrap();
    assert_eq!(active.display.as_ref().unwrap()["title"], "My pattern");
    assert_eq!(
        active.display.as_ref().unwrap()["template"][0]["tag"],
        "section"
    );
    assert!(active.source.unwrap().contains("with template"));
    let (_, rows, _) = state(&reopened);
    assert_eq!(rows.matches("oldFlag").count(), 4);
}

#[test]
fn first_primitive_upgrade_keeps_the_prior_json_relation_and_installs_the_schema_fence() {
    for prior_read in ["issuer", "all"] {
        let directory = TempDirectory::new();
        let path = directory.0.join("first-typed.sqlite");
        let mut store = Store::open(&path, BTreeMap::new()).unwrap();
        let mut initial = artifact(true);
        initial.plan["tables"]["entries"]["read"] = json!(prior_read);
        initial.field_lock["relations"][0]["read"] = json!(prior_read);
        initial.plan["view"] = json!({"count":{"$":"count","rows":{"$":"rows","table":"entries"}}});
        initial.source = Some("original source".into());
        initial.display = Some(json!({"title":"First typed relation"}));
        if prior_read == "issuer" {
            store.install_pattern(NAME, initial.clone()).unwrap();
        } else {
            // Recreate an operator installation made before primitive layouts were assigned.
            let program = initial.verified_program(false, false).unwrap();
            let tx = store.db.transaction().unwrap();
            open_space(&tx, NAME, "", &program).unwrap();
            tx.execute(
                "INSERT INTO crr_installed_patterns VALUES(?,?,?)",
                params![
                    NAME,
                    program.digest,
                    serde_json::to_string(&initial).unwrap()
                ],
            )
            .unwrap();
            tx.commit().unwrap();
            drop(store);
            store = Store::open(&path, BTreeMap::new()).unwrap();
        }
        assert!(
            locked_primitive::layouts(&store.db, NAME)
                .unwrap()
                .is_empty()
        );
        let (writer, token) = store
            .register_session(crate::session_role::Role::Writer)
            .unwrap();
        let (observer, _) = store
            .register_session(crate::session_role::Role::Reader)
            .unwrap();
        let add = |action: &str, args| Event {
            id: Uuid::new_v4(),
            workload: NAME.into(),
            action: action.into(),
            args,
            instance: None,
        };
        assert_eq!(
            submit_event(
                &mut store,
                &token,
                add("append", json!({"title":"Original"}))
            )
            .unwrap()
            .status,
            200
        );

        let mut next = initial;
        next.source = Some("successor source".into());
        next.field_lock["revision"] = json!(2);
        next.plan["tables"]["labels"] = json!({
            "fields":{"issuer":"string","name":"string","priority":"integer","flagged":"boolean"},
            "read":"all","write":"issuer"
        });
        next.plan["events"]["label"] = json!([{
            "op":"put","table":"labels","key":{"$":"key","parts":[{"$":"actor"},{"$":"eventId"}]},
            "fields":{"name":{"$":"arg","name":"name"},"priority":7,"flagged":true}
        }]);
        next.field_lock["relations"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "id":identity(10),"name":"labels","read":"all","write":"issuer","fields":[
                    {"id":identity(11),"name":"issuer","storage":"issuer","type":"string"},
                    {"id":identity(12),"name":"name","storage":"name","type":"string"},
                    {"id":identity(13),"name":"priority","storage":"priority","type":"integer"},
                    {"id":identity(14),"name":"flagged","storage":"flagged","type":"boolean"}
                ]
            }));

        store
            .db
            .execute_batch(
                "CREATE TRIGGER abort_first_typed_upgrade BEFORE INSERT ON crr_plan_cutovers
              BEGIN SELECT RAISE(ABORT,'cutover rollback fixture'); END;",
            )
            .unwrap();
        assert!(
            store
                .upgrade_workload(NAME, next.clone(), Map::new())
                .is_err()
        );
        assert!(
            locked_primitive::layouts(&store.db, NAME)
                .unwrap()
                .is_empty()
        );
        let schema_version = |db: &Connection| {
            db.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
                .unwrap()
        };
        assert!(schema_version(&store.db) < row_storage::TYPED_SCHEMA_VERSION);
        store
            .db
            .execute_batch("DROP TRIGGER abort_first_typed_upgrade")
            .unwrap();
        assert_eq!(
            store.upgrade_workload(NAME, next, Map::new()).unwrap()["addedEvents"],
            json!(["label"])
        );
        assert_eq!(schema_version(&store.db), row_storage::TYPED_SCHEMA_VERSION);
        assert!(
            locked_primitive::lookup(&store.db, NAME, "entries")
                .unwrap()
                .is_none()
        );
        let table = locked_primitive::lookup(&store.db, NAME, "labels")
            .unwrap()
            .unwrap()
            .table(NAME);
        let event = add("label", json!({"name":"β"}));
        let event_id = event.id;
        let receipt = submit_event(&mut store, &token, event).unwrap().reply;
        assert_eq!(receipt["ok"], true);
        drop(store);

        let mut reopened = Store::open(&path, BTreeMap::new()).unwrap();
        let mut replay = add("label", json!({"name":"β"}));
        replay.id = event_id;
        assert_eq!(
            submit_event(&mut reopened, &token, replay).unwrap().reply,
            receipt
        );
        assert_eq!(
            reopened.read(NAME, &writer.id, None).unwrap().reply["view"]["count"],
            1
        );
        assert_eq!(
            reopened.read(NAME, &observer.id, None).unwrap().reply["view"]["count"],
            if prior_read == "issuer" { 0 } else { 1 }
        );
        let (legacy, typed): (u64, u64) =
            reopened
                .db
                .query_row(
                    &format!(
                "SELECT (SELECT count(*) FROM rows WHERE workload=? AND relation='entries'),
                   (SELECT count(*) FROM {table} WHERE typeof(f_{})='blob' AND f_{}=7 AND f_{}=1)",
                identity(12), identity(13), identity(14)
            ),
                    [NAME],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
        assert_eq!((legacy, typed), (1, 1));
        reopened
            .db
            .execute(
                "DELETE FROM crr_primitive_layout WHERE workload=? AND relation='labels'",
                [NAME],
            )
            .unwrap();
        drop(reopened);
        assert!(matches!(
            Store::open(&path, BTreeMap::new()),
            Err(error) if error.message == "A primitive layout change requires a checked migration"
        ));
    }
}

#[test]
fn retained_home_roster_authority_does_not_follow_an_alias_or_plan_change() {
    let catalog: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/demo-catalog.json"))).unwrap();
    let home: Artifact = serde_json::from_value(
        catalog
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "home")
            .unwrap()["artifact"]
            .clone(),
    )
    .unwrap();
    let legacy = home
        .verified_presentation(true, false, Some("home"))
        .unwrap();
    assert!(legacy.retained_room_directory);

    let alias = home
        .verified_presentation(true, false, Some("personal-home"))
        .unwrap();
    let mut other_destination = home.clone();
    let mut binding = serde_json::to_value(&home.room_directory).unwrap();
    binding["destination"] = json!("an-ordinary-room");
    other_destination.room_directory = serde_json::from_value(binding).unwrap();
    let other = other_destination
        .verified_presentation(true, false, Some("home"))
        .unwrap();
    assert!(!alias.retained_room_directory && !other.retained_room_directory);

    let mut changed = home.clone();
    changed.field_lock["revision"] = json!(home.field_lock["revision"].as_u64().unwrap() + 1);
    changed.plan["view"]["namedProfiles"]["rows"]["sort"][0]["desc"] = json!(true);
    let next = changed.program(&legacy).unwrap();
    assert_ne!(next.digest, legacy.digest);
    assert!(
        compare(
            &check_lock(&home.field_lock, &legacy).unwrap(),
            &check_lock(&changed.field_lock, &next).unwrap()
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(next.room_directory, legacy.room_directory);

    let mut db = Connection::open_in_memory().unwrap();
    super::super::room_access::install(&db).unwrap();
    db.execute_batch(
        "CREATE TABLE crr_declared_policy(marker INTEGER);
         CREATE TABLE crr_view_grant(marker INTEGER);
         CREATE TABLE crr_confidentiality(marker INTEGER);
         CREATE TABLE crr_integrity(marker INTEGER);
         CREATE TABLE crr_label_position(marker INTEGER);
         INSERT INTO crr_declared_policy VALUES(1);
         CREATE TABLE writer_meta(singleton INTEGER, generation INTEGER);
         INSERT INTO writer_meta VALUES(1, 1);
         CREATE TABLE spaces(workload TEXT, scope TEXT, revision INTEGER);
         INSERT INTO spaces VALUES('home', 'alice', 0);",
    )
    .unwrap();
    let room = Uuid::new_v4();
    let key = format!("shared:{room}");
    db.execute(
        "INSERT INTO shared_chat_rooms VALUES(?1, 'Retained room', 'alice')",
        [room.to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO shared_room_workloads VALUES(?1, 'fabrichat'), (?1, 'an-ordinary-room')",
        [room.to_string()],
    )
    .unwrap();
    let actor = crate::session_role::Session {
        id: "alice".into(),
        role: crate::session_role::Role::Writer,
    };
    let tx = db.transaction().unwrap();
    for (program, expected) in [
        (&legacy, true),
        (&next, false),
        (&alias, false),
        (&other, false),
    ] {
        let layout = program.room_directory.as_ref().unwrap();
        let mut view =
            json!({"activeRoom":key,"favorites":[{"$key":key,"title":"stale"}],"rooms":[]});
        layout.project(&tx, program, &actor, &mut view).unwrap();
        assert_eq!(
            view["rooms"].as_array().unwrap().len(),
            usize::from(expected)
        );
        assert_eq!(view["activeRoom"].is_string(), expected);
        assert_eq!(
            view["favorites"].as_array().unwrap().len(),
            usize::from(expected)
        );
        assert_eq!(
            layout
                .admission(&tx, program, &actor, &key)
                .unwrap()
                .is_some(),
            expected
        );
        assert_eq!(
            layout
                .notify(&tx, program, "home", &actor.id, room, false)
                .unwrap()
                .is_some(),
            expected
        );
    }
}
