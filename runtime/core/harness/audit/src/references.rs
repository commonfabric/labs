//! Check the transformation from a model's submitted input to the raw
//! invocation, and the opposite boundary for identifiers in the result.

use crate::{Result, require};
use harness_records::*;
use serde_json::Value;
use std::collections::BTreeSet;

/// Reconstruct a provider invocation using only the positions the tool
/// declared. A token anywhere else is ordinary data.
pub(super) fn positions(
    descriptor: &ToolDescriptor,
    entries: &[HandleEntry],
    written: &Value,
    sent: &Value,
) -> Result<()> {
    let mut expected = written.clone();
    if descriptor.release(written).is_some() {
        expected.as_object_mut().unwrap().remove("cf_release");
    }
    for position in &descriptor.references {
        let Some(place) = expected.pointer_mut(&position.pointer) else {
            continue;
        };
        let values = match place {
            Value::Null => continue,
            Value::Array(items) => items.as_mut_slice(),
            value => std::slice::from_mut(value),
        };
        for value in values {
            let entry = entries
                .iter()
                .find(|e| {
                    Some(e.handle.as_str()) == value.as_str()
                        && position.kind.as_ref().is_none_or(|k| k == &e.referent.kind)
                })
                .ok_or("AGENT-36: unknown handle")?;
            *value = Value::String(entry.referent.identity.clone());
        }
    }
    require(&expected == sent, "AGENT-36: unexpected provider input")
}

/// A different leaf in a provider's input must be a resolved handle.
pub(super) fn resolved<'a>(
    entries: &'a [HandleEntry],
    written: &Value,
    sent: &Value,
    passed: &mut Vec<&'a HandleEntry>,
) -> Result<()> {
    if written == sent {
        return Ok(());
    }
    let invalid = "AGENT-36: input changed outside a handle";
    match (written, sent) {
        (Value::Object(a), Value::Object(b)) if a.len() == b.len() => {
            for (key, value) in a {
                resolved(entries, value, b.get(key).ok_or(invalid)?, passed)?;
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (x, y) in a.iter().zip(b) {
                resolved(entries, x, y, passed)?;
            }
        }
        (Value::String(token), Value::String(identity)) => {
            let held = entries
                .iter()
                .find(|entry| {
                    entry.handle.as_str() == token && &entry.referent.identity == identity
                })
                .ok_or(invalid)?;
            passed.push(held);
        }
        _ => return Err(invalid),
    }
    Ok(())
}

/// Address-shaped prose does not identify a referent. Only a known
/// identity, space or resource locator counts, and only as a whole.
fn contains(text: &str, id: &str) -> bool {
    !id.is_empty()
        && text.match_indices(id).any(|(start, _)| {
            let adjacent = |a: Option<char>, b: Option<char>| {
                a.is_some_and(char::is_alphanumeric) && b.is_some_and(char::is_alphanumeric)
            };
            !adjacent(text[..start].chars().next_back(), id.chars().next())
                && !adjacent(
                    id.chars().next_back(),
                    text[start + id.len()..].chars().next(),
                )
        })
}

fn exposed(value: &Value, id: &str) -> bool {
    match value {
        Value::String(text) => contains(text, id),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, v)| contains(key, id) || exposed(v, id)),
        Value::Array(items) => items.iter().any(|v| exposed(v, id)),
        _ => false,
    }
}

/// What the loop takes out of an outcome's view before a model sees it.
fn identifiers<'a>(
    returned: &'a ToolOutcome,
    passed: &'a [&'a HandleEntry],
    withheld: &'a BTreeSet<usize>,
) -> impl Iterator<Item = &'a String> {
    returned
        .referents
        .iter()
        .enumerate()
        .filter_map(|(i, r)| (!withheld.contains(&i)).then_some(r))
        .chain(passed.iter().map(|e| &e.referent))
        .flat_map(|r| std::iter::once(&r.identity).chain(&r.space))
        .chain(returned.resources.iter().map(|r| &r.locator))
}

