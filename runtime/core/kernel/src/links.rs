//! Provenance and release of outside link destinations (LABEL-109).

use crate::{Atom, ExternalIngest, IntegrityAtom, Label, within_ceiling};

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

/// Who follows a link, and where it stands.
#[derive(Clone, Copy, Debug)]
pub struct Follower<'a> {
    /// The person whose page shows the link.
    pub viewer: &'a str,
    /// Everybody may read what the space of the link stores.
    pub public_space: bool,
}

/// Decides whether the outside address `url` may leave with the person who
/// follows its link (LABEL-109). `labels` are those of the address and of what
/// chose it, the last one that of its text.
///
/// Following a link releases that the link was there, so the labels of its row
/// and its view do not count. An address that a person entered, unchanged, is
/// released by each person whom every limit on it names. A constant of the plan
/// and an address that code composed need labels that admit everyone. For a
/// composed one, everybody must also be able to read the space, because what
/// the space stores has no label of its own. A mail draft or a telephone number
/// releases nothing, because the program on the person's device shows it first.
pub fn may_follow(
    url: &str,
    labels: &[Label],
    follower: Follower<'_>,
    plan_constant: bool,
) -> bool {
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/SPECS_L
    let Some(text) = labels.last() else {
        return false;
    };
    if opens_a_program(url) {
        return true;
    }
    let ceiling = Label::default();
    (text.integrity.iter().any(is_direct_event)
        && labels.iter().all(|label| may_lift(label, follower.viewer)))
        || ((plan_constant || follower.public_space)
            && labels.iter().all(|label| within_ceiling(label, &ceiling)))
}

fn opens_a_program(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("mailto") || scheme.eq_ignore_ascii_case("tel")
    })
}

/// Each limit offers `person` as one of its readers.
fn may_lift(label: &Label, person: &str) -> bool {
    let names = |atom: &Atom| match atom {
        Atom::User(name)
        | Atom::SpaceReader {
            principal: name, ..
        } => name == person,
        _ => false,
    };
    label
        .confidentiality
        .iter()
        .all(|clause| clause.iter().any(names))
}

#[test]
fn an_outside_link_leaves_with_whoever_may_lift_its_limits() {
    let public = Label::default();
    let private = |names: &[&str]| Label {
        confidentiality: vec![names.iter().map(|&n| Atom::User(n.into())).collect()],
        ..Label::default()
    };
    let typed = |label: Label| Label {
        integrity: vec![direct_event("did:ana".into())],
        ..label
    };
    let follow = |labels: &[Label], viewer, public_space, constant| {
        let follower = Follower {
            viewer,
            public_space,
        };
        for url in ["mailto:ana@example.org", "TEL:+15550123"] {
            assert_eq!(
                may_follow(url, labels, follower, constant),
                !labels.is_empty()
            );
        }
        may_follow("https://example.org/", labels, follower, constant)
    };
    for public_space in [false, true] {
        // Typed: whoever each limit names, and nobody else.
        let own = typed(private(&["did:ana"]));
        assert!(follow(&[own.clone()], "did:ana", public_space, false));
        assert!(!follow(&[own.clone()], "did:ben", public_space, false));
        let shared = typed(private(&["did:ana", "did:ben"]));
        assert!(follow(&[shared], "did:ben", public_space, false));
        let mut both = own.clone();
        both.confidentiality
            .push(vec![Atom::User("did:ben".into())]);
        assert!(!follow(&[both], "did:ana", public_space, false));
        let mut expiring = own.clone();
        expiring.confidentiality.push(vec![Atom::Expires(7)]);
        assert!(!follow(&[expiring], "did:ana", public_space, false));
        // What chose the address counts too.
        let secret = private(&["did:ben"]);
        assert!(!follow(
            &[secret, typed(public.clone())],
            "did:ana",
            public_space,
            false
        ));
        assert!(follow(
            &[private(&["did:ana"]), typed(public.clone())],
            "did:ana",
            public_space,
            false
        ));
        // Only the text itself can say that a person entered it.
        let composed = [typed(public.clone()), public.clone()];
        assert_eq!(
            follow(&composed, "did:ana", public_space, false),
            public_space
        );
        // A constant, and an address that code composed.
        assert!(follow(&[public.clone()], "did:ana", public_space, true));
        assert_eq!(
            follow(&[public.clone()], "did:ana", public_space, false),
            public_space
        );
        for constant in [false, true] {
            assert!(!follow(
                &[private(&["did:ana"])],
                "did:ana",
                public_space,
                constant
            ));
            assert!(!follow(&[], "did:ana", public_space, constant));
        }
    }
}
