//! Install compiled artifacts over a socket in a private operator directory.

use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
    path::Path,
    sync::Arc,
};

use crate::{Failure, Result, directory::Space, store::upgrade::Artifact};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as Params, State},
    routing::post,
};
use serde_json::Value;

type Spaces = Arc<BTreeMap<String, Arc<Space>>>;

async fn install(
    State(spaces): State<Spaces>,
    Params((space, name)): Params<(String, String)>,
    Json(artifact): Json<Artifact>,
) -> Result<Json<Value>> {
    let space = spaces
        .get(&space)
        .cloned()
        .ok_or_else(|| Failure::new(404, "Unknown operator target"))?;
    let receipt =
        tokio::task::spawn_blocking(move || space.with(|db| db.install_pattern(&name, artifact)))
            .await
            .map_err(Failure::internal)??;
    Ok(Json(receipt))
}

pub(crate) fn start(dir: &Path, spaces: BTreeMap<String, Arc<Space>>) -> io::Result<()> {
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
        .open(dir.join("host.lock"))?;
    lock.try_lock().map_err(io::Error::from)?;
    let socket = dir.join("install.sock");
    match socket.symlink_metadata() {
        Ok(meta) if meta.file_type().is_socket() => fs::remove_file(&socket)?,
        Ok(_) => return Err(io::Error::other("Operator socket path is occupied")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = tokio::net::UnixListener::bind(&socket)?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
    let router = Router::new()
        .route("/spaces/{space}/install/{name}", post(install))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(Arc::new(spaces));
    tokio::spawn(async move {
        let _lock = lock;
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("Operator listener stopped: {error}");
        }
    });
    Ok(())
}
