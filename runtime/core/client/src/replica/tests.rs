//! Retention is scoped to an exact query by one authenticated reader.

use super::*;
use crate::{json, parse_lenient};
use commonfabric_core_identity::SigningKey;

fn credentials(person: u8, server: u8) -> Credentials {
    Credentials {
        signer: SigningKey::from_seed(&[person; 32]),
        chain: vec![],
        scope: None,
        deployment: Some(SigningKey::from_seed(&[server; 32]).did().clone()),
    }
}

fn address() -> Result<Address> {
    Ok(parse_lenient(
        &format!(
            "cf://localhost/{}/~root/title",
            SigningKey::from_seed(&[9; 32]).did()
        ),
        None,
    )?)
}

fn image() -> Json {
    let public = Label::default();
    json!({
        "status":"current","first":false, "position":6, "generation":1,
        "userPosition":9, "view":3,"slot":0,
        "instanceExistence":public, "existence":public,
        "rows":[{"address":"entry","existence":public,"fields":{"1":"a retained title"},
            "labels":{"1":[public]}, "references":{}, "metadata":{"1":{"wrapped":false,"present":true}}}],
        "edits":[{"op":"remove","address":"stale"}]
    })
}

fn hold(replica: &Replica, address: &Address) -> Result<Hold> {
    Ok(Hold {
        checkpoint: replica.database()?.checkpoint()?,
        named: true,
        ended: Default::default(),
        id: hold_id(address, &json!({}), &Read::default())?,
        space: space(address)?,
        replica: replica.clone(),
        lifetime: 60000,
        #[cfg(feature = "engine")]
        layout: None,
    })
}

#[test]
fn offline_open_returns_a_complete_baseline_only_for_its_reader_and_query() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let address = address()?;
    let connect = |person, server, key| {
        Replica::open(
            dir.path(),
            &credentials(person, server),
            None,
            [key; 32],
            65536,
        )
    };
    let replica = connect(1, 2, 3)?;
    hold(&replica, &address)?.record(&image());
    replica.flush()?;
    let root = dir.path().join(hex::encode(replica.reader));
    for file in root.read_dir()? {
        let contents = std::fs::read(file?.path())?;
        assert!(!contents.windows(16).any(|w| w == b"a retained title"));
    }
    drop(replica);
    assert!(connect(1, 2, 4).is_err());
    let load = |r: &Replica| r.load(&address, &json!({}), &Read::default());
    assert!(load(&connect(2, 2, 3)?)?.is_none());
    assert!(load(&connect(1, 3, 3)?)?.is_none());
    let r = connect(1, 2, 3)?;
    assert!(
        r.load(&address, &json!({"offset":1}), &Read::default())?
            .is_none()
    );
    assert!(
        r.load(
            &address,
            &json!({}),
            &Read {
                count: Some(1),
                ..Default::default()
            }
        )?
        .is_none()
    );
    let output = load(&r)?.unwrap();
    assert!(output.expires_ms > now());
    let page = output.snapshot;
    assert_eq!(page["rows"], image()["rows"]);
    assert_eq!(page["status"], "stored");
    assert_eq!(page["first"], true);
    assert_eq!(page["edits"][0]["op"], "place");
    assert_eq!(page["edits"][1]["fields"]["1"], "a retained title");
    assert!(!page.to_string().contains("stale"));
    Ok(())
}

#[tokio::test]
async fn withdrawal_and_sign_out_stop_all_preceding_writers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let address = address()?;
    let connect = || Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536);
    let r = connect()?;
    let old = connect()?;
    let h = hold(&r, &address)?;
    h.record(&image());
    r.flush()?;
    let mut opaque = image();
    opaque["rows"][0]["labels"]["1"] = json!([Label {
        confidentiality: vec![vec![Atom::Redacted { digest: [9; 32] }]],
        ..Default::default()
    }]);
    h.record(&opaque);
    r.flush()?;
    assert!(r.load(&address, &json!({}), &Read::default())?.is_none());
    h.record(&image());
    r.erase()?;
    r.erase()?;
    r.invalidated().await;
    assert!(r.is_invalid());
    h.record(&image());
    hold(&old, &address)?.record(&image());
    assert!(old.flush().is_err());
    let reopened = connect()?;
    assert!(
        reopened
            .load(&address, &json!({}), &Read::default())?
            .is_none()
    );
    Ok(())
}

