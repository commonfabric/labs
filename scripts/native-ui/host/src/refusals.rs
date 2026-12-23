//! Exercise invalid evidence inside a test host. The CLI never accepts a
//! serialized review to sign on behalf of a caller.
use super::*;
use commonfabric_core_client::Failure;
use commonfabric_core_identity::{Role, Scope};

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the disposable space created by Demo.command --verify"]
async fn mounted_actions() -> Result<()> {
    tokio::task::LocalSet::new().run_until(run()).await
}

async fn run() -> Result<()> {
    let root = std::env::var("CF_NATIVE_FIXTURE")?;
    let base = Path::new(&root);
    let load =
        |file: &str| -> Result<J> { Ok(serde_json::from_slice(&fs::read(base.join(file))?)?) };
    let pin = load("studio-terminal.json")?;
    let grant = &pin["grant"];
    let mut env = load("session.json")?;
    let registry = base.join("native").join(
        grant["address"]
            .as_str()
            .unwrap()
            .rsplit_once("cfrow1:")
            .unwrap()
            .1,
    );
    let original = fs::read(&registry)?;
    for case in [
        "template",
        "provider",
        "private",
        "disclosure",
        "reader",
        "history",
        "session",
    ] {
        env["CF_JOURNAL"] = json!(format!("checks-{case}"));
        let scope = (case == "reader").then_some(Scope {
            role: Role::Reader,
            ..Scope::ALL
        });
        let mut client = connect(base, &env, scope).await?;
        let mut parameters = vec![1, 0, 0, 0, 3];
        parameters.extend_from_slice(&0f64.to_le_bytes());
        let mut stream = client
            .follow_handle(
                &parse_lenient(pin["follow"].as_str().unwrap(), None)?,
                Read {
                    count: Some(1),
                    parameters,
                    ..Read::default()
                },
            )
            .await?;
        let packet = stream.labeled().await?.json;
        // The disposable server shares this clock. Receipt bounds the
        // render time from above even if the challenge was delayed.
        let received = commonfabric_core_client::now();
        let edit = packet["edits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == "update")
            .unwrap();
        let raw = edit["fields"].as_object().unwrap().values().next().unwrap();
        let (root, frame) = Frame::decode(raw, &pin, &packet, &[0; 32], true)?;
        let (stored, inert) = Frame::decode(raw, &pin, &packet, &[0; 32], false)?;
        assert!(inert.controls.is_empty());
        assert!(!stored.to_string().contains("reviewBadge"));
        let children = root["children"].as_array().unwrap();
        assert_eq!(
            children.last().unwrap()["reviewBadge"],
            "Fabric · binding verified"
        );
        assert!(
            children[..children.len() - 1]
                .iter()
                .all(|n| n.get("reviewBadge").is_none())
        );
        for key in ["verb", "view"] {
            let mut wrong = pin.clone();
            wrong["review"][key] = json!("mismatch");
            assert!(Frame::decode(raw, &wrong, &packet, &[0; 32], true).is_err());
        }
        let mut missing = packet.clone();
        missing["render_seq"] = J::Null;
        assert!(Frame::decode(raw, &pin, &missing, &[0; 32], true).is_err());
        let (address, mut review) = frame
            .controls
            .into_values()
            .find_map(|(_, a)| match a {
                Action::Gesture(addr, review) => Some((addr, review)),
                _ => None,
            })
            .ok_or("No reviewed control")?;
        for key in ["action", "surface", "integrity"] {
            let mut wrong = review.clone();
            wrong["shown"][key] = json!("Other");
            let target = parse_lenient(&address, None)?;
            let error = client
                .mounted_gesture(&target, random()?, &wrong, &pin)
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), "Unapproved mounted action");
        }
        let mut meta: J = serde_json::from_slice(&original)?;
        match case {
            "template" => {
                meta["graph"]["mounts"][pin["slot"].as_str().unwrap()] = json!(
                    review["manifest"]
                        .as_str()
                        .unwrap()
                        .replace("Keep", "Release")
                )
            }
            "provider" => meta["source"] = load("desk-terminal.json")?["grant"]["source"].clone(),
            "private" => {
                let bytes = Zeroizing::new(fs::read(env["CF_KEY_FILE"].as_str().unwrap())?);
                meta["test_reader"] = json!(
                    SigningKey::from_seed(bytes.as_slice().try_into()?)
                        .did()
                        .as_str()
                );
            }
            "disclosure" => review["shown"]["level"] = json!("90"),
            "history" => {
                let set = parse_lenient(pin["verbs"]["setLevel"].as_str().unwrap(), None)?;
                let reply = client
                    .call(&set, json!({"0":90}), random()?, &mut |_| Ok(false))
                    .await?;
                assert_eq!(reply["status"], "committed");
                assert_eq!(stream.labeled().await?.json["status"], "delta");
            }
            "session" => {
                env["CF_JOURNAL"] = json!("other-session");
                client = connect(base, &env, None).await?;
            }
            "reader" => {}
            _ => unreachable!(),
        }
        let target = parse_lenient(&address, None)?;
        let event = random()?;
        // Exercise the intended refusal without racing a render newer
        // than the lease clock. Never retry an activation.
        let lag = received.saturating_sub(client.gesture_time_ms());
        if lag > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(lag)).await;
        }
        assert!(client.gesture_time_ms() >= received);
        let changed = matches!(case, "template" | "provider" | "private");
        if changed {
            fs::write(&registry, serde_json::to_vec(&meta)?)?;
        }
        let result = client.mounted_gesture(&target, event, &review, &pin).await;
        if changed {
            fs::write(&registry, &original)?;
        }
        let reply = match result {
            Ok(value) => value,
            Err(err) => match err.downcast::<Failure>() {
                Ok(f) => f.0,
                Err(err)
                    if matches!(case, "history" | "session")
                        && err.to_string() == "Protocol error: StaleRender" =>
                {
                    json!({"status":"refused"})
                }
                Err(err) => return Err(err),
            },
        };
        assert!(
            matches!(reply["status"].as_str(), Some("refused" | "rejected")),
            "{case}: {}",
            reply["status"]
        );
        println!("{case} refused");
        if case == "reader" {
            reader_refusal(base, &env, &pin, client).await?;
        }
    }
    widget_access(base, &env, &load("card-widget.json")?).await
}

