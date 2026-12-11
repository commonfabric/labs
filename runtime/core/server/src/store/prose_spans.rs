//! Source spans and bounded labels for numeric item references.

use std::{collections::BTreeMap, ops::Range};

use serde_json::{Value, json};

use crate::{Failure, Result};

pub(super) const MAX_NUMBER: i64 = (1 << 53) - 1;
const TITLE_LIMIT: usize = 160;
pub(super) const LINK_LIMIT: usize = 50;
const INLINE_LIMIT: usize = 100;

pub(super) struct Mention<'a> {
    pub(super) span: Range<usize>,
    pub(super) label: &'a str,
    pub(super) number: i64,
}

// The bracketed reference uses a canonical item number. Bare numbers and
// opaque reference keys remain ordinary body text.
pub(super) fn mentions(body: &str) -> Vec<Mention<'_>> {
    let mut result = Vec::new();
    let mut start = None;
    let mut cursor = 0;
    let mut escaped = false;
    let bytes = body.as_bytes();
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'\\' => escaped = !escaped,
            byte => {
                match byte {
                    b'[' if !escaped => start = Some(cursor),
                    b'\n' | b'\r' => start = None,
                    b']' => {
                        let opening = start.take();
                        if let Some(opening) = opening.filter(|_| !escaped)
                            && let Some(target) = body[cursor + 1..].strip_prefix("[#")
                        {
                            let digits = target
                                .as_bytes()
                                .iter()
                                .take(17)
                                .take_while(|b| b.is_ascii_digit())
                                .count();
                            let label = &body[opening + 1..cursor];
                            if !label.trim().is_empty()
                                && target.as_bytes().get(digits) == Some(&b']')
                                && !target.starts_with('0')
                                && let Ok(number) = target[..digits].parse::<i64>()
                                && (1..=MAX_NUMBER).contains(&number)
                            {
                                let end = cursor + 4 + digits;
                                result.push(Mention {
                                    span: opening..end,
                                    label,
                                    number,
                                });
                                cursor = end;
                                continue;
                            }
                        }
                    }
                    _ => {}
                }
                escaped = false;
            }
        }
        cursor += 1;
    }
    result
}

pub(super) fn excerpt(text: &str) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(TITLE_LIMIT) {
        Some((end, _)) => format!("{}…", &text[..end]).into(),
        None => text.into(),
    }
}
pub(super) fn render(
    item: &mut Value,
    archive: Option<&str>,
    body_field: &str,
    outgoing: BTreeMap<i64, Value>,
    incoming: BTreeMap<i64, Value>,
) -> Result<()> {
    let captured = archive.map_or(&Value::Null, |name| &item[name]);
    let more_mentions = excess(&outgoing, &captured["mentions"]);
    let more_backlinks = excess(&incoming, &captured["backlinks"]);
    let outgoing = outgoing
        .into_iter()
        .take(LINK_LIMIT)
        .collect::<BTreeMap<_, _>>();
    if captured.is_null() && !outgoing.is_empty() {
        let body = item[body_field]
            .as_str()
            .ok_or_else(|| Failure::internal("Invalid public item prose body"))?;
        let mut parts = Vec::new();
        let mut offset = 0;
        for mention in mentions(body)
            .into_iter()
            .filter(|span| outgoing.contains_key(&span.number))
            .take(INLINE_LIMIT)
        {
            if offset < mention.span.start {
                parts.push(
                    json!({"key":offset.to_string(),"text":&body[offset..mention.span.start]}),
                );
            }
            parts.push(json!({"key":mention.span.start.to_string(),"text":mention.label,"number":mention.number}));
            offset = mention.span.end;
        }
        if offset != 0 {
            if offset < body.len() {
                parts.push(json!({"key":offset.to_string(),"text":&body[offset..]}));
            }
            item["bodyParts"] = json!(parts);
        }
    }
    if let Some(archive) = archive.and_then(|name| item.get_mut(name)) {
        for field in ["mentions", "backlinks"] {
            if let Some(links) = archive.get_mut(field).and_then(Value::as_array_mut) {
                links.truncate(LINK_LIMIT);
                for link in links {
                    if let Some(title) = link["title"].as_str() {
                        link["title"] = json!(excerpt(title));
                    }
                }
            }
        }
    }
    item["mentions"] = json!(outgoing.into_values().collect::<Vec<_>>());
    item["backlinks"] = json!(incoming.into_values().take(LINK_LIMIT).collect::<Vec<_>>());
    if more_mentions {
        item["moreMentions"] = json!(true);
    }
    if more_backlinks {
        item["moreBacklinks"] = json!(true);
    }
    Ok(())
}

fn excess(resolved: &BTreeMap<i64, Value>, captured: &Value) -> bool {
    resolved.len() > LINK_LIMIT
        || captured
            .as_array()
            .is_some_and(|rows| rows.len() > LINK_LIMIT)
}
