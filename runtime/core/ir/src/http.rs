//! The names of HTTP response headers that a pattern can ask for.

/// The most response headers that one request can ask for.
pub const MAX_RESPONSE_HEADERS: usize = 32;

/// Whether a response header with this lowercase name can reach a pattern.
/// Cookies and the headers of HTTP authentication stay with the host.
pub fn readable_response_header(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"!#$%&'*+-.^_`|~".contains(&byte)
        })
        && !matches!(
            name,
            "set-cookie"
                | "set-cookie2"
                | "cookie"
                | "authorization"
                | "proxy-authorization"
                | "www-authenticate"
                | "proxy-authenticate"
                | "authentication-info"
                | "proxy-authentication-info"
        )
}

#[test]
fn a_header_with_a_credential_is_not_readable() {
    for name in ["link", "retry-after", "etag", "x-total-count"] {
        assert!(readable_response_header(name), "{name}");
    }
    for name in [
        "",
        "Link",
        "a b",
        "a:b",
        "a\n",
        "é",
        "set-cookie",
        "www-authenticate",
        "proxy-authorization",
    ] {
        assert!(!readable_response_header(name), "{name:?}");
    }
}
