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
    let space = SpaceIdentity::new(&key);
    let site = SiteId([0xa0; 32]);
    let a = Id([0x11; 32]);
    let b = Id([0x22; 32]);
    let partition = [0x61, 0xd800];
    let distinct = [
        IdentityKey::Boolean(true),
        IdentityKey::Integer(-3),
        IdentityKey::Identifier(b),
    ];
    let instance = Cause::Created {
        ingress: 12,
        site: SiteId([0xb0; 32]),
        ordinal: 1,
    };
    let per_row = Cause::State {
        owner: mint(&space, &instance),
        site: SiteId([0xb1; 32]),
        partition: Partition::User(&partition),
    };
    let nested = Cause::State {
        owner: mint(&space, &per_row),
        site: SiteId([0xb2; 32]),
        partition: Partition::Space,
    };
    let inner = [
        IdentityKey::Principal(&[0x61]),
        IdentityKey::Bytes(&[0, 255]),
        IdentityKey::Time(17),
    ];
    let outer = [
        IdentityKey::Decimal {
            coefficient: -12300,
            scale: 4,
        },
        IdentityKey::Tuple(&inner),
        IdentityKey::Date(-5),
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
            "derived-absent-other-site",
            Cause::Derived {
                site: SiteId([0xa1; 32]),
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
        ("instance-at-application-site", instance),
        ("per-row-state-of-instance", per_row),
        ("nested-state", nested),
        (
            "derived-nested-tuple",
            Cause::Derived {
                site,
                from: Derivation::Group(IdentityKey::Tuple(&outer)),
            },
        ),
    ];
    let expected = fixtures["cases"].as_array().unwrap();
    assert_eq!(cases.len(), expected.len());
    let mut distinct_ids = std::collections::BTreeSet::new();
    for ((name, cause), fixture) in cases.into_iter().zip(expected) {
        assert_eq!(fixture["name"], name);
        let mut message = DOMAIN.to_vec();
        encode(&cause, |bytes| message.extend_from_slice(bytes));
        assert_eq!(fixture["messageHex"], hex(&message), "{name} cause");
        let id = mint(&space, &cause);
        assert_eq!(fixture["id"], id.to_string(), "{name} digest");
        assert_eq!(fixture["id"].as_str().unwrap().parse(), Ok(id));
        assert_ne!(mint(&SpaceIdentity::new(&[0xff; 32]), &cause), id);
        assert!(distinct_ids.insert(id), "{name} overlaps a different cause");
    }
}

// DATA-17, DATA-20. The time that starts the identifier is also hashed.
#[test]
fn matches_independent_vectors_of_what_an_event_creates() {
    let fixtures: Value =
        serde_json::from_str(include_str!("../../vectors/identity/event.json")).unwrap();
    let space = SpaceIdentity::new(&std::array::from_fn(|i| i as u8));
    let created = |ingress, ordinal| Cause::Created {
        ingress,
        site: SiteId([0xa0; 32]),
        ordinal,
    };
    let occurrence = Cause::Occurrence {
        collection: Id([0x11; 32]),
        ingress: 12,
        ordinal: 1,
    };
    let causes = [
        created(12, 1),
        created(12, 2),
        created(13, 1),
        created(12, 1),
        created(12, 1),
        occurrence,
    ];
    let expected = fixtures["cases"].as_array().unwrap();
    assert_eq!(causes.len(), expected.len());
    let mut ids = std::collections::BTreeSet::new();
    for (cause, fixture) in causes.iter().zip(expected) {
        let seconds = fixture["seconds"].as_i64().unwrap();
        let time = seconds.clamp(0, (1 << 40) - 1).to_be_bytes();
        let mut message = [EVENT_DOMAIN, &time[3..]].concat();
        encode(cause, |bytes| message.extend_from_slice(bytes));
        assert_eq!(fixture["messageHex"], hex(&message), "{}", fixture["name"]);
        let id = mint_in_event(&space, seconds, cause);
        assert_eq!(fixture["id"], id.to_string(), "{}", fixture["name"]);
        assert_eq!(fixture["id"].as_str().unwrap().parse(), Ok(id));
        assert_ne!(id, mint(&space, cause));
        assert!(ids.insert(id));
    }
    let id = |seconds, ordinal| mint_in_event(&space, seconds, &created(12, ordinal));
    assert!((0..64).all(|n| id(1_790_000_000, n) < id(1_790_000_001, 64 - n)));
}

#[test]
fn repeats_an_event_cause_under_the_same_space_key() {
    let cause = Cause::Created {
        ingress: 91,
        site: SiteId([0x23; 32]),
        ordinal: 17,
    };
    let key = [0xd1; 32];
    let original = mint(&SpaceIdentity::new(&key), &cause);
    assert_eq!(mint(&SpaceIdentity::new(&key), &cause), original);
    assert_ne!(mint(&SpaceIdentity::new(&[0xd2; 32]), &cause), original);
}