#[test]
fn every_explicit_label_limits_a_complete_hold() {
    for path in [
        "/instanceExistence",
        "/existence",
        "/rows/0/existence",
        "/rows/0/labels/1/0",
    ] {
        let mut page = image();
        assert_eq!(deadline(&page, 9999), Some(9999));
        *page.pointer_mut(path).unwrap() = Json::Null;
        assert_eq!(deadline(&page, 9999), None);
        for (atom, expected) in [
            (Atom::User("private".into()), None),
            (Atom::Ttl(1), None),
            (Atom::Expires(8), Some(8000)),
        ] {
            *page.pointer_mut(path).unwrap() = json!(Label {
                confidentiality: vec![vec![atom]],
                ..Default::default()
            });
            assert_eq!(deadline(&page, 9999), expected);
        }
    }
}

#[test]
fn shorter_offers_reject_already_buffered_snapshots_and_older_writers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536);
    let r = open()?;
    assert!(r.permit_lifetime(Some(500))?);
    assert!(r.permit_lifetime(Some(500))?);
    assert!(r.permit_lifetime(Some(1000))?);
    let next = open()?;
    assert!(!next.permit_lifetime(Some(999))?);
    next.erase()?;
    assert!(r.permit_lifetime(Some(1000)).is_err());
    Ok(())
}

#[tokio::test]
async fn sign_out_crosses_a_withdrawal_but_cannot_erase_a_later_login() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536);
    let origin = open()?;
    let sibling = open()?;
    origin.database()?.enqueue([7; 32], now(), vec![7])?;
    sibling.withdraw()?;
    let renewed = open()?;
    assert_eq!(renewed.database()?.calls()?.len(), 1);
    let listener = renewed.clone();
    let waiting = tokio::spawn(async move { listener.invalidated().await });
    tokio::task::yield_now().await;
    origin.erase()?;
    tokio::time::timeout(std::time::Duration::from_secs(3), waiting).await??;
    assert!(renewed.is_invalid());
    assert!(renewed.database().is_err());
    let fresh = open()?;
    assert!(fresh.database()?.calls()?.is_empty());
    fresh.database()?.enqueue([8; 32], now(), vec![8])?;
    sibling.erase()?;
    assert_eq!(fresh.database()?.calls()?[0].event, [8; 32]);
    Ok(())
}

