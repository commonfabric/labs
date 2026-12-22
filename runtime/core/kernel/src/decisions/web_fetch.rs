//! Pure decisions for the record a host-side web fetch keeps of a picture,
//! and for the evidence a stored copy of that picture receives.

use super::{ExternalIngest, IntegrityAtom};

/// A picture the host received for a run: the digest of its bytes and the
/// evidence the host minted on them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PictureRecord {
    pub run: String,
    pub value_digest: String,
    pub evidence: Vec<IntegrityAtom>,
}

/// The record of a picture asked for at `url` and answered from
/// `final_url`. Its callers pass only addresses that `valid_fetch_url`
/// accepts, for which the host is the one the WHATWG URL parser gives. A
/// `final_url` that is not an absolute HTTP or HTTPS address gives `None`,
/// where the pseudocode's address parser throws.
/// @spec 18-runtime-implementation-profiles.md §18.3.4 pictureRecord sha256:2fa9ca32e4936b61cb2dc0b8184e7792ab5db1aa73776d26ab39297b61bed3ef
pub fn picture_record(
    run: &str,
    url: &str,
    final_url: &str,
    received_at: &str,
    value_digest: &str,
    code_hash: Option<&str>,
) -> Option<PictureRecord> {
    let (host, tls) = address_host(final_url)?;
    Some(PictureRecord {
        run: run.into(),
        value_digest: value_digest.into(),
        evidence: vec![
            IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {
                url: url.into(),
                final_url: final_url.into(),
                received_at: received_at.into(),
                value_digest: value_digest.into(),
            }),
            IntegrityAtom::NetworkProvenance {
                host,
                tls,
                code_hash: code_hash.map(Into::into),
            },
        ],
    })
}

/// The evidence of every fetch recorded for `run` whose bytes have the digest
/// `value_digest`, for a picture stored with that digest. Records of other
/// runs are not consulted.
/// @spec 18-runtime-implementation-profiles.md §18.3.4 storedPictureEvidence sha256:4ff56fe647ad19d5d327f55eaa4e47c79d9e65664eb58a861ba8564e83b8a4a7
pub fn stored_picture_evidence(
    records: &[PictureRecord],
    run: &str,
    value_digest: &str,
) -> Vec<IntegrityAtom> {
    records
        .iter()
        .filter(|record| record.run == run && record.value_digest == value_digest)
        .flat_map(|record| record.evidence.iter().cloned())
        .collect()
}

// The host of an HTTP or HTTPS address as the WHATWG URL parser serializes
// it: lowercase, without user information, and without the scheme's default
// port. The second member says whether the scheme is HTTPS.
fn address_host(address: &str) -> Option<(String, bool)> {
    let (rest, tls, default_port) = if let Some(rest) = strip_prefix_ascii(address, "https://") {
        (rest, true, 443)
    } else if let Some(rest) = strip_prefix_ascii(address, "http://") {
        (rest, false, 80)
    } else {
        return None;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (name, port) = match authority.rfind(':') {
        Some(at) if !authority[at..].contains(']') => {
            (&authority[..at], Some(&authority[at + 1..]))
        }
        _ => (authority, None),
    };
    if name.is_empty() {
        return None;
    }
    let mut host = name.to_ascii_lowercase();
    if let Some(port) = port.filter(|port| !port.is_empty()) {
        let number: u32 = port.parse().ok().filter(|n| *n <= 65_535)?;
        if number != default_port {
            host.push(':');
            host.push_str(&number.to_string());
        }
    }
    Some((host, tls))
}

fn strip_prefix_ascii<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let head = value.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &value[prefix.len()..])
}