pub(super) fn redacted(
    view: &ShownView,
    returned: &ToolOutcome,
    passed: &[&HandleEntry],
    withheld: &BTreeSet<usize>,
) -> Result<()> {
    for id in identifiers(returned, passed, withheld) {
        require(
            !contains(&view.text, id) && !view.fields.as_ref().is_some_and(|v| exposed(v, id)),
            "AGENT-32: private identifier in a model view",
        )?;
    }
    Ok(())
}

/// A view shown with no cut is the whole view the provider returned, and one
/// that states a cut starts as that view does. Two views cannot be compared
/// here: one whose text or fields hold an identifier the loop removed, and
/// one too large for its event, whose record keeps the text that was shown
/// in its place beside the provider's raw output.
pub(super) fn complete(
    view: &ShownView,
    returned: &ToolOutcome,
    entries: &[HandleEntry],
    passed: &[&HandleEntry],
    withheld: &BTreeSet<usize>,
) -> Result<()> {
    let clause = "AUD-20: undisclosed omission";
    let Some(whole) = &returned.view else {
        return Ok(());
    };
    let mut offered = whole.attachments.iter();
    require(
        view.attachments
            .iter()
            .all(|shown| offered.any(|attachment| attachment == shown)),
        clause,
    )?;
    let stored = returned.raw.is_some()
        && whole.fields.is_none()
        && matches!(whole.text.as_slice(), [Span::Text(text)] if text == &view.text);
    if stored {
        return Ok(());
    }
    let handle = |index: u32| {
        let referent = returned.referents.get(index as usize)?;
        let entry = entries
            .iter()
            .find(|e| e.referent.identity == referent.identity)?;
        Some(entry.handle.as_str())
    };
    let mut text = String::new();
    for span in &whole.text {
        text.push_str(match span {
            Span::Text(part) => part,
            Span::Referent(index) => handle(*index).ok_or(clause)?,
        });
    }
    let mut fields = whole.fields.clone();
    for position in &whole.field_referents {
        *fields
            .as_mut()
            .and_then(|fields| fields.pointer_mut(&position.pointer))
            .ok_or(clause)? = handle(position.referent).ok_or(clause)?.into();
    }
    if identifiers(returned, passed, withheld)
        .any(|id| contains(&text, id) || fields.as_ref().is_some_and(|v| exposed(v, id)))
    {
        return Ok(());
    }
    let omitted = whole.attachments.len() - view.attachments.len();
    text.push_str(&ATTACHMENT_DROPPED.repeat(omitted));
    require(
        match &view.cut {
            None => view.fields == fields && view.text == text,
            Some(cut) => {
                let starts = |whole: &str| {
                    whole
                        .get(..cut.shown_bytes as usize)
                        .is_some_and(|shown| view.text == format!("{shown}{}", cut.note()))
                };
                // A stored session can hold cuts that counted the fields
                // and showed only the text.
                let written = fields.as_ref().map_or(0, |fields| fields.to_string().len());
                let apart = cut.whole_bytes == (text.len() + written) as u64 && starts(&text);
                let whole = Cut::whole(text, fields.as_ref());
                apart || cut.whole_bytes == whole.len() as u64 && starts(&whole)
            }
        },
        clause,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identifiers_are_checked_in_field_names_and_nested_values() {
        let id = "of:order";
        assert!(exposed(&json!({"data":[{"of:order":1}]}), id));
        assert!(exposed(&json!({"data":["(of:order)"]}), id));
        assert!(!exposed(&json!({"data":["of:order44", "of:other"]}), id));
        assert!(contains("See /path/to/item/", "/path/to/item/"));
    }

    #[test]
    fn an_address_cannot_be_substituted_without_a_handle_entry() {
        let input = json!({"order":["h_0001"]});
        let sent = json!({"order":["of:order"]});
        assert!(resolved(&[], &input, &sent, &mut Vec::new()).is_err());
        assert!(resolved(&[], &input, &input, &mut Vec::new()).is_ok());
    }
}