#[test]
fn retained_extent_preserves_order_and_labels_and_rejects_uncovered_ranges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let replica = Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536)?;
    let address = address()?;
    let args = json!({});
    let extent = Read {
        count: Some(4),
        ..Default::default()
    };
    let mut h = hold(&replica, &address)?;
    h.id = hold_id(&address, &args, &extent)?;
    let mut page = image();
    let mut rows = Vec::new();
    for id in [3, 1, 2] {
        let mut row = page["rows"][0].clone();
        row["address"] = crate::at(&address, crate::Entity::Row([id; 32]), vec![])?
            .to_string()
            .into();
        row["fields"]["1"] = json!(id);
        rows.push(row);
    }
    page["rows"] = Json::Array(rows);
    page["hasMore"] = json!(false);
    h.record(&page);
    replica.flush()?;
    let load = |offset, count| replica.load_window(&address, &args, &extent, offset, count);
    let mut short = replica.clone();
    short.until = now() + 30000;
    let limited = short.load_window(&address, &args, &extent, 1, 1)?.unwrap();
    assert_eq!(limited.expires_ms, short.until);
    let middle = load(1, 1)?.unwrap().snapshot;
    assert_eq!(middle["rows"], json!([page["rows"][1]]));
    assert_eq!(middle["existence"], page["existence"]);
    assert_eq!(middle["instanceExistence"], page["instanceExistence"]);
    assert_eq!(middle["edits"].as_array().unwrap().len(), 2);
    assert_eq!(middle["edits"][0]["at"], 0);
    assert_eq!(middle["edits"][1]["labels"], page["rows"][1]["labels"]);
    assert_eq!(middle["hasMore"], true);
    assert_eq!(middle["after"], hex::encode([1; 32]));
    let tail = load(2, 2)?.unwrap().snapshot;
    assert_eq!(tail["rows"], json!([page["rows"][2]]));
    assert_eq!(tail["hasMore"], false);
    assert!(load(3, 2)?.is_none());
    assert!(load(u32::MAX, 2)?.is_none());
    assert!(load(0, 0).is_err());
    assert!(
        replica
            .load_window(&address, &json!({"q":"other"}), &extent, 0, 1)?
            .is_none()
    );
    page["hasMore"] = json!(true);
    h.record(&page);
    replica.flush()?;
    assert!(load(2, 2)?.is_none());
    assert_eq!(load(2, 1)?.unwrap().snapshot["hasMore"], true);

    // A deadline outside the slice limits the complete retained window.
    let end = now() / 1000 + 30;
    page["rows"][0]["labels"]["1"][0] = json!(Label {
        confidentiality: vec![vec![Atom::Expires(end)]],
        ..Default::default()
    });
    h.record(&page);
    replica.flush()?;
    assert_eq!(load(1, 1)?.unwrap().expires_ms, end * 1000);

    // A restricted row outside the slice excludes the entire hold.
    page["rows"][0]["labels"]["1"][0] = json!(Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        ..Default::default()
    });
    h.record(&page);
    replica.flush()?;
    assert!(load(1, 1)?.is_none());
    Ok(())
}

#[cfg(feature = "engine")]
#[test]
fn passive_pages_require_a_complete_public_row_before_storage_and_after_updates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let replica = Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536)?;
    let instance = crate::at(&address()?, crate::Entity::Row([7; 32]), vec![])?;
    let ui = crate::at(&instance, crate::Entity::Row([7; 32]), vec!["[UI]".into()])?;
    let mut page = image();
    page["address"] = json!(ui.to_string());
    page["plan"] = json!("verified");
    page["hasMore"] = json!(false);
    page["rows"][0]["references"]["1"] = json!({});
    page["layout"] = json!(["Title: ", 1]);
    let save = |page: &Json| -> Result<Option<String>> {
        hold(&replica, &ui)?.record_passive(&ui, page.clone());
        replica.flush()?;
        Ok(replica.passive_text(&instance)?.map(|(text, _)| text))
    };
    let private = json!(Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        ..Default::default()
    });
    for (path, value) in [
        ("/plan", json!("other")),
        ("/view", json!(4)),
        ("/address", json!("other")),
        ("/instanceExistence", private.clone()),
        ("/existence", private.clone()),
        ("/rows/0/existence", private.clone()),
        ("/rows/0/labels/1/0", private),
        ("/rows/0/labels/1", json!([])),
        ("/rows/0/fields/1", json!({"title": "nested"})),
        ("/rows/0/references/1", json!({"other":1})),
        ("/rows/0/metadata/1/wrapped", json!(true)),
        ("/rows", json!([])),
        ("/layout", json!(["no matching field"])),
        ("/layout", json!([2])),
        ("/generation", Json::Null),
        ("/hasMore", json!(true)),
    ] {
        let mut changed = page.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(save(&changed)?.is_none(), "denied initial {path}");
        let next = page["position"].as_u64().unwrap() + 1;
        page["position"] = json!(next);
        assert_eq!(save(&page)?.as_deref(), Some("Title: a retained title"));
        changed["position"] = json!(next);
        assert!(save(&changed)?.is_none(), "withdrawn {path}");
        assert!(save(&page)?.is_none(), "retired position {path}");
        page["position"] = json!(next + 1);
    }
    assert!(replica.load(&ui, &json!({}), &Read::default())?.is_none());
    let mut withdrawn = page.clone();
    withdrawn["generation"] = json!(2);
    withdrawn["rows"] = json!([]);
    assert!(save(&withdrawn)?.is_none());
    assert!(save(&page)?.is_none(), "retired writer");
    Ok(())
}

