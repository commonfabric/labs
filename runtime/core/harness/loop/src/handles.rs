//! Handles: minting one for a referent, resolving one at a reference
//! position, and putting one in place of a referent in a model view
//! (AGENT-32, AGENT-35 to AGENT-38).

use std::collections::HashMap;

use harness_records::{
    Handle, HandleEntry, HandleSource, HeldValue, ModelView, Referent, SessionId, Span,
};
use harness_store::{Store, StoreError, digest};

use crate::labels;
use serde_json::Value;

/// What takes the place of an identifier that names no referent of the
/// view, such as the locator of a resource (AGENT-32).
pub(crate) const REMOVED: &str = "[removed]";

/// A session's handle table as a run uses it: the store's durable entries,
/// and the entries this run has minted, which are durable with the run's
/// next sync.
pub(crate) struct Handles {
    store: Store,
    session: SessionId,
    salt: [u8; 32],
    minted: HashMap<String, HandleEntry>,
}

impl Handles {
    pub(crate) fn new(store: Store, session: SessionId, salt: [u8; 32]) -> Self {
        Self {
            store,
            session,
            salt,
            minted: HashMap::new(),
        }
    }

    /// The entry for `token`, where the session holds the handle. A token of
    /// another session, a token of no session, and text of any other form
    /// all return `None` (AGENT-36).
    pub(crate) fn find(&self, token: &str) -> Result<Option<HandleEntry>, StoreError> {
        if let Some(entry) = self.minted.get(token) {
            return Ok(Some(entry.clone()));
        }
        self.store.handle(&self.session, &Handle(token.into()))
    }

    /// The handle for a referent, minted where the session holds none for
    /// it. The token is derived from the session's salt and the referent's
    /// identity, so the same referent has the same handle in every turn and
    /// after a resume (AGENT-37).
    pub(crate) fn mint(
        &mut self,
        referent: Referent,
        source: HandleSource,
        held: Option<HeldValue>,
    ) -> Result<Handle, StoreError> {
        let mut bytes = self.salt.to_vec();
        bytes.extend_from_slice(referent.identity.as_bytes());
        let derived = digest(&bytes);
        // Two identities whose digests start alike take tokens of
        // different lengths.
        for length in (16..=64).step_by(8) {
            let token = format!("h_{}", &derived.as_str()[..length]);
            match self.find(&token)? {
                Some(mut entry) if entry.referent.identity == referent.identity => {
                    // The referent keeps its token, and its label is the
                    // join of every label it was returned with: a label
                    // never goes down. The entry is recorded before the
                    // outcome that returned it is.
                    let joined = match (&entry.referent.label, &referent.label) {
                        (Some(held), Some(new)) => Some(labels::join(held, new)),
                        (held, new) => held.clone().or_else(|| new.clone()),
                    };
                    if joined != entry.referent.label {
                        entry.referent.label = joined;
                        self.store.update_handle(&self.session, &entry)?;
                        self.minted.insert(token, entry.clone());
                    }
                    return Ok(entry.handle);
                }
                Some(_) => {}
                None => {
                    let entry = HandleEntry {
                        handle: Handle(token.clone()),
                        referent,
                        source,
                        held,
                    };
                    self.store
                        .record_handles(&self.session, std::slice::from_ref(&entry))?;
                    self.minted.insert(token.clone(), entry);
                    return Ok(Handle(token));
                }
            }
        }
        Err(StoreError::Failed(
            "no token is free for a referent's handle".into(),
        ))
    }
}

/// A model view with a handle at each referent.
#[derive(Debug, PartialEq)]
pub(crate) struct Substituted {
    pub(crate) text: String,
    pub(crate) fields: Option<Value>,
}

/// Puts the handle `handles[i]` in place of each mention of `referents[i]`
/// in `view`, and removes each of `removed` and each referent's identity and
/// space wherever else the view holds one. `echoed` are the identities the
/// loop put into the call's input in place of a handle, each with what is
/// written in its place: a provider that repeats its input shows the model
/// none of them. Other text that has the form of an address is text
/// (AGENT-32). The error says which part of the view names a referent the
/// outcome does not list.
pub(crate) fn substitute(
    view: &ModelView,
    referents: &[Referent],
    handles: &[Handle],
    removed: &[&str],
    echoed: &[(&str, &str)],
) -> Result<Substituted, String> {
    let mut text = String::new();
    for span in &view.text {
        match span {
            Span::Text(part) => text.push_str(part),
            Span::Referent(index) => text.push_str(
                handles
                    .get(*index as usize)
                    .ok_or_else(|| format!("a span names the referent {index}"))?
                    .as_str(),
            ),
        }
    }
    let mut fields = view.fields.clone();
    for position in &view.field_referents {
        let handle = handles
            .get(position.referent as usize)
            .ok_or_else(|| format!("a field names the referent {}", position.referent))?;
        let place = fields
            .as_mut()
            .and_then(|fields| fields.pointer_mut(&position.pointer))
            .ok_or_else(|| format!("no field is at `{}`", position.pointer))?;
        *place = Value::String(handle.as_str().into());
    }

    // The longest identifier is replaced first, so that one that is part of
    // another is not replaced inside it.
    let mut replacements: Vec<(&str, &str)> = Vec::new();
    for (referent, handle) in referents.iter().zip(handles) {
        replacements.push((&referent.identity, handle.as_str()));
        if let Some(space) = &referent.space {
            replacements.push((space, REMOVED));
        }
    }
    replacements.extend(removed.iter().map(|locator| (*locator, REMOVED)));
    replacements.extend(echoed.iter().copied());
    replacements.retain(|(identifier, _)| !identifier.is_empty());
    replacements.sort_by_key(|(identifier, _)| std::cmp::Reverse(identifier.len()));
    replacements.dedup_by_key(|(identifier, _)| *identifier);
    let scrub = |text: &mut String| {
        for (identifier, replacement) in &replacements {
            if text.contains(identifier) {
                *text = text.replace(identifier, replacement);
            }
        }
    };
    scrub(&mut text);
    if let Some(fields) = &mut fields {
        scrub_value(fields, &scrub);
    }
    Ok(Substituted { text, fields })
}