#[test]
fn groups_both_signed_zeros_under_the_same_cause() {
    let site = SiteId([0x42; 32]);
    let space = SpaceIdentity::new(&[0x81; 32]);
    let group_number = |value| {
        mint(
            &space,
            &Cause::Derived {
                site,
                from: Derivation::Group(IdentityKey::Number(value)),
            },
        )
    };
    assert_eq!(group_number(-0.0), group_number(0.0));
    assert_ne!(group_number(-0.0), group_number(1.0));
}

#[test]
fn groups_absent_fields_under_the_same_cause() {
    let site = SiteId([0x42; 32]);
    let space = SpaceIdentity::new(&[0x81; 32]);
    let group = |key| {
        mint(
            &space,
            &Cause::Derived {
                site,
                from: Derivation::Group(key),
            },
        )
    };
    assert_eq!(group(IdentityKey::Absent), group(IdentityKey::Absent));
    assert_ne!(
        group(IdentityKey::Absent),
        group(IdentityKey::Boolean(false))
    );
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
        "did:key:z6MkrJCKCmo7BsWL5mGSgbwr1htG7ZLXG6v7qL8NK9BNeMjy",
        "did:web:example.test",
        "computed:fid1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "zQmYwAPJzv5CZsnAzt8auVZRnGi2CzFfdfB9DA",
        "~injected-cell",
    ] {
        assert_eq!(invalid.parse::<Id>(), Err(InvalidId), "{invalid}");
    }
}

#[test]
fn the_bytes_of_a_key_begin_with_those_of_no_other_key() {
    let (a, ab) = ([97], [97, 98]);
    let bytes = [97, 98];
    let one = [IdentityKey::String(&a)];
    let two = [IdentityKey::String(&a), IdentityKey::Boolean(true)];
    let nested = [IdentityKey::Tuple(&one)];
    let keys = [
        IdentityKey::Absent,
        IdentityKey::Boolean(false),
        IdentityKey::Boolean(true),
        IdentityKey::Integer(1),
        IdentityKey::Number(1.),
        IdentityKey::Time(1),
        IdentityKey::Date(1),
        IdentityKey::Decimal {
            coefficient: 1,
            scale: 0,
        },
        IdentityKey::String(&[]),
        IdentityKey::String(&a),
        IdentityKey::String(&ab),
        IdentityKey::Principal(&a),
        IdentityKey::Bytes(&[]),
        IdentityKey::Bytes(&bytes),
        IdentityKey::Tuple(&[]),
        IdentityKey::Tuple(&one),
        IdentityKey::Tuple(&two),
        IdentityKey::Tuple(&nested),
    ];
    for (i, left) in keys.iter().map(key_bytes).enumerate() {
        for (j, right) in keys.iter().map(key_bytes).enumerate() {
            assert_eq!(left.starts_with(&right), i == j, "{i} and {j}");
        }
    }
    assert_eq!(
        key_bytes(&IdentityKey::Number(0.)),
        key_bytes(&IdentityKey::Number(-0.))
    );
}

/// Another value would give every person a new, empty Home.
#[test]
fn a_home_is_found_by_the_principal_alone() {
    assert_eq!(
        hex(&home_space("did:key:alice")),
        "4e353d1b98e1bec7797ea4b9d0201390b6f5712bacbb5bd7e44689b32e5dbd3d"
    );
}

#[test]
fn a_repeated_input_of_a_union_differs_by_union_branch_and_input() {
    let space = SpaceIdentity::new(&[7; 32]);
    let row = Id([0x11; 32]);
    let id = union_duplicate(&space, 1, row, 1);
    assert_eq!(id, union_duplicate(&space, 1, row, 1));
    for other in [
        row,
        union_duplicate(&space, 2, row, 1),
        union_duplicate(&space, 1, row, 2),
        union_duplicate(&space, 1, Id([0x22; 32]), 1),
        union_duplicate(&SpaceIdentity::new(&[8; 32]), 1, row, 1),
    ] {
        assert_ne!(id, other);
    }
}

#[test]
fn an_upload_code_holds_for_one_record_in_one_space() {
    let space = SpaceIdentity::new(&[7; 32]);
    let code = space.upload_code(b"record").finalize().into_bytes();
    let accepts = |space: &SpaceIdentity, record: &[u8]| {
        space.upload_code(record).verify_slice(&code).is_ok()
    };
    assert!(accepts(&space, b"record"));
    assert!(!accepts(&space, b"other"));
    assert!(!accepts(&SpaceIdentity::new(&[8; 32]), b"record"));
}

#[test]
fn a_decimal_zero_has_one_encoding() {
    let zero = |scale| {
        key_bytes(&IdentityKey::Decimal {
            coefficient: 0,
            scale,
        })
    };
    assert_eq!(zero(0), zero(4));
}
