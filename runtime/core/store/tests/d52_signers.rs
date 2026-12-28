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

#[test]
fn t_store_30_sequencer_commits_the_signer_and_log_together() {
    use commonfabric_core_store::{
        log::{EventOutcome, read_batch},
        sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("batch.sqlite");
    let key = [9; 1952];
    let other = [4; 1952];
    let mut store = Store::open(&path).unwrap();
    {
        let mut seq = Sequencer::open(&mut store, Default::default()).unwrap();
        for ingress in 1..=3 {
            let event = QueuedEvent {
                ingress,
                principal: [ingress as u8; 32],
                target: vec![2; 36],
                retry_key: None,
                plan_hash: [0; 32],
                arguments: vec![],
                evidence: Some(vec![3; 3309]),
                admitted_at_ms: 1,
                random_seed: [1; 32],
                provenance: None,
            };
            let mut options = BatchOptions::default();
            let signer = Box::new(if ingress == 3 { other } else { key });
            if ingress == 3 {
                options.write_plane = Some(Box::new(|writer, _| {
                    // A different key must already follow the batch signer.
                    assert_eq!(signers::intern(writer, &[8; 1952])?, 3);
                    Err(Error::Format("Abort after interning"))
                }));
            }
            let result = seq.submit_with_signers(
                vec![event],
                [(ingress, signer)].into(),
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
                },
                options,
            );
            if ingress == 3 {
                assert!(matches!(
                    result,
                    Err(Error::Format("Abort after interning"))
                ));
            } else {
                result.unwrap();
            }
        }
    }
    drop(store);
    let store = Store::open(path).unwrap();
    store
        .read(|s| {
            let id = signers::by_key(s, &key)?.unwrap();
            assert_eq!(signers::by_id(s, id)?, Some(key));
            for n in 1..=2 {
                let log = read_batch(s, 0, n)?.unwrap();
                assert_eq!(log.events[0].signer_id, Some(id));
                assert_eq!(log.events[0].principal, [n as u8; 32]);
                assert_eq!(
                    log.events[0].evidence.as_deref(),
                    Some([3; 3309].as_slice())
                );
            }
            assert!(read_batch(s, 0, 3)?.is_none());
            assert!(signers::by_key(s, &other)?.is_none());
            assert!(signers::by_key(s, &[8; 1952])?.is_none());
            Ok(())
        })
        .unwrap();
}
