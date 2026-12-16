//! Provenance and release of outside link destinations (LABEL-109).

use crate::{ExternalIngest, IntegrityAtom, Label, within_ceiling};

pub const DIRECT_EVENT: &str = "cf:direct-event";

/// Marks an unchanged control value for local link
/// release. The empty digest keeps this marker outside every integrity floor.
pub fn direct_event(sender: String) -> IntegrityAtom {
    IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
        channel: DIRECT_EVENT.into(),
        audience: sender,
        received_at: String::new(),
        value_digest: String::new(),
    })
}

pub fn is_direct_event(atom: &IntegrityAtom) -> bool {
    matches!(atom, IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
        channel, audience, received_at, value_digest,
    }) if channel == DIRECT_EVENT && audience.starts_with("did:")
        && received_at.is_empty() && value_digest.is_empty())
}

/// Checks the view, row, optional wrappers, and URL against the release ceiling.
/// Only the URL leaf can supply direct-event provenance.
/// A policy may attest authorship independently of who supplied the bytes.
pub fn can_release(existence: &Label, row: &Label, labels: &[Label], plan_constant: bool) -> bool {
    // RULING-PENDING(LABEL-109) Outside destinations have a public ceiling.
    // Refuse composed URLs until an exchange rule establishes upstream intent.
    let ceiling = Label::default();
    labels.last().is_some_and(|leaf| {
        (plan_constant || leaf.integrity.iter().any(is_direct_event))
            && [existence, row]
                .into_iter()
                .chain(labels)
                .all(|label| within_ceiling(label, &ceiling))
    })
}

#[test]
fn outside_links_require_origin_and_every_label_to_fit() {
    let public = Label::default();
    let direct = Label {
        integrity: vec![direct_event("did:alice".into())],
        ..Label::default()
    };
    let private = Label {
        confidentiality: vec![vec![crate::Atom::User("did:alice".into())]],
        ..Label::default()
    };
    let release = |labels: &[Label], constant| can_release(&public, &public, labels, constant);
    assert!(release(std::slice::from_ref(&public), true));
    assert!(!release(std::slice::from_ref(&public), false));
    assert!(release(&[public.clone(), direct.clone()], false));
    assert!(!release(&[direct.clone(), public.clone()], false));
    assert!(!release(&[private.clone(), direct.clone()], false));
    assert!(!release(std::slice::from_ref(&private), true));
    assert!(!release(&[], true));

    let leaf = std::slice::from_ref(&public);
    assert!(can_release(&direct, &direct, leaf, true));
    assert!(!can_release(&direct, &direct, leaf, false));
    for (existence, row) in [(&private, &public), (&public, &private)] {
        assert!(!can_release(existence, row, leaf, true));
        assert!(!can_release(
            existence,
            row,
            std::slice::from_ref(&direct),
            false
        ));
    }
}
