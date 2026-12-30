//! Copies and snapshots of stopped deployments for comparisons across servers.

use commonfabric_core_store::{
    binding::{Row, Store},
    schema::RelationKey,
};
use std::{fs, path::Path};

/// A copy keeps the space's private mint, so even newly allocated identifiers
/// must agree. Each listener owns its own directory and SQLite files.
pub fn copy_world(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for item in fs::read_dir(src).unwrap() {
        let item = item.unwrap();
        let target = dst.join(item.file_name());
        if item.path().is_dir() {
            copy_world(&item.path(), &target)
        } else {
            fs::copy(item.path(), target).unwrap();
        }
    }
}

/// Every row, including field labels and owners, in relation and identifier order.
pub fn rows(path: &Path) -> Vec<(RelationKey, Vec<Row>)> {
    let store = Store::open(path).unwrap();
    store
        .read(|snapshot| {
            let mut relations = snapshot.relations();
            relations.sort();
            relations
                .into_iter()
                .map(|key| Ok((key, snapshot.scan_relation(key)?)))
                .collect()
        })
        .unwrap()
}