async fn reader_refusal(base: &Path, env: &J, pin: &J, reader: Client) -> Result<()> {
    let (events, input) = channel::channel(1);
    let (output, frames) = frames::channel();
    let task = tokio::task::spawn_local(drive(Remote(reader), pin.clone(), input, output, 0));
    let (frames, first) = receive(frames).await?;
    fn button(node: &J) -> Option<&J> {
        if node["key"] == "h" {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(button)
    }
    let high = button(&first["root"]).unwrap();
    events
        .send(json!({"action":high["action"],"value":high["value"],"text":""}))
        .await?;
    let (frames, notice) = receive(frames).await?;
    assert_eq!(notice["actionError"], "Action refused");
    assert_eq!(notice["root"], first["root"]);
    let mut env = env.clone();
    env["CF_JOURNAL"] = json!("other-writer");
    let mut writer = connect(base, &env, None).await?;
    let set = parse_lenient(pin["verbs"]["setLevel"].as_str().unwrap(), None)?;
    let reply = writer
        .call(&set, json!({"0":45}), random()?, &mut |_| Ok(false))
        .await?;
    assert_eq!(reply["status"], "committed");
    let (_, next) = receive(frames).await?;
    assert_eq!(next["cursor"], first["cursor"]);
    assert!(next["actionError"].is_null());
    assert!(next["root"].to_string().contains("45%"));
    drop(events);
    task.await??;
    println!("Reader received a refusal and the next live update on the same surface");
    Ok(())
}

async fn receive(frames: Frames) -> Result<(Frames, J)> {
    tokio::task::spawn_blocking(move || {
        let frame = frames.recv_timeout(std::time::Duration::from_secs(15))?;
        Ok((frames, frame))
    })
    .await?
}

// Only the disposable, synthetic verification fixture grants public access.
async fn widget_access(base: &Path, env: &J, pin: &J) -> Result<()> {
    use commonfabric_core_client::{Entity, at};
    use std::{sync::mpsc::RecvTimeoutError, time::Duration};
    let address = parse_lenient(pin["follow"].as_str().unwrap(), None)?;
    let mut admin = connect(base, env, None).await?;
    let session = Session::open(base)?;
    let timeout = Duration::from_secs(15);
    let mut widget = None;
    for method in ["grant", "revoke", "grant"] {
        let action = at(&address, Entity::SpaceInstance, vec![method.into()])?;
        let args = if method == "grant" {
            json!({"subject":"","role":1})
        } else {
            json!({"subject":""})
        };
        let reply = admin
            .call(&action, args, random()?, &mut |_| Ok(true))
            .await?;
        assert_eq!(reply["status"], "committed", "{reply}");
        if method == "grant" {
            let card = session.surface("card", "widget")?;
            let frame = card.frames.recv_timeout(timeout)?;
            assert_eq!(frame["status"], "current");
            assert_eq!(frame["root"]["kind"], "widget-stack");
            widget = Some(card);
        } else {
            let card = widget.take().unwrap();
            assert_eq!(
                card.frames.recv_timeout(timeout),
                Err(RecvTimeoutError::Disconnected)
            );
            println!("Revoking everyone withdrew the owner's live widget");
        }
    }
    Ok(())
}
