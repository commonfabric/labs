#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_client::Label;
use commonfabric_core_kernel::{Atom, can_access, can_write, join_labels, make_principal};
use commonfabric_core_protocol::outcome::{ObservationLabel, decode_label, encode_label};

#[test]
fn t_client_23_redactions_compare_by_commitment_and_never_supply_clearance() {
    let observed = |id, digest| {
        let label = Label {
            confidentiality: vec![vec![Atom::Redacted { digest }]],
            ..Default::default()
        };
        let encoded = encode_label(&ObservationLabel {
            disposition: None,
            id,
            label,
        })
        .unwrap();
        assert!(decode_label(&encoded[..encoded.len() - 1]).is_none());
        decode_label(&encoded).unwrap().label
    };
    let a = observed(1, [1; 32]);
    let same = observed(2, [1; 32]);
    let other = observed(1, [2; 32]);
    assert_eq!(a, same);
    assert_ne!(a, other);
    assert!(can_write(&a, &same));
    assert!(!can_write(&a, &other));
    assert!(!can_write(&a, &Label::default()));
    let joined = join_labels(&a, &other);
    assert!(can_write(&a, &joined));
    assert!(can_write(&other, &joined));
    assert!(!can_write(&joined, &a));
    let facts = [
        Atom::User("viewer".into()),
        Atom::Redacted { digest: [1; 32] },
        Atom::Redacted { digest: [2; 32] },
    ];
    let viewer = make_principal(0, &facts);
    assert!(!can_access(&viewer, &a));
    assert!(!can_access(&viewer, &joined));
}
