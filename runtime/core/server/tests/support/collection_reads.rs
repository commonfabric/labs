//! Reads of a collection of instances by browsers and by clients without the
//! engine, for which the server evaluates every view.

use super::{
    compile,
    gesture::{Harness, click},
    installed,
    socket::*,
};
use commonfabric_core_abi::session::ClientKind;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, FieldId, RelationId, decode_executable},
};
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::protocol::*;
use commonfabric_core_store::{
    binding::Store,
    instances::{InterfaceCell, InterfaceRow, InterfaceSource, Labeled},
    labels::LabelStore,
    schema::{RelationKey, Value as Stored, key::Kind},
};
use futures_util::{SinkExt, StreamExt};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};
use tokio_tungstenite::tungstenite::Message;

/// The space and the collection that `Harness::seed_members` fills.
const SPACE: u8 = 7;
const COLLECTION: [u8; 32] = [8; 32];

/// `Wall` uses both patterns for the interface, so that their plans provide it.
const ALBUM: &str = r#"
import { handler, isUnavailable, pattern, UI, type PatternState, type Default,
  type Members, type InstanceRef } from "@commonfabric/pattern-language";
interface Photo { name: string; note: string }
interface State { name: Default<string, "">; note: Default<string, ""> }
export const Lake = pattern((s: PatternState<State>) => ({
  name: s.name, note: s.note, [UI]: <p>{s.name}</p>
}));
export const Peak = pattern((s: PatternState<State>) => ({
  name: s.name, note: s.note, [UI]: <p>{s.note}</p>
}));
const Frame = pattern((s: PatternState<{ item: InstanceRef<Photo> }>) => ({ [UI]: <div>{s.item}</div> }));
export const Wall = pattern((_: PatternState<{}>) => {
  const lake = Lake({ name: "Lake", note: "Cold" });
  const peak = Peak({ name: "Peak", note: "High" });
  return { [UI]: <div><Frame item={lake}/><Frame item={peak}/></div> };
});
interface Album {
  title: Default<string, "Summer">;
  items: Members<Photo>;
  cards: Default<{ name: string }[], []>;
  tags: Default<string[], []>;
}
const rename = handler<void, Pick<Album, "cards">>((_, s) => {
  for (const card of s.cards) card.name = "Renamed";
});
export default pattern((s: PatternState<Album>) => ({
  title: s.title, names: s.items.map((photo) => photo.name), notes: s.items.map((photo) => photo.note),
  guarded: s.items.map((photo) => isUnavailable(photo.note) ? "No note" : photo.note),
  [UI]: <main><h1>{s.title}</h1><button type="button" onClick={rename(s)}>Rename</button>
    {s.items.map((photo) => <p>{photo.name}: {photo.note}</p>)}
    {s.cards.map((card) => <i>{card.name}</i>)}{s.tags.map((tag) => <b>{tag}</b>)}
  </main>
}));
"#;

/// What the collection holds. Everybody may read `Peak`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Photos {
    Readable,
    /// Only the owner may read the note of `Lake`.
    PrivateNote,
    /// Only the owner may know that `Lake` is in the collection.
    HiddenLake,
    Empty,
}

struct Album {
    path: PathBuf,
    plan: CompiledPlan,
    reader: ExecutablePlan,
    /// The instance and the page of each photo.
    photos: BTreeMap<String, ([u8; 32], u32)>,
}

impl Album {
    /// Installs the reader and the two photos. The first person owns the space.
    fn install() -> (tempfile::TempDir, Self) {
        let plan = compile(ALBUM);
        let dir = tempfile::tempdir().unwrap();
        let photos = Harness::seed_members(dir.path(), &plan, &[1, 2], None, 0);
        let reader = decode_executable(&plan.plan_bytes).unwrap();
        let album = Self {
            path: installed::path(dir.path(), SPACE),
            plan,
            reader,
            photos,
        };
        (dir, album)
    }

    async fn serve(&self, dir: tempfile::TempDir, viewers: &[u8]) -> Harness {
        let server = installed::serve(dir.path()).await;
        Harness::open(dir, self.plan.clone(), viewers, server).await
    }

    fn view(&self, name: &str) -> u32 {
        self.plan.updated_lock.views.active[&format!("{}.{name}", self.plan.root)]
    }

    fn store(&self) -> Store {
        Store::open(&self.path).unwrap()
    }

    fn root(&self) -> Id {
        let store = self.store();
        let id = store.configured_instance(self.reader.header.lineage);
        store.park().unwrap();
        id.unwrap()
    }