#[cfg(feature = "engine")]
#[test]
fn named_and_passive_holds_reject_delayed_public_images_after_withdrawal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536);
    let live = open()?;
    let other = open()?;
    let ui = crate::at(
        &address()?,
        crate::Entity::Row([7; 32]),
        vec!["[UI]".into()],
    )?;
    let save = |writer: &Replica, page: &Json| -> Result<()> {
        let h = hold(writer, &ui)?;
        h.record(page);
        h.record_passive(&ui, page.clone());
        writer.flush()
    };
    let available = |expected: bool| -> Result<()> {
        assert_eq!(
            live.load(&ui, &json!({}), &Read::default())?.is_some(),
            expected
        );
        assert_eq!(live.passive_text(&ui)?.is_some(), expected);
        Ok(())
    };
    let mut page = image();
    page["address"] = json!(ui.to_string());
    page["plan"] = json!("verified");
    page["hasMore"] = json!(false);
    page["rows"][0]["references"]["1"] = json!({});
    page["layout"] = json!([1]);
    save(&live, &page)?;
    available(true)?;
    let mut denied = page.clone();
    denied["position"] = json!(8);
    denied["existence"] = json!(Label {
        confidentiality: vec![vec![Atom::User("private".into())]],
        ..Default::default()
    });
    save(&live, &denied)?;
    for (position, user) in [(6, 9), (8, 9), (7, 10), (9, 8)] {
        page["position"] = json!(position);
        page["userPosition"] = json!(user);
        save(&other, &page)?;
        available(false)?;
    }
    page["userPosition"] = json!(9);
    save(&other, &page)?;
    available(true)?;
    hold(&live, &ui)?.remove();
    live.remove_passive(&ui);
    live.flush()?;
    save(&other, &page)?;
    available(false)?;
    page["generation"] = json!(2);
    page["position"] = json!(1);
    save(&open()?, &page)?;
    save(&other, &denied)?;
    available(true)
}

#[test]
fn denial_before_the_first_image_requires_a_new_subscription() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536);
    let live = open()?;
    let sibling = open()?;
    let address = address()?;
    let delayed = hold(&sibling, &address)?;
    hold(&live, &address)?.remove();
    live.flush()?;
    let load = || live.load(&address, &json!({}), &Read::default());
    delayed.record(&image());
    sibling.flush()?;
    assert!(load()?.is_none());
    hold(&sibling, &address)?.record(&image());
    sibling.flush()?;
    assert!(load()?.is_some());
    let old = hold(&sibling, &address)?;
    hold(&live, &address)?.remove();
    live.flush()?;
    let mut newer = image();
    newer["position"] = json!(12);
    old.record(&newer);
    sibling.flush()?;
    assert!(load()?.is_none());
    hold(&sibling, &address)?.record(&newer);
    sibling.flush()?;
    assert!(load()?.is_some());
    Ok(())
}

#[test]
fn cleanup_from_a_busy_subscription_cannot_remove_its_replacement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let replica = Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536)?;
    let address = address()?;
    let load = || replica.load(&address, &json!({}), &Read::default());
    let mut active = hold(&replica, &address)?;
    let delayed = active.clone();
    active.restart();
    active.record(&image());
    delayed.remove();
    replica.flush()?;
    assert!(load()?.is_some());
    active.remove();
    replica.flush()?;
    assert!(load()?.is_none());
    Ok(())
}

