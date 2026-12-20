//! RULING-PENDING(LABEL-102) Admission of bytes observed at a host boundary.

use crate::{
    Atom, Confidentiality, ExternalIngest, IngestKind, IntegrityAtom, Label, PinnedSource,
};

/// Origin the trusted adapter observed, including both ends of a redirect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IngestOrigin {
    Channel {
        channel: String,
        audience: String,
        sender: String,
    },
    UrlFetch {
        url: String,
        final_url: String,
    },
    Pinned(PinnedSource),
    Tool {
        skill: String,
        endpoint: String,
        audience: String,
    },
}

/// Host measurements for one admission. The authenticated origin comes from
/// channel verification, a revision check or endpoint authentication.
/// A URL-only fetch requires no identity claim.
pub struct IngestStamp {
    pub authenticated_origin: Option<IngestOrigin>,
    /// UTC capture time in RFC 3339 format.
    pub received_at: String,
    pub value_digest: [u8; 32],
    pub confidentiality: Confidentiality,
}

pub(crate) fn digest(bytes: &[u8; 32]) -> String {
    format!("sha256:{}", hex::encode(bytes))
}

fn identifier(value: &str) -> bool {
    !value.is_empty() && !value.contains(|c: char| c.is_control() || c.is_whitespace())
}

/// Checks the URL syntax accepted for both ends of a fetch receipt.
pub fn valid_fetch_url(value: &str) -> bool {
    web_url(value, true)
}

fn web_url(value: &str, allow_loopback_v6: bool) -> bool {
    let Ok(uri) = value.parse::<http::Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host();
    matches!(uri.scheme_str(), Some("http" | "https"))
        && !value.contains(['#', '\\'])
        && !authority.as_str().contains('@')
        && (authority.as_str() == host || matches!(authority.port_u16(), Some(1..)))
        && ((allow_loopback_v6
            && uri.scheme_str() == Some("http")
            && host == "[::1]"
            && (authority.as_str() == host || authority.as_str().starts_with("[::1]:")))
            || host.parse::<std::net::Ipv4Addr>().is_ok()
            || (host.ends_with(|c: char| c.is_ascii_alphabetic())
                && host.len() <= 253
                && host.split('.').all(|part| {
                    (1..=63).contains(&part.len())
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })))
}

