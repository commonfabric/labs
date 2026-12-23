//! What a passage keeps of the read it was selected from (agent browsing,
//! "Passage references"; BD24, BD34): the browsing provider mints a passage
//! and the audit's replay checks it by the same rules.

use serde_json::Value;

/// Whether `read`, the raw record of a browsing read, showed the page's
/// own text: a snapshot, or a `get` of its text or title. An address or a
/// script's result is none.
#[must_use]
pub fn shows_page(read: &Value) -> bool {
    match read["action"].as_str() {
        Some("snapshot") => true,
        Some("get") => matches!(read["get"].as_str(), Some("text" | "title")),
        _ => false,
    }
}

/// The address a passage keeps of the page at `url`: without its fragment,
/// which never reached the network, or a user name or password, which a
/// display must not show. None where the host reported the page's origin
/// alone, as for a document opened from a handle's value, or the address
/// does not parse, since what it holds cannot then be told apart.
#[must_use]
pub fn passage_address(url: &str) -> Option<String> {
    let uri = fluent_uri::Uri::parse(url).ok()?;
    let authority = uri.authority()?;
    let path = uri.path().as_str();
    let query = uri.query().map(|q| format!("?{}", q.as_str()));
    if path.is_empty() && query.is_none() {
        return None;
    }
    let port = authority.port().map(|p| format!(":{}", p.as_str()));
    Some(format!(
        "{}://{}{}{path}{}",
        uri.scheme().as_str(),
        authority.host(),
        port.unwrap_or_default(),
        query.unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passage_comes_from_a_snapshot_or_the_pages_text_or_title() {
        use serde_json::json;
        assert!(shows_page(&json!({"action": "snapshot"})));
        assert!(shows_page(&json!({"action": "get", "get": "text"})));
        assert!(shows_page(&json!({"action": "get", "get": "title"})));
        assert!(!shows_page(&json!({"action": "get", "get": "url"})));
        assert!(!shows_page(&json!({"action": "get"})));
        assert!(!shows_page(&json!({"action": "evaluate"})));
    }

    #[test]
    fn an_address_keeps_no_fragment_or_user_and_an_origin_alone_is_none() {
        assert_eq!(
            passage_address("https://ada:pw@shop.example:8443/a?b=1#c").as_deref(),
            Some("https://shop.example:8443/a?b=1")
        );
        assert_eq!(
            passage_address("https://shop.example/").as_deref(),
            Some("https://shop.example/")
        );
        assert_eq!(passage_address("https://www.shop.example"), None);
        assert_eq!(passage_address("https://www.shop.example#top"), None);
        assert_eq!(passage_address("not an address"), None);
    }
}
