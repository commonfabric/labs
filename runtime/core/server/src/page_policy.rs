//! The content security policy of the shell's page, and the document that
//! holds a guest frame inside it (CLIENT-74).

use axum::{
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

use crate::HostResult;

/// Where the shell finds the document that holds a guest.
pub(crate) const GUEST_FRAME: &str = "/.guest";

/// Returns the text of each inline script. A script whose tag this does not
/// recognize is left out, and the browser refuses to run it.
fn inline_scripts(html: &str) -> Vec<&str> {
    let mut scripts = Vec::new();
    let mut rest = html;
    while let Some((_, tag)) = rest.split_once("<script") {
        let Some((attributes, body)) = tag.split_once('>') else {
            break;
        };
        let Some((script, after)) = body.split_once("</script>") else {
            break;
        };
        if !attributes.contains("src=") {
            scripts.push(script);
        }
        rest = after;
    }
    scripts
}

/// Admits the build's own files and the scripts written in `html`. Components
/// carry their styles inline. The background of `cf-map` is the only thing that
/// the page loads from another server. A browser requests a picture as soon as
/// the page names it, so its address could carry data away. `blob:` is no script
/// source, because files people upload are shown from `blob:` locations. The
/// page hashes with WebAssembly, and `'wasm-unsafe-eval'` admits no JavaScript.
pub(crate) fn shell(html: &[u8]) -> HostResult<HeaderValue> {
    // A browser hashes a script after its parser has made every line end `\n`.
    let html = std::str::from_utf8(html)?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut scripts = String::from("'self' 'wasm-unsafe-eval'");
    for script in inline_scripts(&html) {
        scripts += &format!(" 'sha256-{}'", STANDARD.encode(Sha256::digest(script)));
    }
    Ok(format!(
        "default-src 'none'; \
         script-src {scripts}; \
         worker-src 'self'; \
         connect-src 'self'; \
         style-src 'unsafe-inline'; \
         img-src 'self' data: blob: https://tile.openstreetmap.org; \
         media-src 'self' data: blob:; \
         font-src 'self' data:; \
         frame-src 'self'; \
         object-src 'none'; \
         base-uri 'none'; \
         form-action 'none'"
    )
    .parse()?)
}

/// Serves the document that holds one guest. It states the guest's policy
/// itself. The `sandbox` directive, which a document cannot state, keeps the
/// origin opaque when a browser opens the document outside a sandboxed frame.
pub(crate) async fn guest_frame() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html;charset=utf-8"),
            (
                header::CONTENT_SECURITY_POLICY,
                "sandbox allow-scripts allow-pointer-lock",
            ),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        include_str!("guest-frame.html"),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admits_exactly_the_inline_scripts_of_the_page() {
        let html = "<script>one</script><script type=\"module\" src=\"/main.js\"></script>\
                    <p>text</p><script>\ntwo\n</script><script>unfinished";
        assert_eq!(inline_scripts(html), ["one", "\ntwo\n"]);
        let policy = shell(html.as_bytes()).unwrap();
        let policy = policy.to_str().unwrap();
        let hash = |s: &str| format!("'sha256-{}'", STANDARD.encode(Sha256::digest(s)));
        assert!(policy.contains(&format!(
            "script-src 'self' 'wasm-unsafe-eval' {} {};",
            hash("one"),
            hash("\ntwo\n")
        )));
        assert!(!policy.contains("'unsafe-eval'"));
        assert_eq!(policy.matches("'unsafe-inline'").count(), 1);
        for end in ["\r\n", "\r"] {
            assert_eq!(shell(html.replace('\n', end).as_bytes()).unwrap(), policy);
        }
        assert!(shell(&[0xff]).is_err());
    }

    #[test]
    fn admits_no_other_server_but_the_one_of_the_map() {
        let policy = shell(b"<script>one</script>").unwrap();
        let sources = policy.to_str().unwrap().split([' ', ';']);
        let others: Vec<_> = sources
            .filter(|source| source.contains('*') || source.contains("//"))
            .collect();
        assert_eq!(others, ["https://tile.openstreetmap.org"]);
    }
}
