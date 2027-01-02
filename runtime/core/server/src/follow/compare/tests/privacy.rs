//! A branch keeps the values at its fork and the readers of the last release
//! that declared each field, even if a later release removes that field.

use super::*;
use commonfabric_core_client::{ClientError, Entity, Read, Surface, at};
use commonfabric_core_exec::space_instance::Role;
use serde_json::{Value, json};

const NOTES: &str = r#"
import {handler, pattern, type Confidential, type Default, type PatternState, type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type Words<T> = T;
interface Note {rank: number; text: Words<string>}
type State = {notes: Default<Note[], []>};
type Output = {edit: Verb<void>; words: Words<string>; count: number};
const edit = handler<void, State>((_, s) => {
    for (const note of s.notes) note.text = "second";
    if (s.notes.length === 0) s.notes.push({rank: 1, text: "original note"});
});
export const Notes = pattern<State, Output>((s: PatternState<State>) => ({
    edit: edit(s),
    words: s.notes.map(note => note.text).join(","),
    count: s.notes.length,
}));
"#;

/// Publishes the first release of a pattern or its next version.
pub(super) async fn release(
    host: &mut Host,
    source: &Address,
    text: &str,
    lock: Option<&str>,
    n: u8,
    base: u64,
) -> Value {
    let save = Save {
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), text.into())].into(),
            lock: lock.map(|s| s.as_bytes().to_vec()),
        },
        condition: if base == 0 {
            Condition::First
        } else {
            Condition::Revision(base)
        },
        check: false,
        update_lock: lock.is_some(),
        edits: vec![],
        event_id: [n; 32],
    };
    let saved = committed(host.client.send_save(source, save).await.unwrap());
    let lineage = crate::auth::decode_hex(saved["lineage"].as_str().unwrap()).unwrap();
    let options = Publish {
        audience: (base == 0).then_some(Audience::Everyone),
        base,
        offer_source: true,
    };
    let published = host
        .client
        .publish(source, lineage, options, [n + 1; 32], |_| {});
    committed(published.await.unwrap());
    saved
}

/// Opens the branch that this person made at the first edit.
async fn fork(host: &Host, root: &Path, person: u8, space: &Address, position: u64) -> Client {
    let credentials = Arc::new(Credentials {
        signer: SigningKey::from_seed(&[person; 32]),
        chain: vec![],
        scope: None,
        deployment: Some(SigningKey::from_seed(&[DEPLOYMENT; 32]).did().clone()),
    });
    let endpoint = format!("ws://{}", host.authority);
    let journal = Journal(root.join(format!("journal-{person}")));
    let mut client = Client::connect(&endpoint, credentials.clone(), journal.clone(), None)
        .await
        .unwrap();
    let branch = at(space, Entity::SpaceInstance, vec!["branch".into()]).unwrap();
    let args = json!({"position": hex::encode(position.to_le_bytes())});
    let reply = client
        .call(&branch, args, [60 + person; 32], &mut |_| Ok(false))
        .await
        .unwrap();
    let id = committed(reply)["branch"].as_u64().unwrap();
    drop(client);
    Client::connect(&endpoint, credentials, journal, Some(id))
        .await
        .unwrap()
}