/// RULING-PENDING(LABEL-102) Preserves the adapter's confidentiality and
/// restricts a channel or tool receipt to its audience. The authenticated
/// sender is checked at admission. A receipt makes no authorship claim.
pub fn external_ingest_label(origin: &IngestOrigin, stamp: &IngestStamp) -> Option<Label> {
    if !stamp.received_at.ends_with('Z') || stamp.value_digest == [0; 32] {
        return None;
    }
    time::OffsetDateTime::parse(
        &stamp.received_at,
        &time::format_description::well_known::Rfc3339,
    )
    .ok()?;
    match &stamp.authenticated_origin {
        Some(verified) if verified == origin => {}
        None if matches!(origin, IngestOrigin::UrlFetch { .. }) => {}
        _ => return None,
    }
    let mut confidentiality = stamp.confidentiality.clone();
    let received_at = stamp.received_at.clone();
    let value_digest = digest(&stamp.value_digest);
    let receipt = match origin {
        IngestOrigin::Channel {
            channel,
            audience,
            sender,
        } if identifier(channel) && identifier(audience) && identifier(sender) => {
            confidentiality.push(vec![Atom::User(audience.clone())]);
            ExternalIngest::Channel {
                channel: channel.clone(),
                audience: audience.clone(),
                received_at,
                value_digest,
            }
        }
        IngestOrigin::UrlFetch { url, final_url }
            if valid_fetch_url(url) && valid_fetch_url(final_url) =>
        {
            ExternalIngest::UrlFetch {
                url: url.clone(),
                final_url: final_url.clone(),
                received_at,
                value_digest,
            }
        }
        IngestOrigin::Pinned(source)
            if web_url(&source.url, false)
                && matches!(source.commit_sha.len(), 40 | 64)
                && source.commit_sha.bytes().all(|b| b.is_ascii_hexdigit())
                && source.commit_sha.bytes().any(|b| b != b'0') =>
        {
            ExternalIngest::Fetch {
                kind: IngestKind::Fetch,
                pinned_source: source.clone(),
                received_at,
                value_digest,
            }
        }
        IngestOrigin::Tool {
            skill,
            endpoint,
            audience,
        } if identifier(skill) && web_url(endpoint, false) && identifier(audience) => {
            confidentiality.push(vec![Atom::User(audience.clone())]);
            ExternalIngest::Tool {
                skill: skill.clone(),
                endpoint: endpoint.clone(),
                audience: audience.clone(),
                received_at,
                value_digest,
            }
        }
        _ => return None,
    };
    Some(Label {
        confidentiality,
        integrity: vec![IntegrityAtom::ExternalIngest(receipt)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        IntegrityMatchEnv, IntegrityPattern, can_access, integrity_satisfies_floor, join_labels,
        make_principal,
    };

    fn stamp(origin: &IngestOrigin) -> IngestStamp {
        IngestStamp {
            authenticated_origin: Some(origin.clone()),
            received_at: "2026-12-14T16:03:10.123Z".into(),
            value_digest: [7; 32],
            confidentiality: vec![vec![Atom::Expires(100)]],
        }
    }

    fn channel() -> IngestOrigin {
        IngestOrigin::Channel {
            channel: "inbox".into(),
            audience: "ada".into(),
            sender: "bea".into(),
        }
    }

    fn tool() -> IngestOrigin {
        IngestOrigin::Tool {
            skill: "calendar".into(),
            endpoint: "https://tools.example/schedule".into(),
            audience: "ada".into(),
        }
    }

    fn pinned() -> IngestOrigin {
        IngestOrigin::Pinned(PinnedSource {
            url: "https://code.example/repo".into(),
            commit_sha: "ab".repeat(20),
        })
    }

    #[test]
    fn t_label_37_authenticates_the_origin_and_preserves_the_host_ceiling() {
        for origin in [channel(), tool(), pinned()] {
            let mut stamp = stamp(&origin);
            let label = external_ingest_label(&origin, &stamp).unwrap();
            let audience = [Atom::User("ada".into())];
            assert!(can_access(&make_principal(99, &audience), &label));
            assert!(!can_access(&make_principal(101, &audience), &label));
            assert_eq!(
                can_access(&make_principal(99, &[]), &label),
                origin == pinned()
            );
            let [IntegrityAtom::ExternalIngest(receipt)] = label.integrity.as_slice() else {
                panic!()
            };
            let (received, bytes) = match receipt {
                ExternalIngest::Channel {
                    channel: name,
                    audience,
                    received_at,
                    value_digest,
                } => {
                    assert_eq!(origin, channel());
                    assert_eq!(name, "inbox");
                    assert_eq!(audience, "ada");
                    (received_at, value_digest)
                }
                ExternalIngest::Tool {
                    skill,
                    endpoint,
                    audience,
                    received_at,
                    value_digest,
                } => {
                    assert_eq!(origin, tool());
                    assert_eq!(skill, "calendar");
                    assert_eq!(endpoint, "https://tools.example/schedule");
                    assert_eq!(audience, "ada");
                    (received_at, value_digest)
                }
                ExternalIngest::Fetch {
                    kind: IngestKind::Fetch,
                    pinned_source,
                    received_at,
                    value_digest,
                } => {
                    assert_eq!(IngestOrigin::Pinned(pinned_source.clone()), pinned());
                    (received_at, value_digest)
                }
                _ => panic!(),
            };
            assert_eq!(received, "2026-12-14T16:03:10.123Z");
            assert_eq!(bytes, &format!("sha256:{}", "07".repeat(32)));
            assert!(join_labels(&label, &label).integrity.is_empty());
            stamp.authenticated_origin = None;
            assert!(external_ingest_label(&origin, &stamp).is_none());
        }
        let mut forged = channel();
        if let IngestOrigin::Channel { sender, .. } = &mut forged {
            *sender = "mallory".into();
        }
        assert!(external_ingest_label(&forged, &stamp(&channel())).is_none());
    }

    #[test]
    fn t_label_37_a_redirect_records_both_urls_and_cannot_satisfy_a_pin() {
        let origin = IngestOrigin::UrlFetch {
            url: "http://example.org/start".into(),
            final_url: "https://example.org/end".into(),
        };
        let mut observed = stamp(&origin);
        observed.authenticated_origin = None;
        let label = external_ingest_label(&origin, &observed).unwrap();
        assert!(
            matches!(label.integrity.as_slice(), [IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {url, final_url, ..})]
            if url == "http://example.org/start" && final_url == "https://example.org/end")
        );
        let floor = [IntegrityPattern::ExternalIngest {
            channel: None,
            audience: None,
            kind: Some(IngestKind::Fetch),
            pinned_source: None,
            received_at: None,
            value_digest: None,
        }];
        let pin = external_ingest_label(&pinned(), &stamp(&pinned())).unwrap();
        let env = IntegrityMatchEnv {
            value_digest: Some(&digest(&observed.value_digest)),
            ..Default::default()
        };
        assert!(integrity_satisfies_floor(&pin.integrity, &floor, &env));
        assert!(!integrity_satisfies_floor(&label.integrity, &floor, &env));
        assert!(!integrity_satisfies_floor(
            &pin.integrity,
            &floor,
            &Default::default()
        ));
    }

    #[test]
    fn t_label_37_generic_receipts_require_the_current_bytes() {
        for origin in [
            tool(),
            IngestOrigin::UrlFetch {
                url: "https://a.org".into(),
                final_url: "https://a.org".into(),
            },
        ] {
            let stamp = stamp(&origin);
            let label = external_ingest_label(&origin, &stamp).unwrap();
            let floor = [IntegrityPattern::ExternalIngest {
                channel: None,
                audience: None,
                kind: None,
                pinned_source: None,
                received_at: Some(stamp.received_at),
                value_digest: Some(digest(&stamp.value_digest)),
            }];
            for bytes in [stamp.value_digest, [8; 32]] {
                let env = IntegrityMatchEnv {
                    value_digest: Some(&digest(&bytes)),
                    ..Default::default()
                };
                assert_eq!(
                    integrity_satisfies_floor(&label.integrity, &floor, &env),
                    bytes == stamp.value_digest
                );
            }
        }
    }

    #[test]
    fn a_loopback_fetch_preserves_the_ipv6_endpoint_in_its_receipt() {
        let url = "http://[::1]:8080/index";
        let origin = IngestOrigin::UrlFetch {
            url: url.into(),
            final_url: url.into(),
        };
        let mut observed = stamp(&origin);
        observed.authenticated_origin = None;
        let label = external_ingest_label(&origin, &observed).unwrap();
        assert!(matches!(&label.integrity[..],
            [IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {url: initial, final_url, ..})]
            if initial == url && final_url == url));
    }

    #[test]
    fn t_label_37_rejects_incomplete_or_malformed_admissions() {
        for url in [
            "",
            "file:///etc",
            "http://",
            "http://.example",
            "https://x:99999/",
            "https://a@b/",
            "https://a b",
        ] {
            let bad = IngestOrigin::UrlFetch {
                url: "http://a.example".into(),
                final_url: url.into(),
            };
            assert!(external_ingest_label(&bad, &stamp(&bad)).is_none(), "{url}");
        }
        for bad in [
            IngestOrigin::Channel {
                channel: " ".into(),
                audience: "ada".into(),
                sender: "bea".into(),
            },
            IngestOrigin::Tool {
                skill: "".into(),
                endpoint: "https://a.example".into(),
                audience: "ada".into(),
            },
            IngestOrigin::Pinned(PinnedSource {
                url: "https://a.example".into(),
                commit_sha: "main".into(),
            }),
        ] {
            assert!(external_ingest_label(&bad, &stamp(&bad)).is_none());
        }
        let mut bad = stamp(&channel());
        bad.received_at = "2026-02-30T16:03:10.123Z".into();
        assert!(external_ingest_label(&channel(), &bad).is_none());
        let mut bad = stamp(&channel());
        bad.value_digest = [0; 32];
        assert!(external_ingest_label(&channel(), &bad).is_none());
    }
}
