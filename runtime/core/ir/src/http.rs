//! The names of HTTP response headers that a pattern can ask for.

/// The most response headers that one request can ask for.
pub const MAX_RESPONSE_HEADERS: usize = 32;

/// Says why a response header with this lowercase name cannot reach a pattern.
/// Cookies and the headers of HTTP authentication stay with the host, and so
/// does a header that a proxy renamed.
pub fn refused_response_header(name: &str) -> Option<&'static str> {
    let valid = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"!#$%&'*+-.^_`|~".contains(&byte)
    };
    if name.is_empty() || !name.bytes().all(valid) {
        return Some("This is not the name of a header.");
    }
    let private = ["cookie", "authenticat", "authoriz"]
        .iter()
        .any(|part| name.contains(part))
        || matches!(
            name,
            "concealed-auth-export" | "dpop" | "dpop-nonce" | "hobareg"
        );
    private.then_some("Cookies and authentication headers stay with the server.")
}

#[test]
fn a_header_with_a_credential_is_refused() {
    for name in ["link", "retry-after", "etag", "x-total-count", "x-author"] {
        assert_eq!(refused_response_header(name), None, "{name}");
    }
    for name in ["", "Link", "a b", "a:b", "a\n", "é"] {
        let reason = refused_response_header(name).unwrap();
        assert!(reason.contains("not the name"), "{name:?}");
    }
    for name in [
        "set-cookie",
        "cookie2",
        "x-original-set-cookie",
        "www-authenticate",
        "optional-www-authenticate",
        "authentication-info",
        "proxy-authorization",
        "x-authorization",
        "dpop-nonce",
    ] {
        let reason = refused_response_header(name).unwrap();
        assert!(reason.contains("stay with the server"), "{name:?}");
    }
}
