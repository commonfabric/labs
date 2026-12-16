//! Prepares signed spaces and installs the compiled source before measurement.
use super::wire::{login, receive};
use commonfabric_core_client::{Id, Result, now, random};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::space_instance::{PrincipalId, SpaceVerbId};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{ExecutablePlan, TypeDef, TypeId, decode_executable},
};
use commonfabric_core_protocol::{
    administration::{Condition, Options},
    outcome::Value,
    protocol::{ClientMessage, Disposition, EventMessage, FrameMessage, Outcome, Shown},
    source::{SaveResult, SourceBundle, SourceMessage},
    space::arguments,
};
use commonfabric_core_server::{compile::CompileMode, launch};
use commonfabric_core_server::{
    directory::{CreationPolicy, Directory, sharded_path},
    protocol::{CreateResult, Genesis},
};
use commonfabric_core_store::{
    binding::Store,
    members::{Role, Subject},
};
use futures_util::{SinkExt, StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio_tungstenite::tungstenite::Message;

#[derive(Serialize, Deserialize)]
pub struct Fixture {
    pub pattern: String,
    pub users: usize,
    pub seed: Id,
    pub rooms: Vec<Room>,
    pub plan: Id,
    pub verb: u32,
    pub view: u32,
    pub text_field: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Room {
    pub space: Id,
    pub instance: Id,
}

pub fn key(seed: Id, user: usize) -> SigningKey {
    SigningKey::from_seed(&content_hash(
        &[&seed[..], &(user as u64).to_le_bytes()].concat(),
    ))
}

// Bound the history so each period exercises the same projection size.
const ROOM: &str = r#"
import {
  type AuthoredByCurrentUser, type Default, handler, pattern, type PatternState,
  type PerSpace, type Principal, type Verb, type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

interface Message {
  sender: Principal;
  body: AuthoredByCurrentUser<string>;
  at: number;
}
interface Room {
  messages: PerSpace<WriteAuthorizedBy<Default<Message[], []>, typeof post>>;
}
const post: (state: Room) => Verb<{ body: string }> = handler<{ body: string }, Room>(
  ({ body }, state, { issuer, time }) => {
    state.messages.push({ sender: issuer, body, at: time });
    if (state.messages.length > 10) {
      const first = state.messages.at(0);
      if (first !== undefined) state.messages.remove(first);
    }
  },
);
export const Chat = pattern((s: PatternState<Room>) => ({
  post: post(s),
  latest: s.messages.map((m) => ({ sender: m.sender, body: m.body, at: m.at })),
}));
"#;

fn compile(pattern: &str) -> Result<(ExecutablePlan, SourceBundle)> {
    macro_rules! source {
        ($file:literal) => {
            (
                $file.to_string(),
                include_str!(concat!("../../../../../../patterns/", $file)).to_string(),
            )
        };
    }
    let modules = match pattern {
        "note" => vec![source!("apps/shared-note/main.tsx")],
        "room" => vec![("room.ts".into(), ROOM.into())],
        "counter" => vec![source!("examples/counter/main.tsx")],
        _ => return Err("Expected note, room or counter".into()),
    };
    let request = CompileRequest {
        entry: modules[0].0.clone(),
        modules: modules.into_iter().collect(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    };
    let response = compile_in_process(&request);
    let CompileResponse::Analyzed {
        executable: Some(output),
        ..
    } = response
    else {
        return Err(format!("Cannot compile {pattern}: {response:?}").into());
    };
    let bundle = SourceBundle {
        entry: request.entry,
        modules: request.modules,
        lock: Some(
            output
                .updated_lock
                .to_json()
                .map_err(|e| format!("Invalid lock {e:?}"))?
                .into_bytes(),
        ),
    };
    Ok((decode_executable(&output.plan_bytes)?, bundle))
}

/// Resolves the text argument slot from the handler type.
fn text_field(plan: &ExecutablePlan, ty: TypeId) -> Result<u32> {
    let (id, field) = match &plan.types[ty.0 as usize] {
        TypeDef::Record { fields } if fields.len() == 1 => {
            let (&id, v) = fields.iter().next().unwrap();
            (id, v)
        }
        TypeDef::Row { fields } if fields.len() == 1 => {
            let (id, v) = fields.iter().next().unwrap();
            (id.0, v)
        }
        _ => return Err("Expected a single text field".into()),
    };
    if plan.types[field.ty.0 as usize] != TypeDef::String {
        return Err("Expected a string argument".into());
    }
    Ok(id)
}

struct Setup<'a> {
    root: &'a Path,
    lineage: commonfabric_core_ir::plan::LineageId,
    users: usize,
    spaces: usize,
    seed: Id,
}

impl Setup<'_> {
    fn create(&self, directory: &Directory, index: usize) -> Result<Room> {
        let signer = SigningKey::from_seed(&random()?);
        let space = signer.did().digest();
        let principal = PrincipalId(key(self.seed, index).did().digest());
        let lineage = self.lineage;
        let mut g = Genesis {
            space_id: space,
            first_owner: principal.0,
            created_at_ms: now(),
            root: Some(lineage),
            signature: vec![],
        };
        g.signature = signer.try_sign(&g.signing_bytes())?.to_vec();
        let CreateResult::Created { space_instance, .. } = directory.create(principal, &g)? else {
            return Err("Space creation refused".into());
        };
        Ok(Room {
            space,
            instance: space_instance,
        })
    }

    fn members(&self, index: usize, room: Room) -> Result<()> {
        if index + self.spaces >= self.users {
            return Ok(());
        }
        let space = room.space;
        let path = sharded_path(&self.root.join("spaces/data"), space);
        let mut db = Store::open(path.join("space.sqlite"))?;

        for user in (index..self.users).step_by(self.spaces).skip(1) {
            let actor = PrincipalId(key(self.seed, user).did().digest());
            db.set_member(Subject::Principal(actor), Some(Role::Writer))?;
        }
        db.park()?;
        Ok(())
    }
}

pub fn seed(root: &Path, pattern: &str, users: usize, spaces: usize) -> Result<()> {
    if spaces == 0 || spaces > users {
        return Err("Expected 1 <= spaces <= users".into());
    }
    for name in [
        "CF_LISTEN",
        "CF_DATA_DIR",
        "CF_STATIC_DIR",
        "CF_SIGNING_SEED_FILE",
        "CF_CREATION_FILE",
    ] {
        if std::env::var_os(name).is_some() {
            return Err(format!("Unset {name} to seed an isolated deployment").into());
        }
    }
    let mut directory = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.create(root)?;
    let (plan, bundle) = compile(pattern)?;
    let (name, output) = match pattern {
        "counter" => ("increment", "value"),
        "room" => ("post", "latest"),
        _ => ("setTitle", "title"),
    };
    let (verb, export) = plan
        .interface
        .verbs
        .iter()
        .find(|(_, v)| v.name.current.index_key() == name.as_bytes())
        .ok_or("Missing verb")?;
    let view = plan
        .interface
        .outputs
        .iter()
        .find(|(_, v)| v.name.current.index_key() == output.as_bytes())
        .ok_or("Missing output")?
        .0;
    let mut fixture = Fixture {
        pattern: pattern.into(),
        users,
        seed: random()?,
        plan: commonfabric_core_ir::plan::executable_hash(&plan)?.0,
        view: view.0,
        verb: verb.0,
        text_field: (pattern != "counter")
            .then(|| text_field(&plan, export.argument_row_type))
            .transpose()?,
        rooms: vec![],
    };
    let setup = Setup {
        root,
        lineage: plan.header.lineage,
        users,
        spaces,
        seed: fixture.seed,
    };
    let directory = Directory::open(
        &root.join("spaces"),
        CreationPolicy {
            default: Some(1),
            ..Default::default()
        },
    )?;
    let rooms = parallel(spaces, |i| setup.create(&directory, i))?;
    drop(directory);
    parallel(spaces, |i| setup.members(i, rooms[i]))?;

    fs::write(root.join("signing.seed"), random::<32>()?)?;
    let root = root.canonicalize()?;
    fs::write(
        root.join("server.json"),
        serde_json::to_vec(&serde_json::json!({
            "listen": "127.0.0.1:0", "signing_seed_file": root.join("signing.seed"),
            "data_dir": root, "creation": {}
        }))?,
    )?;
    fixture.rooms = tokio::runtime::Runtime::new()?.block_on(install(
        &root,
        rooms,
        &bundle,
        &fixture,
        setup.lineage.0,
    ))?;
    fs::write(root.join("fixture.json"), serde_json::to_vec(&fixture)?)?;
    Ok(())
}

fn parallel<T: Send>(spaces: usize, work: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let mut rooms = (0..spaces).map(|_| None).collect::<Vec<_>>();
    std::thread::scope(|scope| -> Result<()> {
        let threads = (0..spaces.min(16))
            .map(|_| {
                scope.spawn(|| -> Result<Vec<_>> {
                    let mut assigned = vec![];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= spaces {
                            return Ok(assigned);
                        }
                        assigned.push((i, work(i)?));
                    }
                })
            })
            .collect::<Vec<_>>();
        for t in threads {
            for (i, room) in t.join().unwrap()? {
                rooms[i] = Some(room);
            }
        }
        Ok(())
    })?;
    Ok(rooms.into_iter().map(Option::unwrap).collect())
}

/// Runs the ordinary source save and root initialization on a setup listener.
/// The measured server starts from the closed stores.
async fn install(
    root: &Path,
    rooms: Vec<Room>,
    bundle: &SourceBundle,
    f: &Fixture,
    lineage: Id,
) -> Result<Vec<Room>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(launch::serve(
        root.join("server.json"),
        launch::Options {
            compile_mode: Some(CompileMode::InProcess),
            ..Default::default()
        },
        Some(tx),
    ));
    let ready = rx.await?;
    let url = format!("ws://{}/ws", ready.address);
    let result = stream::iter(rooms.into_iter().enumerate())
        .map(|(i, room)| install_room(&url, i, room, bundle, f, lineage))
        .buffered(12)
        .try_collect()
        .await;
    let _ = ready.stop.send(());
    server.await??;
    result
}