#[cfg(feature = "engine")]
#[test]
fn only_the_first_terminal_error_fences_a_reopened_window() -> Result<()> {
    use crate::ClientError;
    let dir = tempfile::tempdir()?;
    let replica = Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536)?;
    let address = address()?;
    let load = || replica.load(&address, &json!({}), &Read::default());
    let old = hold(&replica, &address)?;
    old.record(&image());
    replica.flush()?;
    old.passive_error(&ClientError::Timeout);
    let closed = crate::Failure(json!({"status":"closing"}));
    old.passive_error(&ClientError::classify(closed.into()));
    replica.flush()?;
    assert!(load()?.is_some());
    let failure = ClientError::Protocol("Lost binding".into());
    old.passive_error(&failure);
    replica.flush()?;
    assert!(load()?.is_none());
    let mut newer = image();
    newer["position"] = json!(7);
    let fresh = hold(&replica, &address)?;
    fresh.record(&newer);
    old.clone().passive_error(&failure);
    replica.flush()?;
    assert!(load()?.is_some());
    fresh.open_failed(&ClientError::NotFound("Gone".into()));
    replica.flush()?;
    assert!(load()?.is_none());
    Ok(())
}

#[test]
fn stored_lease_and_live_follow_share_a_claim_until_the_last_close() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let connect = |budget| Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], budget);
    let screen = connect(65536)?;
    let address = address()?;
    let output = hold(&screen, &address)?;
    output.record(&image());
    screen.flush()?;
    let (_, observed) = screen
        .load(&address, &json!({}), &Read::default())?
        .unwrap()
        .into_parts();
    let pressure = connect(64)?;
    let insert = |id: u8| -> Result<()> {
        let confirmed = now();
        pressure.database()?.write(Output {
            hold: [id; 32],
            space: output.space,
            generation: 1,
            position: 1,
            user_position: None,
            confirmed,
            expires: confirmed + 60000,
            bytes: vec![id; 8],
        })
    };
    let first = LiveOutput::new(&screen, output.id);
    let other = LiveOutput::new(&screen, output.id);
    let displayed = observed.clone();
    drop(observed);
    drop(first);
    screen.flush()?;
    insert(1)?;
    assert!(displayed.is_current(&screen));
    drop(displayed);
    screen.flush()?;
    insert(2)?;
    assert!(screen.database()?.load(output.id, now())?.is_some());
    drop(other);
    screen.flush()?;
    insert(3)?;
    assert!(screen.database()?.load(output.id, now())?.is_none());
    assert!(pressure.database()?.load([3; 32], now())?.is_some());
    Ok(())
}

#[test]
fn window_lifetimes_do_not_wait_for_the_sqlite_writer() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let screen = Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536)?;
    let lock = screen.database()?;
    let (done, wait) = std::sync::mpsc::channel();
    let reader = screen.clone();
    let task = std::thread::spawn(move || {
        for key in 0..128 {
            drop(LiveOutput::new(&reader, [key; 32]));
        }
        done.send(()).unwrap();
    });
    let result = wait.recv_timeout(std::time::Duration::from_secs(5));
    drop(lock);
    task.join().unwrap();
    result?;
    screen.flush()?;
    assert!(!screen.is_invalid());

    Ok(())
}

