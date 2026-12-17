//! Signed events, reviewed render slices, and provisional session edits.

use super::{Result, Run, probes};
use fips204::{
    ml_dsa_65,
    traits::{KeyGen, Signer, Verifier},
};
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
            verifier.verify_truncated_left(&tag).unwrap();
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

struct ReviewedAction {
    bindings: [[u8; 32]; 5],
    labels: [[u8; 64]; 5],
    provenance: [u8; 32],
}

fn reviewed_input(sample: usize) -> ReviewedAction {
    fn record<const N: usize>(sample: usize, field: usize) -> [u8; N] {
        let mut bytes = [field as u8; N];
        bytes[..8].copy_from_slice(&(sample as u64).to_le_bytes());
        bytes
    }
    ReviewedAction {
        bindings: array::from_fn(|i| record(sample, i)),
        labels: array::from_fn(|i| record(sample, i + 5)),
        provenance: record(sample, 10),
    }
}

fn reviewed_action(run: &Run) {
    run.measure_prepared(
        "F41",
        "CLIENT-65 SHA-256 over the 512-byte labeled slice and its 160 bytes of disclosed values",
        reviewed_input,
        |input| {
            let mut snapshot = Sha256::new();
            let mut discloses = Sha256::new();
            for i in 0..5 {
                snapshot.update(input.bindings[i]);
                snapshot.update(input.labels[i]);
                discloses.update(input.bindings[i]);
            }
            snapshot.update(input.provenance);
            (
                probes::digest(snapshot.finalize()),
                probes::digest(discloses.finalize()),
            )
        },
        |sample, (snapshot, discloses)| {
            let input = reviewed_input(sample);
            let mut slice = Vec::with_capacity(512);
            for (binding, label) in input.bindings.iter().zip(input.labels) {
                slice.extend(binding);
                slice.extend(label);
            }
            slice.extend(input.provenance);
            assert_eq!(snapshot, Sha256::digest(slice));
            assert_eq!(discloses, Sha256::digest(input.bindings.concat()));
        },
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
            probes::written(delta.rows.len());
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
    let (public, private) = ml_dsa_65::KG::keygen_from_seed(&[42; 32]);
    let mut signed = Vec::new();
    for index in 0..16_u64 {
        let mut message = [42; 256];
        message[..8].copy_from_slice(&index.to_le_bytes());
        let signature = private.try_sign_with_seed(&[0; 32], &message, &[])?;
        signed.push((message, signature));
    }
    assert!(!public.verify(&signed[0].0, &signed[1].1, &[]));
    run.measure_prepared(
        "F38",
        "Verify one ML-DSA-65 signature on 256 bytes with a decoded public key",
        |sample| &signed[sample % signed.len()],
        |(message, signature)| probes::signature(public.verify(message, signature, &[])),
        |_, valid| assert!(valid),
    );
    Ok(())
}
