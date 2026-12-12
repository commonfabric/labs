//! Counts threads in a separate test executable so other tests cannot affect the result.

#![cfg(all(feature = "server", any(target_os = "macos", target_os = "linux")))]

use commonfabric_core_store::binding::Store;

#[cfg(target_os = "linux")]
fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}

#[cfg(target_os = "macos")]
fn threads() -> usize {
    // Darwin's -M prints one line per Mach thread, including the main thread.
    let output = std::process::Command::new("/bin/ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(output.status.success());
    let count = String::from_utf8(output.stdout).unwrap().lines().count();
    assert!(count > 1);
    count - 1
}

#[test]
fn one_hundred_open_stores_share_bounded_checkpoint_threads() {
    let dir = tempfile::tempdir().unwrap();
    let before = threads();
    let stores: Vec<_> = (0..100)
        .map(|id| Store::open(dir.path().join(id.to_string())).unwrap())
        .collect();
    let after = threads();
    println!("100 open stores: {before} -> {after} OS threads");
    assert!(after <= before + 4);
    for store in stores {
        store.park().unwrap();
    }
}
