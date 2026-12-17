//! Signed events, reviewed render slices, and provisional session edits.

use super::{Result, Run, probes};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::{array, collections::VecDeque, hint::black_box, sync::Arc};

type Chunk = Arc<[u64; 256]>;

fn micro_frame(run: &Run) {
    let durable: Chunk = Arc::new(array::from_fn(|i| i as u64));
    let mac = Hmac::<Sha256>::new_from_slice(&[7; 32]).unwrap();
    run.measure_prepared(
        "F39",
        "Check a 16-byte HMAC-SHA256 tag on 128 bytes and copy a 256-row chunk for one update",
        |sample| {
            let mut frame = [0; 128];
            frame[..8].copy_from_slice(&(sample as u64).to_le_bytes());
            let mut signer = mac.clone();
            signer.update(&frame);
            let tag: [u8; 16] = signer.finalize().into_bytes()[..16].try_into().unwrap();
            (frame, tag, durable.clone())
        },
        |(frame, tag, mut live)| {
            let mut verifier = mac.clone();
            verifier.update(&frame);
            probes::tag(verifier.verify_truncated_left(&tag)).unwrap();
            let sequence = u64::from_le_bytes(*frame.first_chunk().unwrap());
            Arc::make_mut(&mut live)[sequence as usize % 256] = sequence + 256;
            probes::written(1);
            live
        },
        |sample, live| {
            for (row, value) in live.iter().enumerate() {
                assert_eq!(durable[row], row as u64);
                let expected = if row == sample % 256 {
                    sample + 256
                } else {
                    row
                };
                assert_eq!(*value, expected as u64);
            }
        },
    );
}

fn reviewed_action(run: &Run) {
    let values: [[u8; 32]; 5] = array::from_fn(|i| [i as u8; 32]);
    let labels: [[u8; 64]; 5] = array::from_fn(|i| [i as u8 + 5; 64]);
    let provenance = [10_u8; 32];
    let mut slice = Vec::new();
    for i in 0..5 {
        slice.extend(values[i]);
        slice.extend(labels[i]);
    }
    slice.extend(provenance);
    let expected = (Sha256::digest(slice), Sha256::digest(values.concat()));
    run.measure(
        "F41",
        "CLIENT-65 SHA-256 over the 512-byte labeled slice and its 160 bytes of disclosed values",
        |_| {
            let mut snapshot = Sha256::new();
            let mut discloses = Sha256::new();
            for (value, label) in black_box(&values).iter().zip(black_box(&labels)) {
                snapshot.update(value);
                snapshot.update(label);
                discloses.update(value);
            }
            snapshot.update(black_box(provenance));
            (
                probes::digest(snapshot.finalize()),
                probes::digest(discloses.finalize()),
            )
        },
        |_, actual| assert_eq!(actual, expected),
    );
}

#[derive(Debug, PartialEq)]
struct Revert {
    rows: [u64; 32],
    text: String,
}

fn revert(run: &Run) {
    let durable: Chunk = Arc::new(array::from_fn(|i| i as u64));
    let text = "the durable document";
    run.measure_prepared(
        "F43",
        "Drop a 32-row overlay, rebase one insertion and enqueue the revert on four socket queues",
        |sample| {
            let mut root = durable.clone();
            Arc::make_mut(&mut root)[..32].fill(256 + sample as u64);
            // The surviving edit follows an expired insertion in the live text.
            let expired = "expired ";
            let live_offset = 4 + expired.len();
            let queues: [_; 4] = array::from_fn(|_| VecDeque::with_capacity(1));
            (root, live_offset, expired.len(), queues)
        },
        |(root, offset, removed, mut queues)| {
            drop(root);
            let mut rebased = String::from(black_box(text));
            rebased.insert_str(offset - removed, "new ");
            let delta = Arc::new(Revert {
                rows: *durable.first_chunk().unwrap(),
                text: rebased,
            });
            for queue in &mut queues {
                queue.push_back(probes::enqueue(delta.clone()));
            }
            queues
        },
        |_, queues| {
            let expected = Revert {
                rows: array::from_fn(|i| i as u64),
                text: "the new durable document".into(),
            };
            for queue in queues {
                assert_eq!(queue.len(), 1);
                assert_eq!(*queue[0], expected);
            }
        },
    );
}

pub(super) fn run(run: &Run) -> Result<()> {
    if run.includes("F38") {
        signature(run)?;
    }
    micro_frame(run);
    reviewed_action(run);
    revert(run);
    Ok(())
}

fn signature(run: &Run) -> Result<()> {
    use std::ffi::c_void;

    unsafe extern "C" {
        fn floor_sign(message: *const u8, signature: *mut u8) -> *mut c_void;
        fn floor_verify(key: *mut c_void, message: *const u8, signature: *const u8) -> i32;
        fn EVP_PKEY_free(key: *mut c_void);
    }

    struct PublicKey(*mut c_void);
    impl Drop for PublicKey {
        fn drop(&mut self) {
            // floor_sign transfers one owned key to this wrapper.
            unsafe { EVP_PKEY_free(self.0) };
        }
    }

    let mut message = [42_u8; 256];
    let mut signature = [0_u8; 3309];
    // Both buffers have the exact sizes required by the one-shot signing helper.
    let key = PublicKey(unsafe { floor_sign(message.as_ptr(), signature.as_mut_ptr()) });
    if key.0.is_null() {
        return Err("F38 needs an OpenSSL provider with ML-DSA-65 (OpenSSL 3.5 or newer)".into());
    }
    // The decoded public key and fixed-length buffers outlive every call.
    let verify =
        |message: &[u8; 256]| unsafe { floor_verify(key.0, message.as_ptr(), signature.as_ptr()) };
    message[0] ^= 1;
    assert_eq!(verify(&message), 0);
    message[0] ^= 1;
    run.measure(
        "F38",
        "Verify one ML-DSA-65 signature on 256 bytes with a decoded OpenSSL public key",
        |_| probes::signature(verify(&message)),
        |_, valid| assert_eq!(valid, 1),
    );
    Ok(())
}
