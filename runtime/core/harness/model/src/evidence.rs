//! What a service's own search returned as evidence: its calls and the
//! sources the response cites.
//!
//! The evidence is for a person who reads the record. It is kept apart from
//! the continuation, which holds what the service needs back, and no
//! request carries it. Its size is bounded: an item that does not fit is
//! left out whole, so no address is cut, and the evidence says how many
//! items were left out.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

/// The longest address of a source that is kept.
const URL_BOUND: usize = 4096;

/// The longest title of a source that is kept, in characters. A longer one
/// is cut.
const TITLE_BOUND: usize = 300;

/// The most sources that are kept.
const SOURCES_BOUND: usize = 256;

/// The most bytes of sources, and of search calls, as JSON.
const BYTES_BOUND: usize = 128 * 1024;

/// The host of a public web address, with its port. `None` is any other
/// address: one of another scheme, one that names a user or a password, or
/// one with a blank or a control character in it.
fn host(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let web = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    let host = rest.split(['/', '\\', '?', '#']).next()?;
    let plain = !url
        .chars()
        .any(|character| character.is_control() || character.is_whitespace());
    (web && plain && !host.is_empty() && !host.contains('@')).then_some(host)
}

/// Gathers the evidence of one response.
#[derive(Debug, Default)]
pub(crate) struct Evidence {
    calls: Vec<Value>,
    call_bytes: usize,
    calls_omitted: u64,
    sources: Vec<Value>,
    source_bytes: usize,
    sources_omitted: u64,
    seen: BTreeSet<String>,
}

impl Evidence {
    /// Keeps a call of the service's search, as the service reported it.
    pub(crate) fn call(&mut self, item: &Value) {
        let size = item.to_string().len();
        if self.call_bytes + size > BYTES_BOUND {
            self.calls_omitted += 1;
            return;
        }
        self.call_bytes += size;
        self.calls.push(item.clone());
    }

    /// Keeps the source an annotation cites, once for each address. An
    /// annotation that cites no public web address is none of the evidence.
    pub(crate) fn annotation(&mut self, annotation: &Value) {
        if annotation.get("type").and_then(Value::as_str) != Some("url_citation") {
            return;
        }
        // Chat completions holds the citation in a member of its own.
        let citation = annotation.get("url_citation").unwrap_or(annotation);
        let text = |name: &str| citation.get(name).and_then(Value::as_str);
        let Some(url) = text("url") else {
            return;
        };
        let Some(host) = host(url) else {
            return;
        };
        if !self.seen.insert(url.to_owned()) {
            return;
        }
        if url.len() > URL_BOUND {
            self.sources_omitted += 1;
            return;
        }
        let title: String = text("title")
            .filter(|title| !title.is_empty())
            .unwrap_or(host)
            .chars()
            .take(TITLE_BOUND)
            .collect();
        let source = json!({ "url": url, "title": title });
        let size = source.to_string().len();
        if self.sources.len() == SOURCES_BOUND || self.source_bytes + size > BYTES_BOUND {
            self.sources_omitted += 1;
            return;
        }
        self.source_bytes += size;
        self.sources.push(source);
    }

    /// Keeps the sources of a list of annotations.
    pub(crate) fn annotations(&mut self, annotations: Option<&Value>) {
        for annotation in annotations.and_then(Value::as_array).into_iter().flatten() {
            self.annotation(annotation);
        }
    }

    /// The evidence, where the response holds any.
    pub(crate) fn finish(self) -> Option<Value> {
        let omitted = self.calls_omitted + self.sources_omitted;
        if self.calls.is_empty() && self.sources.is_empty() && omitted == 0 {
            return None;
        }
        let mut evidence = Map::new();
        evidence.insert("search_calls".into(), self.calls.into());
        evidence.insert("sources".into(), self.sources.into());
        if omitted > 0 {
            evidence.insert(
                "omitted".into(),
                json!({
                    "search_calls": self.calls_omitted,
                    "sources": self.sources_omitted,
                }),
            );
        }
        Some(Value::Object(evidence))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cited(url: &str, title: Option<&str>) -> Value {
        json!({ "type": "url_citation", "url": url, "title": title })
    }

    #[test]
    fn a_source_is_kept_once_with_its_title_or_its_host() {
        let mut evidence = Evidence::default();
        evidence.annotation(&cited("https://example.test/a", Some("First")));
        evidence.annotation(&cited("https://example.test/a", Some("Again")));
        evidence.annotation(&cited("http://other.test:8080/b?c#d", None));
        evidence.annotation(&json!({ "type": "url_citation",
            "url_citation": { "url": "https://chat.test/", "title": "Chat" } }));
        assert_eq!(
            evidence.finish(),
            Some(json!({ "search_calls": [], "sources": [
                { "url": "https://example.test/a", "title": "First" },
                { "url": "http://other.test:8080/b?c#d", "title": "other.test:8080" },
                { "url": "https://chat.test/", "title": "Chat" },
            ] }))
        );
    }

    #[test]
    fn an_annotation_that_cites_no_public_web_address_is_left_out() {
        let mut evidence = Evidence::default();
        for url in [
            "javascript:alert(1)",
            "file:///etc/hosts",
            "https://user:secret@example.test/",
            "https://example.test/a b",
            "https://example.test/\nb",
            "https:///path",
            "example.test",
        ] {
            evidence.annotation(&cited(url, Some("A title")));
        }
        evidence.annotation(&json!({ "type": "file_citation", "url": "https://example.test/" }));
        assert_eq!(evidence.finish(), None);
    }

    #[test]
    fn evidence_over_its_bound_is_left_out_whole_and_counted() {
        let mut evidence = Evidence::default();
        for number in 0..SOURCES_BOUND + 3 {
            evidence.annotation(&cited(&format!("https://example.test/{number}"), None));
        }
        evidence.call(&json!({ "type": "web_search_call", "id": "ws_1" }));
        evidence.call(&json!({ "type": "web_search_call", "result": "a".repeat(BYTES_BOUND) }));
        let evidence = evidence.finish().unwrap();
        assert_eq!(evidence["sources"].as_array().unwrap().len(), SOURCES_BOUND);
        assert_eq!(evidence["search_calls"].as_array().unwrap().len(), 1);
        assert_eq!(
            evidence["omitted"],
            json!({ "search_calls": 1, "sources": 3 })
        );

        // An address over its bound is left out and counted, once.
        let mut evidence = Evidence::default();
        let long = format!("https://example.test/{}", "a".repeat(URL_BOUND));
        evidence.annotation(&cited(&long, None));
        evidence.annotation(&cited(&long, None));
        assert_eq!(
            evidence.finish(),
            Some(json!({ "search_calls": [], "sources": [],
                "omitted": { "search_calls": 0, "sources": 1 } }))
        );

        let mut evidence = Evidence::default();
        for number in 0..100 {
            let url = format!("https://example.test/{number}/{}", "a".repeat(4000));
            evidence.annotation(&cited(&url, Some(&"t".repeat(1000))));
        }
        let evidence = evidence.finish().unwrap();
        assert!(evidence.to_string().len() < BYTES_BOUND + 1024);
        let sources = evidence["sources"].as_array().unwrap();
        assert!(sources.iter().all(|source| {
            source["url"].as_str().unwrap().ends_with("aaaa")
                && source["title"].as_str().unwrap().len() == TITLE_BOUND
        }));
        assert_eq!(
            evidence["omitted"]["sources"].as_u64().unwrap() + sources.len() as u64,
            100
        );
    }
}
