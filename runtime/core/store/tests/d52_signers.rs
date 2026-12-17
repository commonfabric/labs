#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use commonfabric_core_store::{
    binding::{Error, Store},
    signers,
};

#[test]
fn t_store_30_interns_by_key_and_rolls_back_with_the_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let key = [9; 1952];
    assert_eq!(store.read(|s| signers::by_key(s, &key)).unwrap(), None);
    let id = store.write(|w| signers::intern(w, &key)).unwrap();
    for _ in 0..100 {
        assert_eq!(store.write(|w| signers::intern(w, &key)).unwrap(), id);
    }
    let other = [2; 1952];
    let result: Result<(), _> = store.write(|w| {
        assert!(signers::intern(w, &other)? > id);
        Err(Error::Format("Aborted batch"))
    });
    assert!(result.is_err());
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.read(|s| signers::by_id(s, id)).unwrap(), Some(key));
    assert_eq!(store.read(|s| signers::by_key(s, &other)).unwrap(), None);
    assert!(store.write(|w| signers::intern(w, &other)).unwrap() > id);
    assert_eq!(store.write(|w| signers::intern(w, &key)).unwrap(), id);
}

#[test]
fn uncommitted_key_does_not_survive_process_exit() {
    const CHILD: &str = "CF_SIGNER_CRASH_TEST";
    if let Some(path) = std::env::var_os(CHILD) {
        let mut store = Store::open(path).unwrap();
        store.write(|w| signers::intern(w, &[1; 1952])).unwrap();
        store
            .write::<()>(|w| {
                signers::intern(w, &[2; 1952])?;
                std::process::exit(17)
            })
            .unwrap();
        unreachable!()
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "uncommitted_key_does_not_survive_process_exit"])
        .env(CHILD, &path)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(17));
    let store = Store::open(path).unwrap();
    assert!(
        store
            .read(|s| signers::by_key(s, &[1; 1952]))
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .read(|s| signers::by_key(s, &[2; 1952]))
            .unwrap()
            .is_none()
    );
}