    /// The identifiers of the interface's fields.
    fn fields(&self) -> [u32; 2] {
        let (_, photo) = self.reader.interface.requires.first_key_value().unwrap();
        ["name", "note"].map(|name| {
            let field = photo
                .outputs
                .iter()
                .find(|(_, f)| f.name.current == name.into());
            field.unwrap().0.0
        })
    }

    /// Writes the entries of the collection again. No operation of the server
    /// adds a member, so the entries come from here.
    fn list(&self, photos: Photos) {
        let mut store = self.store();
        let collection = Id::from_bytes(COLLECTION);
        let owner = Label {
            confidentiality: vec![vec![Atom::User(key(1).did().to_string())]],
            ..Default::default()
        };
        let private = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(owner.clone()))
            .unwrap();
        let entries = Self::entries(&store);
        assert_eq!(entries.len(), 2);
        store
            .write(|w| {
                for (occurrence, mut row) in entries {
                    if photos == Photos::Empty {
                        w.delete_interface(collection, occurrence)?;
                        continue;
                    }
                    let is_lake = row.instance == self.photos["Lake"].0;
                    let texts = if is_lake {
                        ["Lake", "Cold"]
                    } else {
                        ["Peak", "High"]
                    };
                    let class = |withheld| if is_lake && withheld { private } else { 0 };
                    row.existence = class(photos == Photos::HiddenLake);
                    let labels = [row.existence, class(photos != Photos::Readable)];
                    let mut kinds = BTreeMap::new();
                    for ((field, label), text) in self.fields().into_iter().zip(labels).zip(texts) {
                        let value = Stored::text(&text.into());
                        let cell = InterfaceCell::Value(Labeled { label, value });
                        row.fields.insert(field, cell);
                        kinds.insert(FieldId(field), Kind::Text);
                    }
                    w.put_interface(collection, occurrence, &row, &kinds, &[])?;
                }
                Ok(())
            })
            .unwrap();
        store.park().unwrap();
    }

    /// Makes the entry of `Lake` follow the name of a card in the album.
    fn follow_card(&self) {
        let lock = &self.plan.updated_lock;
        let relation = lock.relations.active["entry#default.cards"];
        let name = lock.fields[&relation].active["name"];
        let relation = RelationId(relation);
        let lineage = self.reader.header.lineage;
        let mut store = self.store();
        let instance = Id::from_bytes(self.photos["Lake"].0);
        let (lake, card) = store
            .read(|s| {
                let cards = s.scan_relation(RelationKey { lineage, relation })?;
                Ok((s.instance(instance)?.unwrap(), cards[0].id))
            })
            .unwrap();
        let source = InterfaceSource {
            lineage: lineage.0,
            relation: relation.0,
            row: card,
            columns: self.fields().map(|field| (field, name)).into(),
        };
        let kinds = self.fields().map(|field| (FieldId(field), Kind::Text));
        let (occurrence, _) = Self::entries(&store)
            .into_iter()
            .find(|(_, row)| row.instance == *instance.as_bytes())
            .unwrap();
        let collection = Id::from_bytes(COLLECTION);
        store
            .write(|w| w.project_interface(collection, occurrence, &lake, source, &kinds.into()))
            .unwrap();
        store.park().unwrap();
    }

    fn entries(store: &Store) -> Vec<(Id, InterfaceRow)> {
        let collection = Id::from_bytes(COLLECTION);
        let all = |_: &_, _: &mut _| Ok(true);
        store
            .read(|s| s.projected_interfaces(collection, None, None, &[], all, |_, _, _| Ok(true)))
            .unwrap()
    }
}

#[derive(Clone, Copy, Debug)]
enum Client {
    Browser,
    /// `cf` and the other clients without the engine.
    Row,
}

#[derive(Clone, Copy, Debug)]
struct Reader {
    person: u8,
    client: Client,
    /// Whether it reads once or subscribes.
    once: bool,
}

impl Reader {
    /// Returns the bytes of the first answer to a new session.
    async fn open(self, app: &Harness, instance: Id, view: u32) -> (Socket, Vec<u8>) {
        let kind = match self.client {
            Client::Browser => browser(),
            Client::Row => ClientKind::Row,
        };
        let url = format!("ws://{}/ws", app.addr);
        let (mut socket, _) = open_kind(url, self.person, kind).await;
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 42,
            space: key(SPACE).did().digest().to_vec(),
            instance: instance.as_bytes().to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let options = ReadOptions {
            once: self.once,
            ..Default::default()
        };
        let request = request.encode_scoped(&options, None).unwrap();
        loop {
            let message = Message::Binary(request.clone().into());
            socket.send(message).await.unwrap();
            let reply = socket.next().await.unwrap().unwrap().into_data().to_vec();
            let ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { retry_after_ms },
                ..
            }) = ServerMessage::decode(&reply).unwrap()
            else {
                return (socket, reply);
            };
            tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
        }
    }
}

