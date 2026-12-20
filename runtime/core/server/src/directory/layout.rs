//! Directory paths share the first two bytes of the space identifier.
//! Flat deployments keep their files in place during catalog initialization.

use super::SpaceId;
use crate::{
    HostResult,
    auth::{decode_hex, hex},
};
use std::{
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// Returns the canonical path under a records, data or restore tree.
pub fn sharded_path(tree: &Path, id: SpaceId) -> PathBuf {
    let key = hex(&id);
    tree.join(&key[..2]).join(&key[2..4]).join(&key)
}

/// Resolves an existing flat entry only when there is no sharded entry.
/// Check each shard before descending, including on paths used for removal.
pub(super) fn locate(tree: &Path, id: SpaceId) -> HostResult<PathBuf> {
    let path = sharded_path(tree, id);
    let parent = path.parent().unwrap();
    for dir in [parent.parent().unwrap(), parent] {
        match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Err("Invalid directory shard".into()),
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    if !path.try_exists()? {
        let flat = tree.join(hex(&id));
        if flat.try_exists()? {
            return Ok(flat);
        }
    }
    Ok(path)
}

/// Makes both levels durable before the leaf can be published.
pub(super) fn prepare(tree: &Path, id: SpaceId) -> HostResult<PathBuf> {
    let path = sharded_path(tree, id);
    let parent = path.parent().unwrap();
    for dir in [parent.parent().unwrap(), parent] {
        match fs::create_dir(dir) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir() => {}
            Err(e) => return Err(e.into()),
        }
        // A concurrent creator may have made the directory but not synced it.
        File::open(dir.parent().unwrap())?.sync_all()?;
    }
    Ok(path)
}

/// Maps a database back to its journal for both supported layouts.
pub(crate) fn journal(database: &Path) -> HostResult<Option<PathBuf>> {
    let Some((root, id)) = directory_space(database) else {
        return Ok(None);
    };
    locate(&root.join("restore"), id).map(Some)
}

fn directory_space(database: &Path) -> Option<(&Path, SpaceId)> {
    if database.file_name()? != "space.sqlite" {
        return None;
    }
    let space = database.parent()?;
    let id = decode_hex(space.file_name()?.to_str()?)?;
    let parent = space.parent()?;
    if parent.file_name()? == "data" {
        return Some((parent.parent()?, id));
    }
    let tree = parent.parent()?.parent()?;
    (tree.file_name()? == "data" && sharded_path(tree, id) == space).then_some((tree.parent()?, id))
}
