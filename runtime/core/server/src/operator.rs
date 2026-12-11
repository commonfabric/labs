//! Install compiled artifacts over a socket in a private operator directory.

use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
    path::Path,
    sync::Arc,
};

use crate::{
    App, Failure, Result,
    store::upgrade::{Artifact, OnlineUpgrade},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as Params, Query, State},
    routing::{get, post},
};
use serde_json::{Value, json};

type Spaces = Arc<BTreeMap<String, App>>;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallOptions {
    observation_owner: Option<String>,
}

async fn install(
    State(spaces): State<Spaces>,
    Params((space, name)): Params<(String, String)>,
    Query(options): Query<InstallOptions>,
    Json(artifact): Json<Artifact>,
) -> Result<Json<Value>> {
    let space = spaces
        .get(&space)
        .cloned()
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    let receipt = space
        .with_store(move |db| match options.observation_owner {
            Some(owner) => db.install_pattern_with_observation_owner(&name, artifact, Some(&owner)),
            None => db.install_pattern(&name, artifact),
        })
        .await?;
    Ok(Json(receipt))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryBinding {
    source: String,
    key: Option<Value>,
}

async fn bind_query(
    State(spaces): State<Spaces>,
    Params((space, consumer)): Params<(String, String)>,
    Json(binding): Json<QueryBinding>,
) -> Result<Json<Value>> {
    let app = spaces
        .get(&space)
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    let workload = consumer.clone();
    let receipt = app
        .with_store(move |db| db.bind_query(&consumer, &binding.source, binding.key))
        .await?;
    app.changes.publish(crate::store::Change {
        workload,
        scope: String::new(),
    });
    Ok(Json(receipt))
}

async fn upgrade(
    State(spaces): State<Spaces>,
    Params((space, name)): Params<(String, String)>,
    Json(request): Json<OnlineUpgrade>,
) -> Result<Json<Value>> {
    let app = spaces
        .get(&space)
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    app.sequencer.upgrade(name, request).await.map(Json)
}

#[derive(serde::Deserialize)]
struct MigrationQuery {
    turns: Option<usize>,
}

async fn migrate(
    State(spaces): State<Spaces>,
    Params((space, name)): Params<(String, String)>,
    Query(query): Query<MigrationQuery>,
    Json(request): Json<crate::store::transform::Transform>,
) -> Result<Json<Value>> {
    let app = spaces
        .get(&space)
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    app.sequencer
        .transform(name, request, query.turns)
        .await
        .map(Json)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReclaimRequest {
    lock_revision: u64,
}

async fn reclaim(
    State(spaces): State<Spaces>,
    Params((space, name)): Params<(String, String)>,
    Json(request): Json<ReclaimRequest>,
) -> Result<Json<Value>> {
    let app = spaces
        .get(&space)
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    app.sequencer
        .reclaim_transform(name, request.lock_revision)
        .await
        .map(Json)
}

async fn recover_transforms(spaces: Spaces) {
    for app in spaces.values() {
        let path = app.db.path().to_owned();
        let discovered =
            tokio::task::spawn_blocking(move || crate::store::transform::recoverable(&path))
                .await
                .map_err(Failure::internal)
                .and_then(|result| result);
        match discovered {
            Ok(Some(workload)) => {
                let sequencer = app.sequencer.clone();
                let name = app.space_name.clone();
                tokio::spawn(async move {
                    if let Err(error) = sequencer.resume_transform(workload).await {
                        eprintln!(
                            "Automatic transform recovery in {name} stopped: {}",
                            error.message
                        );
                    }
                });
            }
            Ok(None) => {}
            Err(error) => eprintln!(
                "Unable to discover staged transforms in {}: {}",
                app.space_name, error.message
            ),
        }
    }
}

async fn request_refusal_site(
    State(spaces): State<Spaces>,
    Params((space, name, generation, actor, verb, event)): Params<(
        String,
        String,
        i64,
        String,
        String,
        uuid::Uuid,
    )>,
) -> Result<Json<Value>> {
    let app = spaces
        .get(&space)
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    let note = app
        .with_store(move |db| db.request_refusal_site(&name, &actor, &verb, event, generation))
        .await?;
    Ok(Json(note))
}

async fn metrics(
    State(spaces): State<Spaces>,
    Params(name): Params<String>,
) -> Result<Json<Value>> {
    let app = spaces
        .get(&name)
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    let path = app.db.path().to_owned();
    let totals = tokio::task::spawn_blocking(move || -> Result<Value> {
        if !path.try_exists().map_err(Failure::internal)? {
            return Ok(Value::Null);
        }
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let result = db.query_row(
            "SELECT generation, (SELECT max(sequence) FROM event_batches),
                (SELECT count(*) FROM receipts),
                (SELECT count(*) FROM crr_outbox o WHERE cancelled=0 AND
                    NOT EXISTS(SELECT 1 FROM crr_effect_egress e WHERE e.id=o.id) AND
                    NOT EXISTS(SELECT 1 FROM crr_effect_response r WHERE r.id=o.id))
             FROM writer_meta WHERE singleton=1",
            [],
            |row| {
                Ok(json!({"generation":row.get::<_,i64>(0)?,
                 "lastBatch":row.get::<_,Option<i64>>(1)?,"receipts":row.get::<_,i64>(2)?,
                 "pendingEffects":row.get::<_,i64>(3)?}))
            },
        )?;
        Ok(result)
    })
    .await
    .map_err(Failure::internal)??;
    let space = app.db.clone();
    let views = tokio::task::spawn_blocking(move || space.view_cache_metrics())
        .await
        .map_err(Failure::internal)??;
    let (queued, batch) = app.sequencer.gauges();
    Ok(Json(
        json!({"space":name,"queuedEvents":queued,"currentBatchSize":batch,"store":totals,"sharedViews":views}),
    ))
}

pub(crate) fn bind_private(
    dir: &Path,
    socket_name: &str,
    lock_name: &str,
) -> io::Result<(tokio::net::UnixListener, fs::File)> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        other => other?,
    }
    let metadata = dir.symlink_metadata()?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "Operator directory must be private (0700)",
        ));
    }
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(lock_name))?;
    lock.try_lock().map_err(io::Error::from)?;
    let socket = dir.join(socket_name);
    match socket.symlink_metadata() {
        Ok(meta) if meta.file_type().is_socket() => fs::remove_file(&socket)?,
        Ok(_) => return Err(io::Error::other("Operator socket path is occupied")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = tokio::net::UnixListener::bind(&socket)?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
    Ok((listener, lock))
}

pub(crate) fn start(dir: &Path, spaces: BTreeMap<String, App>) -> io::Result<()> {
    let (listener, lock) = bind_private(dir, "install.sock", "host.lock")?;
    let spaces = Arc::new(spaces);
    tokio::spawn(recover_transforms(spaces.clone()));
    let router = Router::new()
        .route("/spaces/{space}/install/{name}", post(install))
        .route("/spaces/{space}/query-binding/{name}", post(bind_query))
        .route("/spaces/{space}/upgrade/{name}", post(upgrade))
        .route("/spaces/{space}/migrate/{name}", post(migrate))
        .route("/spaces/{space}/reclaim-layout/{name}", post(reclaim))
        .route("/spaces/{space}/metrics", get(metrics))
        .route(
            "/spaces/{space}/source-debug/{name}/{generation}/{actor}/{verb}/{event}",
            get(request_refusal_site),
        )
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(spaces);
    tokio::spawn(async move {
        let _lock = lock;
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("Operator listener stopped: {error}");
        }
    });
    Ok(())
}
