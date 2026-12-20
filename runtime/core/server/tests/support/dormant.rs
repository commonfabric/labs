//! Sentinels make any eager record decode or orphan cleanup observable.

use commonfabric_core_server::directory::sharded_path;
use std::{fs, path::Path};

/// Leaves 1,000 inaccessible neighbors beside a real recovery or wake.
pub fn neighbors(root: &Path) -> impl FnOnce() + '_ {
    let mut sentinels = Vec::new();
    for n in 0..1000u32 {
        let id = commonfabric_core_ir::bundle::content_hash(&n.to_be_bytes());
        let record = sharded_path(&root.join("records"), id);
        fs::create_dir_all(record.parent().unwrap()).unwrap();
        fs::write(&record, b"unreadable registration").unwrap();
        let data = sharded_path(&root.join("data"), id);
        fs::create_dir_all(&data).unwrap();
        sentinels.push(data);
    }
    move || assert!(sentinels.iter().all(|data| data.is_dir()))
}