#[test]
fn offline_discovery_requires_the_signed_origin_pin_and_original_deadline() -> Result<()> {
    use commonfabric_core_protocol::lifecycle::sign_description;
    let dir = tempfile::tempdir()?;
    let connect = |person, server| {
        Replica::open(
            dir.path(),
            &credentials(person, server),
            None,
            [3; 32],
            65536,
        )
    };
    let replica = connect(1, 2)?;
    let endpoint = "wss://localhost:8090";
    let observed = now() - 1000;
    let signed = |server: u8, authority: &str, valid: Json| -> Result<Json> {
        let signer = SigningKey::from_seed(&[server; 32]);
        let mut body = json!({
            "identity": signer.did().as_str(), "socket":"/ws",
            "validFor":valid, "serverBuild":"offline example build"
        });
        sign_description(&signer, authority, &mut body)?;
        Ok(body)
    };
    let store = |body, time| -> Result<()> {
        replica.remember_description(Arc::new(Discovery {
            origin: endpoint.into(),
            observed: time,
            body,
        }));
        replica.flush()
    };
    let good = signed(2, "localhost:8090", json!(60_000))?;
    store(good.clone(), observed)?;
    let offline = connect(1, 2)?;
    let copy = offline
        .server_description("wss://localhost:8090/ws")?
        .unwrap();
    assert_eq!(copy.observed_ms, observed);
    assert_eq!(copy.expires_ms, observed + 60_000);
    assert_eq!(copy.body, good);
    for alias in [
        "ws://localhost:8090",
        "wss://localhost:8091",
        "wss://127.0.0.1:8090",
    ] {
        assert!(offline.server_description(alias)?.is_none());
    }
    assert!(
        offline
            .server_description("wss://localhost:8090/path")
            .is_err()
    );
    assert!(connect(2, 2)?.server_description(endpoint)?.is_none());
    assert!(connect(1, 3)?.server_description(endpoint)?.is_none());
    for file in replica.root.read_dir()? {
        let data = std::fs::read(file?.path())?;
        let marker = b"offline example build";
        assert!(!data.windows(marker.len()).any(|w| w == marker));
    }
    let mut bad = good.clone();
    bad["socket"] = json!("/other");
    for (index, body) in [
        bad,
        signed(2, "example.org", json!(60_000))?,
        signed(3, "localhost:8090", json!(60_000))?,
        signed(2, "localhost:8090", json!(1))?,
        signed(2, "localhost:8090", json!(u64::MAX))?,
        signed(2, "localhost:8090", json!(0))?,
        signed(2, "localhost:8090", Json::Null)?,
    ]
    .into_iter()
    .enumerate()
    {
        store(body, observed + 1 + index as u64)?;
        assert!(offline.server_description(endpoint)?.is_none());
    }
    store(good.clone(), observed + 20)?;
    assert!(offline.server_description(endpoint)?.is_some());
    // The clock moved back between discovery and the asynchronous save.
    let future = now() + 60_000;
    store(good, future)?;
    assert!(offline.server_description(endpoint)?.is_none());
    let (start, end, _) = offline.database()?.load_description(future)?.unwrap();
    assert_eq!((start, end), (future, future + 60_000));
    replica.erase()?;
    assert!(offline.server_description(endpoint)?.is_none());
    Ok(())
}

#[tokio::test]
async fn recovery_orders_the_checkpoint_after_removal_even_with_a_full_writer_queue() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let replica = Replica::open(dir.path(), &credentials(1, 2), None, [3; 32], 65536)?;
    let address = address()?;
    let mut active = hold(&replica, &address)?;
    let stale = active.clone();
    let recovery = {
        let _lock = replica.database()?;
        // The confirmation holds the writer ahead of the withdrawal.
        active.record(&image());
        active.remove();
        while replica
            .writer
            .try_send(Work::Flush(mpsc::channel().0))
            .is_ok()
        {}
        let mut recovery = Box::pin(active.recover());
        let mut cx = std::task::Context::from_waker(futures_util::task::noop_waker_ref());
        assert!(recovery.as_mut().poll(&mut cx).is_pending());
        assert!(!stale.ended.0.load(std::sync::atomic::Ordering::Relaxed));
        recovery
    };
    recovery.await?;
    assert!(active.checkpoint > stale.checkpoint);
    assert!(
        replica
            .load(&address, &json!({}), &Read::default())?
            .is_none()
    );
    // A withdrawal also fences the old positions.
    let mut replacement = image();
    replacement["position"] = json!(7);
    active.record(&replacement);
    stale.remove();
    replica.flush()?;
    assert!(
        replica
            .load(&address, &json!({}), &Read::default())?
            .is_some()
    );
    Ok(())
}
