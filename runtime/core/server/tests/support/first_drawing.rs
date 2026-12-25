//! Compares the server's drawing of a first screen with that of the browser
//! core, which gets the labels in the form that the viewer may see.

use commonfabric_core_abi::Core;
use commonfabric_core_exec::client::views::Edit;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_store::schema::Value;

/// Delivers an encoded first message with the sequence number 1 to a new core.
/// The core renders the screen that the message draws, so its first frame adds
/// nothing (CLIENT-59).
pub fn check(message: &[u8]) {
    let mut core = Core::default();
    let reply = core.deliver(message);
    assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
    let frame = core.tick(&[b"CRAB\x01".as_slice(), &0f64.to_le_bytes(), &[0; 4]].concat());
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

/// Whether the rows have a link without the address that the reader may not see.
pub fn withholds_an_address(rows: &[u8]) -> bool {
    edits(rows).iter().any(|edit| match edit {
        Edit::Update { fields, .. } => fields
            .values()
            .flatten()
            .any(|field| field.value == Some(Value::Opaque(vec![]))),
        _ => false,
    })
}

fn edits(rows: &[u8]) -> Vec<Edit> {
    let changes = commonfabric_core_abi::decode_projection(rows, false).expect("a projection");
    changes.into_values().flatten().collect()
}
