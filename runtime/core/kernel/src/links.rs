//! Provenance and release of outside link destinations (LABEL-109).

use crate::{Atom, ExternalIngest, IntegrityAtom, Label, within_ceiling};

pub const DIRECT_EVENT: &str = "cf:direct-event";

/// Marks a text that a person entered into a control, for local link release.
/// The text keeps it as long as it stays as they wrote it (§8.7.2). The empty
/// digest keeps this marker outside every integrity floor.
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

/// Whether a link may have the outside address `url` (CLIENT-110). Nothing
/// contacts the address.
pub fn outside_url(url: &str) -> bool {
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("mailto") || scheme.eq_ignore_ascii_case("tel") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    let destination = url.split_once('#').map_or(url, |(base, _)| base);
    let Ok(uri) = destination.parse::<http::Uri>() else {
        return false;
    };
    uri.scheme_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
        && uri.authority().is_some_and(|a| {
            !a.host().is_empty()
                && !a.as_str().contains('@')
                && (a.as_str() == a.host() || a.port().is_some())
        })
}

/// Decides whether the outside address `url` is sent to `viewer`, so that it
/// leaves when they follow its link (LABEL-109). `labels` are those of the
/// address and of what chose it, the last one that of its text. The caller has
/// checked that the viewer may read the address.
///
/// Following a link releases that the link was there, so the labels of its row
/// and its view do not count. An address that a person entered is
/// released by each person whom every limit on it names. A constant of the plan
/// needs labels that admit everyone. An address that code composed is refused,
/// also where its labels admit everyone, because a value of a private space has
/// no label that says so. A mail draft or a telephone number releases nothing,
/// because the program on the person's device shows it first.
pub fn may_follow(url: &str, labels: &[Label], viewer: &str, plan_constant: bool) -> bool {
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/172
    let Some(text) = labels.last() else {
        return false;
    };
    if opens_a_program(url) {
        return true;
    }
    let ceiling = Label::default();
    (text.integrity.iter().any(is_direct_event)
        && labels.iter().all(|label| may_lift(label, viewer)))
        || (plan_constant && labels.iter().all(|label| within_ceiling(label, &ceiling)))
}

fn opens_a_program(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("mailto") || scheme.eq_ignore_ascii_case("tel")
    })
}

/// Each limit offers `person` as one of its readers.
pub(crate) fn may_lift(label: &Label, person: &str) -> bool {
    label.confidentiality.iter().all(|clause| {
        clause
            .iter()
            .any(|atom| matches!(atom, Atom::User(name) if name == person))
    })
}

/// Checks whether a page may open the instance that a reference names without
/// an act of the person. `people` are those who can see who opened it. `None`
/// means that nobody can.
///
/// Opening tells `people` that the page had the reference. `labels` are those of
/// the reference, of the row that holds it, and of each condition that chose it.
/// `people` must be permitted to read all of them.
pub fn may_open(labels: &[Label], people: Option<&Label>) -> bool {
    people.is_none_or(|people| labels.iter().all(|label| within_ceiling(label, people)))
}

#[test]
fn web_destinations_keep_fragments_out_of_the_authority() {
    assert!(outside_url("HTTP://example.com"));
    assert!(outside_url("HTTPS://example.com"));
    assert!(outside_url("https://example.com#section@1"));
    assert!(outside_url("http://example.com/path?q=@#anchor"));
    assert!(outside_url("mailto:team@example.org?subject=Hello%20there"));
    assert!(outside_url("TEL:+15550123"));
    for invalid in [
        "javascript:alert(1)",
        "data:text/plain,hi",
        "blob:https://example.com/id",
        "file:///tmp/file",
        "cf://example.com",
        "not a URL",
        "tel:",
        "mailto://example.org",
        "mailto:test@example.org\n",
        "http://user:pass@example.com",
        "https://example.com:65536",
        "https://user@example.com#section",
        "https://@example.com#section",
        "https://example.com#back\\slash",
        "https://#example.com",
        "ftp://example.com#section",
    ] {
        assert!(!outside_url(invalid), "{invalid}");
    }
}

#[test]
fn a_part_opens_if_those_who_see_it_may_read_every_label() {
    let public = Label::default();
    let readers = |names: &[&str]| Label {
        confidentiality: vec![
            names
                .iter()
                .map(|n| crate::Atom::User((*n).into()))
                .collect(),
        ],
        ..Label::default()
    };
    let (alice, both) = (readers(&["did:alice"]), readers(&["did:alice", "did:bob"]));
    let private = std::slice::from_ref(&alice);
    // Nobody sees who opens it, so no label matters.
    assert!(may_open(private, None));
    assert!(may_open(&[], Some(&public)));
    assert!(may_open(private, Some(&alice)));
    assert!(may_open(std::slice::from_ref(&both), Some(&alice)));
    for people in [&both, &public] {
        assert!(!may_open(private, Some(people)));
        for mixed in [
            [public.clone(), alice.clone()],
            [alice.clone(), public.clone()],
        ] {
            assert!(!may_open(&mixed, Some(people)));
        }
    }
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
    let follow = |labels: &[&Label], viewer, constant| {
        let labels: Vec<_> = labels.iter().copied().cloned().collect();
        for url in ["mailto:ana@example.org", "TEL:+15550123"] {
            assert_eq!(
                may_follow(url, &labels, viewer, constant),
                !labels.is_empty()
            );
        }
        may_follow("https://example.org/", &labels, viewer, constant)
    };

    // Typed: whoever each limit names, and nobody else.
    let own = typed(private(&["did:ana"]));
    assert!(follow(&[&own], "did:ana", false));
    assert!(!follow(&[&own], "did:ben", false));
    let shared = typed(private(&["did:ana", "did:ben"]));
    assert!(follow(&[&shared], "did:ben", false));
    let mut both = own.clone();
    both.confidentiality
        .push(vec![Atom::User("did:ben".into())]);
    assert!(!follow(&[&both], "did:ana", false));
    let mut expiring = own;
    expiring.confidentiality.push(vec![Atom::Expires(7)]);
    assert!(!follow(&[&expiring], "did:ana", false));
    // What chose the address counts too.
    let entered = typed(public.clone());
    assert!(follow(
        &[&private(&["did:ana"]), &entered],
        "did:ana",
        false
    ));
    assert!(!follow(
        &[&private(&["did:ben"]), &entered],
        "did:ana",
        false
    ));

    // A constant, and an address that code composed. Only the label of the text
    // itself can say that a person entered it.
    assert!(follow(&[&public], "did:ana", true));
    assert!(!follow(&[&public], "did:ana", false));
    assert!(!follow(&[&entered, &public], "did:ana", false));
    for constant in [false, true] {
        assert!(!follow(&[&private(&["did:ana"])], "did:ana", constant));
        assert!(!follow(&[], "did:ana", constant));
    }
}