fn scrub_value(value: &mut Value, scrub: &impl Fn(&mut String)) {
    match value {
        Value::String(text) => scrub(text),
        Value::Array(items) => items.iter_mut().for_each(|item| scrub_value(item, scrub)),
        Value::Object(members) => {
            let scrubbed = std::mem::take(members)
                .into_iter()
                .map(|(mut name, mut member)| {
                    scrub(&mut name);
                    scrub_value(&mut member, scrub);
                    (name, member)
                })
                .collect();
            *members = scrubbed;
        }
        _ => {}
    }
}

/// A reference position of an input, found.
pub(crate) struct Position<'a> {
    /// The JSON Pointer of the one value.
    pub(crate) pointer: String,
    /// The value there.
    pub(crate) value: &'a mut Value,
}

/// The values of `input` at the reference position `pointer`: the value
/// there, or each element where the position holds a list. Nothing where
/// the input has no such member.
pub(crate) fn positions<'a>(input: &'a mut Value, pointer: &str) -> Vec<Position<'a>> {
    match input.pointer_mut(pointer) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter_mut()
            .enumerate()
            .map(|(index, value)| Position {
                pointer: format!("{pointer}/{index}"),
                value,
            })
            .collect(),
        Some(value) => vec![Position {
            pointer: pointer.into(),
            value,
        }],
    }
}

#[cfg(test)]
mod tests {
    use harness_records::FieldReferent;
    use serde_json::json;

    use super::*;

    fn referent(identity: &str, space: Option<&str>) -> Referent {
        Referent {
            identity: identity.into(),
            kind: "row".into(),
            space: space.map(Into::into),
            label: None,
            shape: "a row".into(),
        }
    }

    #[test]
    fn agent_32_a_view_holds_a_handle_at_each_referent_and_no_identifier() {
        let view = ModelView {
            text: vec![
                Span::Text("Found ".into()),
                Span::Referent(0),
                Span::Text(" at of:abc123 in did:key:space, kept at /work/out.bin".into()),
            ],
            fields: Some(json!({
                "row": "placeholder",
                "note": "see of:abc123",
                "of:abc123": ["did:key:space"],
            })),
            field_referents: vec![FieldReferent {
                pointer: "/row".into(),
                referent: 0,
            }],
            attachments: Vec::new(),
        };

        let substituted = substitute(
            &view,
            &[referent("of:abc123", Some("did:key:space"))],
            &[Handle("h_1".into())],
            &["/work/out.bin"],
            &[],
        )
        .unwrap();

        assert_eq!(
            substituted.text,
            "Found h_1 at h_1 in [removed], kept at [removed]"
        );
        assert_eq!(
            substituted.fields,
            Some(json!({ "row": "h_1", "note": "see h_1", "h_1": ["[removed]"] }))
        );
    }

    #[test]
    fn a_view_that_names_a_referent_the_outcome_does_not_list_is_an_error() {
        let view = ModelView {
            text: vec![Span::Referent(1)],
            fields: None,
            field_referents: Vec::new(),
            attachments: Vec::new(),
        };

        let failed = substitute(
            &view,
            &[referent("a", None)],
            &[Handle("h_1".into())],
            &[],
            &[],
        );

        assert_eq!(failed, Err("a span names the referent 1".into()));
    }

    #[test]
    fn a_reference_position_is_one_value_or_each_element_of_a_list() {
        let mut input = json!({ "one": "h_1", "many": ["h_2", "h_3"], "none": null });

        let pointers = |input: &mut Value, pointer: &str| -> Vec<String> {
            positions(input, pointer)
                .into_iter()
                .map(|position| position.pointer)
                .collect()
        };

        assert_eq!(pointers(&mut input, "/one"), ["/one"]);
        assert_eq!(pointers(&mut input, "/many"), ["/many/0", "/many/1"]);
        assert_eq!(pointers(&mut input, "/none"), Vec::<String>::new());
        assert_eq!(pointers(&mut input, "/absent"), Vec::<String>::new());
    }
}
