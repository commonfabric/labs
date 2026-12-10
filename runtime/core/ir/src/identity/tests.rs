use super::*;
use serde_json::Value;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../../vectors/identity/v1.json")).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn matches_independent_canonical_cause_and_digest_vectors() {
    let key = std::array::from_fn(|i| i as u8);
    let fixtures = fixtures();
    assert_eq!(fixtures["secretHex"], hex(&key));
    let site = SiteId([0xa0; 32]);
    let a = Id([0x11; 32]);
    let b = Id([0x22; 32]);
    let partition = [0x61, 0xd800];
    let distinct = [
        IdentityKey::Boolean(true),
        IdentityKey::Integer(-3),
        IdentityKey::Identifier(b),
    ];
    let cases = [
        (
            "created",
            Cause::Created {
                ingress: 12,
                site,
                ordinal: 1,
            },
        ),
        (
            "created-next-ingress",
            Cause::Created {
                ingress: 13,
                site,
                ordinal: 1,
            },
        ),
        (
            "created-other-site",
            Cause::Created {
                ingress: 12,
                site: SiteId([0xa1; 32]),
                ordinal: 1,
            },
        ),
        (
            "created-next-ordinal",
            Cause::Created {
                ingress: 12,
                site,
                ordinal: 2,
            },
        ),
        (
            "state-space",
            Cause::State {
                owner: a,
                site,
                partition: Partition::Space,
            },
        ),
        (
            "state-user",
            Cause::State {
                owner: a,
                site,
                partition: Partition::User(&partition),
            },
        ),
        (
            "state-session",
            Cause::State {
                owner: a,
                site,
                partition: Partition::Session(&partition),
            },
        ),
        (
            "occurrence",
            Cause::Occurrence {
                collection: a,
                ingress: u64::MAX,
                ordinal: 0,
            },
        ),
        (
            "derived-input",
            Cause::Derived {
                site,
                from: Derivation::Input(a),
            },
        ),
        (
            "derived-join",
            Cause::Derived {
                site,
                from: Derivation::Join {
                    left: a,
                    right: Some(b),
                },
            },
        ),
        (
            "derived-join-unmatched",
            Cause::Derived {
                site,
                from: Derivation::Join {
                    left: a,
                    right: None,
                },
            },
        ),
        (
            "derived-absent",
            Cause::Derived {
                site,
                from: Derivation::Group(IdentityKey::Absent),
            },
        ),
        (
            "derived-group",
            Cause::Derived {
                site,
                from: Derivation::Group(IdentityKey::Number(f64::from_bits(0xfff8_0000_0000_0001))),
            },
        ),
        (
            "derived-distinct",
            Cause::Derived {
                site,
                from: Derivation::Distinct(IdentityKey::Tuple(&distinct)),
            },
        ),
        (
            "derived-sub-key",
            Cause::Derived {
                site,
                from: Derivation::SubKey {
                    input: a,
                    key: IdentityKey::String(&[0, 0xd83d, 0xde03, 0xdc00]),
                },
            },
        ),
    ];
    let expected = fixtures["cases"].as_array().unwrap();
    assert_eq!(cases.len(), expected.len());
    let mint = SpaceIdentity::new(&key);
    let mut distinct_ids = std::collections::BTreeSet::new();
    for ((name, cause), fixture) in cases.into_iter().zip(expected) {
        assert_eq!(fixture["name"], name);
        let mut message = Vec::new();
        encode(&cause, |bytes| message.extend_from_slice(bytes));
        assert_eq!(fixture["messageHex"], hex(&message), "{name} cause");
        let id = mint.mint(&cause);
        assert_eq!(fixture["id"], id.to_string(), "{name} digest");
        assert_eq!(fixture["id"].as_str().unwrap().parse(), Ok(id));
        assert!(distinct_ids.insert(id), "{name} overlaps a different cause");
    }
}

#[test]
fn repeats_an_event_cause_under_the_same_space_key() {
    let cause = Cause::Created {
        ingress: 91,
        site: SiteId([0x23; 32]),
        ordinal: 17,
    };
    let key = [0xd1; 32];
    let original = SpaceIdentity::new(&key).mint(&cause);
    assert_eq!(SpaceIdentity::new(&key).mint(&cause), original);
    assert_ne!(SpaceIdentity::new(&[0xd2; 32]).mint(&cause), original);
}

#[test]
fn groups_both_signed_zeros_under_the_same_cause() {
    let site = SiteId([0x42; 32]);
    let mint = SpaceIdentity::new(&[0x81; 32]);
    let group_number = |value| {
        mint.mint(&Cause::Derived {
            site,
            from: Derivation::Group(IdentityKey::Number(value)),
        })
    };
    assert_eq!(group_number(-0.0), group_number(0.0));
    assert_ne!(group_number(-0.0), group_number(1.0));
}

#[test]
fn accepts_only_the_new_exact_text_form() {
    let body = "0123456789abcdef".repeat(4);
    let id = format!("{TEXT_TAG}{body}");
    assert_eq!(id.parse::<Id>().unwrap().to_string(), id);
    for invalid in [
        body.clone(),
        format!("cid:{body}"),
        format!("of:{body}"),
        format!("urn:uuid:{body}"),
        format!("cfrow0:{body}"),
        format!("cfrow2:{body}"),
        format!("{TEXT_TAG}{}", body.to_ascii_uppercase()),
        format!("{TEXT_TAG}{body}0"),
        format!("{TEXT_TAG}{}", &body[1..]),
        format!(" {id}"),
        format!("{id}\n"),
        format!("{TEXT_TAG}ａ{}", &body[3..]),
    ] {
        assert_eq!(invalid.parse::<Id>(), Err(InvalidId), "{invalid}");
    }
    for invalid in [
        "fid1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "of:fid1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "computed:fid1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "zQmYwAPJzv5CZsnAzt8auVZRnGi2CzFfdfB9DA",
        "~injected-cell",
    ] {
        assert_eq!(invalid.parse::<Id>(), Err(InvalidId), "{invalid}");
    }
}
