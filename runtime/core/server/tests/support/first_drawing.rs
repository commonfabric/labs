//! Compares the server's drawing of a first screen with that of the browser
//! core, which gets the labels in the form that the viewer may see.

use commonfabric_core_abi::Core;
use commonfabric_core_exec::client::views::{Edit, Field};
use commonfabric_core_ir::plan::UnavailableReason;
use commonfabric_core_kernel::{Atom, Label};

/// Delivers an encoded first message with the sequence number 1 to a new core.
/// The core renders the screen that the message draws, so its first frame adds
/// nothing (CLIENT-59).
pub fn check(message: &[u8]) {
    let mut core = Core::default();
    let reply = core.deliver(message);
    assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
    let frame = core.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat());
    // An empty frame has no templates and no changes.
    assert!(
        frame.starts_with(b"CRAB\x01\x00\0\0\0\0\0\0\0\0"),
        "{frame:?}"
    );
}

/// Whether a label in the rows names `reader` and hides an alternative to them.
pub fn redacts(rows: &[u8], reader: &str) -> bool {
    let reader = Atom::User(reader.into());
    let hides = |label: &Label| {
        label.confidentiality.iter().any(|clause| {
            clause.contains(&reader)
                && clause
                    .iter()
                    .any(|atom| matches!(atom, Atom::Redacted { .. }))
        })
    };
    edits(rows).iter().any(|edit| match edit {
        Edit::Update { label, fields, .. } => {
            let values = fields.values().flatten();
            label.iter().any(hides) || values.flat_map(|field| &field.labels).any(hides)
        }
        _ => false,
    })
}

/// How many fields of the rows say that the reader may not see their value.
pub fn withheld(rows: &[u8]) -> usize {
    let refused = |field: &&Field| field.reason == Some(UnavailableReason::Refused);
    let count = |edit: &Edit| match edit {
        Edit::Update { fields, .. } => fields.values().flatten().filter(refused).count(),
        _ => 0,
    };
    edits(rows).iter().map(count).sum()
}

fn edits(rows: &[u8]) -> Vec<Edit> {
    let changes = commonfabric_core_abi::decode_projection(rows, false).expect("a projection");
    changes.into_values().flatten().collect()
}