/// What the page delivers. A withheld page can end before its first frame.
async fn fields(client: &mut Client, instance: &str, view: &str) -> Vec<Value> {
    let address = parse_lenient(&format!("{instance}/{view}"), None).unwrap();
    let read = match client
        .read(&address, Read::default())
        .await
        .map_err(ClientError::classify)
    {
        Ok(read) => read,
        Err(ClientError::NotFound(_) | ClientError::Refused { class: None, .. }) => return vec![],
        Err(error) => panic!("{view}: {error:?}"),
    };
    read["edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|edit| edit["op"] == "update")
        .flat_map(|edit| edit["fields"].as_object().unwrap().values().cloned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_followed_release_deleting_a_private_field_keeps_it_private_on_an_older_branch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("public")).unwrap();
    let mut host = Host::start(root).await;
    let owner = SigningKey::from_seed(&[1; 32]).did().clone();
    let text = NOTES.replace("OWNER", owner.as_ref());
    let origin = host.create(None, 10).await;
    let address = host.address(origin);
    let first = release(&mut host, &address, &text, None, 11, 0).await;
    let lineage = first["lineage"].as_str().unwrap();
    let id = crate::auth::decode_hex(lineage).unwrap();
    let publisher = Source {
        address,
        lineage: id,
        publisher: owner,
    };
    let follower = host.create(Some(id), 15).await;
    let space = host.address(follower);
    host.follow(follower, &publisher, Mode::Review, 16).await;
    committed(
        host.client
            .apply(&space, id, Apply::Release(1), [17; 32])
            .await
            .unwrap(),
    );
    committed(
        host.client
            .unfollow(&space, Some(id), [18; 32])
            .await
            .unwrap(),
    );
    let verb = |name: &str| at(&space, Entity::SpaceInstance, vec![name.into()]).unwrap();
    let args = json!({"lineage": lineage, "bindings": {}, "root": false});
    let made = host
        .client
        .call(&verb("instantiate"), args, [19; 32], &mut |_| Ok(false))
        .await
        .unwrap();
    let made = committed(made);
    let instance = made["instance"].as_str().unwrap();
    let other = SigningKey::from_seed(&[2; 32]);
    let grant = json!({"subject":hex::encode(other.did().digest()), "role":Role::Owner as u8});
    let granted = host
        .client
        .call_reviewed(
            &verb("grant"),
            grant,
            [20; 32],
            Surface::Native,
            &mut |_| Ok(true),
        )
        .await
        .unwrap();
    committed(granted.json);
    let edit = parse_lenient(&format!("{instance}/edit"), None).unwrap();
    let added = host
        .client
        .call(&edit, json!({}), [21; 32], &mut |_| Ok(false))
        .await
        .unwrap();
    assert!(committed(added).get("position").is_none());
    let head = host.shared.heads.get(follower).unwrap();
    let position = head.root.positions().batch;
    let mut own = fork(&host, root, 1, &space, position).await;
    let mut peer = fork(&host, root, 2, &space, position).await;
    assert_eq!(
        fields(&mut peer, instance, "words").await,
        [json!("original note")]
    );
    committed(
        host.client
            .call(&edit, json!({}), [22; 32], &mut |_| Ok(false))
            .await
            .unwrap(),
    );

    // The same follow installs both the restriction and the deletion.
    let catalog = host.create(None, 30).await;
    let publisher = Source {
        address: host.address(catalog),
        ..publisher
    };
    let private = text.replace("Words<T> = T", "Words<T> = Confidential<T, Owner>");
    let second = release(
        &mut host,
        &publisher.address,
        &private,
        first["lock"].as_str(),
        31,
        0,
    )
    .await;
    host.follow(follower, &publisher, Mode::Review, 33).await;
    committed(
        host.client
            .apply(&space, id, Apply::Release(1), [34; 32])
            .await
            .unwrap(),
    );
    let restricted = fields(&mut peer, instance, "words").await;
    let deleted = private
        .replace("; text: Words<string>", "")
        .replace(r#"for (const note of s.notes) note.text = "second";"#, "")
        .replace(r#", text: "original note""#, "")
        .replace(
            r#"s.notes.map(note => note.text).join(",")"#,
            r#""removed""#,
        );
    release(
        &mut host,
        &publisher.address,
        &deleted,
        second["lock"].as_str(),
        35,
        1,
    )
    .await;
    committed(
        host.client
            .apply(&space, id, Apply::Release(2), [37; 32])
            .await
            .unwrap(),
    );
    assert_eq!(
        fields(&mut own, instance, "words").await,
        [json!("original note")]
    );
    let count = fields(&mut peer, instance, "count").await;
    assert!(
        matches!(&count[..], [value] if value.as_f64() == Some(1.0)),
        "{count:?}"
    );
    let removed = fields(&mut peer, instance, "words").await;
    assert!(
        !removed.contains(&json!("original note")),
        "after deletion {removed:?}, after restriction {restricted:?}"
    );
    assert!(
        !restricted.contains(&json!("original note")),
        "after restriction {restricted:?}"
    );
    drop((own, peer));
    host.stop().await;
}