async fn install_room(
    url: &str,
    i: usize,
    room: Room,
    bundle: &SourceBundle,
    f: &Fixture,
    lineage: Id,
) -> Result<Room> {
    let mut s = login(url, key(f.seed, i)).await?;
    let msg = SourceMessage::SavePattern {
        request_id: 1,
        space: room.space.to_vec(),
        bundle: bundle.clone(),
        lock_mode: commonfabric_core_protocol::source::LockMode::Check,
        expected_plan_hash: None,
    };
    let opts = Options {
        condition: Some(Condition::First),
        client_event_id: Some(random::<32>()?.to_vec()),
        ..Default::default()
    };
    s.send(Message::binary(
        msg.encode_with(&opts).ok_or("Invalid save")?,
    ))
    .await?;
    let reply = SourceMessage::decode_with(&receive(&mut s).await?.into_data());
    if !matches!(&reply, Some((SourceMessage::SavePatternResult {
        result: SaveResult::Accepted { plan_hash, .. }, ..
    }, _)) if *plan_hash == f.plan)
    {
        return Err(format!("Save failed {reply:?}").into());
    }
    let args = arguments(
        &[
            (1, Value::Bytes(lineage.to_vec())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(true)),
        ]
        .into(),
    )
    .ok_or("Invalid bindings")?;
    let msg = ClientMessage::Event(EventMessage {
        space: room.space.to_vec(),
        instance: room.instance.to_vec(),
        handler: SpaceVerbId::Instantiate as u32,
        client_event_id: random::<32>()?.to_vec(),
        plan: None,
        created_at_ms: now() as f64,
        arguments: args,
        session_values: vec![],
        evidence: None,
        dependencies: vec![],
        owning_row: None,
    });
    s.send(Message::binary(msg.encode()?)).await?;
    let (frame, _) = FrameMessage::decode_batch(&receive(&mut s).await?.into_data())?;
    if let Some(Outcome::Receipt(r)) = frame.replies.first().map(|r| &r.kind)
        && let Disposition::Committed {
            result: Shown::Value(Value::Bytes(id)),
            ..
        } = &r.disposition
    {
        return Ok(Room {
            instance: id.as_slice().try_into()?,
            ..room
        });
    }
    Err(format!("Instantiation failed {:?}", frame.outcomes).into())
}