/// Whether the bytes hold `text` as the wire carries it.
fn has(bytes: &[u8], text: &str) -> bool {
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(wide.len()).any(|w| w == wide)
}

/// The texts that a view of the album shows to a person, or `None` if it is
/// refused. A member that the person may not know of refuses each read of
/// the collection (LABEL-39), and so does a required field that they may not
/// read (VIEW-82).
fn shown(photos: Photos, person: u8, view: &str) -> Option<&'static [&'static str]> {
    let owner = person == 1;
    Some(match (view, photos) {
        ("title", _) => &["Summer"],
        ("[UI]", Photos::Empty) => &["Summer"],
        (_, Photos::Empty) => &[],
        (_, Photos::HiddenLake) if !owner => return None,
        ("names", _) => &["Lake", "Peak"],
        ("guarded", Photos::PrivateNote) if !owner => &["No note", "High"],
        ("notes" | "[UI]", Photos::PrivateNote) if !owner => return None,
        ("notes" | "guarded", _) => &["Cold", "High"],
        _ => &["Summer", "Lake", "Peak", "Cold", "High"],
    })
}

/// A member with a private entry is as real as it gets: no path of the server
/// can add one yet.
#[tokio::test]
async fn every_client_reads_a_collection_under_the_same_rule() {
    let (mut dir, album) = Album::install();
    let root = album.root();
    let mut refusals = BTreeMap::new();
    for photos in [
        Photos::Readable,
        Photos::PrivateNote,
        Photos::HiddenLake,
        Photos::Empty,
    ] {
        album.list(photos);
        let app = album.serve(dir, &[]).await;
        for (person, client, once) in [
            (1, Client::Browser, false),
            (1, Client::Row, true),
            (2, Client::Browser, false),
            (2, Client::Browser, true),
            (2, Client::Row, false),
            (2, Client::Row, true),
        ] {
            let reader = Reader {
                person,
                client,
                once,
            };
            for name in ["title", "names", "notes", "guarded", "[UI]"] {
                let case = format!("{name} with {photos:?} for {reader:?}");
                let (_, reply) = reader.open(&app, root, album.view(name)).await;
                let Some(texts) = shown(photos, person, name) else {
                    let answer = ServerMessage::decode(&reply).unwrap();
                    assert!(
                        matches!(answer, ServerMessage::Refusal(_)),
                        "{case}: {answer:?}"
                    );
                    // It tells no more than that something is withheld.
                    let refusal = refusals.entry((format!("{client:?}"), once, name));
                    assert_eq!(refusal.or_insert_with(|| reply.clone()), &reply, "{case}");
                    continue;
                };
                let answer = ServerMessage::decode(&reply).unwrap();
                assert!(
                    matches!(answer, ServerMessage::First(_)),
                    "{case}: {answer:?}"
                );
                // A client without the engine gets no list of a page.
                let outer = name == "[UI]" && matches!(client, Client::Row);
                for text in ["Summer", "Lake", "Peak", "Cold", "High", "No note"] {
                    let expected = texts.contains(&text) && (!outer || text == "Summer");
                    assert_eq!(has(&reply, text), expected, "{text} in {case}");
                }
            }
        }
        dir = app.stop().await;
    }
}

#[tokio::test]
async fn a_client_without_the_engine_follows_the_members_of_a_collection() {
    let (dir, album) = Album::install();
    album.list(Photos::Readable);
    album.follow_card();
    let root = album.root();
    let mut app = album.serve(dir, &[1]).await;
    let reader = Reader {
        person: 2,
        client: Client::Row,
        once: false,
    };
    let (mut socket, first) = reader.open(&app, root, album.view("names")).await;
    assert!(has(&first, "Card") && has(&first, "Peak"));
    let renamed = app.fire(0, click("Rename")).await;
    assert!(matches!(renamed.outcome, Some(Outcome::Committed { .. })));
    let update = tokio::time::timeout(Duration::from_secs(30), socket.next()).await;
    let update = update.unwrap().unwrap().unwrap().into_data();
    assert!(has(&update, "Renamed"));
    app.shutdown().await;
}
