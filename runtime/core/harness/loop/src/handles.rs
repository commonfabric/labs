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
                        // A request or parent supplies no outcome from which
                        // replay could recover the initial label.
                        if matches!(source, HandleSource::Outcome(_))
                            && !matches!(entry.source, HandleSource::Outcome(_))
                            && entry.initial.is_none()
                        {
                            entry.initial = Some(harness_records::HandleInput {
                                label: entry.referent.label.take(),
                            });
                        }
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
                        initial: None,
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

impl crate::Harness {
    /// Mint only inputs recorded at session admission. Restarting the same
    /// request recovers the same handles from the session store.
    pub fn request_handle(
        &self,
        session: &SessionId,
        name: &str,
        referent: Referent,
    ) -> Result<Handle, StoreError> {
        let store = &self.shared.setup.store;
        let invalid = || StoreError::Failed("Unbound request input".into());
        let stored = store.session(session)?.ok_or_else(invalid)?;
        let inputs = stored
            .snapshot
            .caller
            .as_ref()
            .and_then(|r| {
                serde_json::from_str::<HashMap<String, harness_records::Digest>>(r.text()).ok()
            })
            .ok_or_else(invalid)?;
        if !stored
            .snapshot
            .idempotency_key
            .as_ref()
            .is_some_and(|k| k.as_str().starts_with("cf-request:"))
            || inputs.get(name) != Some(&referent.request_digest())
        {
            return Err(invalid());
        }
        Handles::new(store.clone(), session.clone(), stored.salt).mint(
            referent,
            HandleSource::Request(name.into()),
            None,
        )
    }
}

/// A model view with a handle at each referent.
#[derive(Debug, PartialEq)]
pub(crate) struct Substituted {
    pub(crate) text: String,
    pub(crate) fields: Option<Value>,
}

/// Puts the handle `handles[i]` in place of each mention of `referents[i]`
/// in `view`, and removes each of `removed` and each visible referent's
/// identity and space wherever else the view holds one. A withheld
/// referent keeps its index but has no handle. Matching its identity
/// against visible text would disclose the match. `echoed` are the identities the
/// loop put into the call's input in place of a handle, each with what is
/// written in its place: a provider that repeats its input shows the model
/// none of them. Other text that has the form of an address is text
/// (AGENT-32). The error says which part of the view names a referent the
/// outcome does not list.
pub(crate) fn substitute(
    view: &ModelView,
    referents: &[Referent],
    handles: &[Option<&str>],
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
                    .copied()
                    .flatten()
                    .ok_or_else(|| format!("a span names the referent {index}"))?,
            ),
        }
    }
    let mut fields = view.fields.clone();
    for position in &view.field_referents {
        let handle = handles
            .get(position.referent as usize)
            .copied()
            .flatten()
            .ok_or_else(|| format!("a field names the referent {}", position.referent))?;
        let place = fields
            .as_mut()
            .and_then(|fields| fields.pointer_mut(&position.pointer))
            .ok_or_else(|| format!("no field is at `{}`", position.pointer))?;
        *place = Value::String(handle.into());
    }

    // The longest identifier is replaced first, so that one that is part of
    // another is not replaced inside it.
    let mut replacements: Vec<(&str, &str)> = Vec::new();
    for (referent, handle) in referents.iter().zip(handles) {
        let Some(handle) = handle else { continue };
        replacements.push((&referent.identity, handle));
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
                *text = replace_whole(text, identifier, replacement);
            }
        }
    };
    scrub(&mut text);
    if let Some(fields) = &mut fields {
        scrub_value(fields, &scrub)?;
    }
    Ok(Substituted { text, fields })
}

/// What stands for a referent in a value that is sent with no address.
const REFERENCE: &str = "[reference]";

/// The text and the fields of `view` with no address in them: a mark stands
/// for each of `referents`, where a span or a field names it and wherever
/// else the view holds its identity. A provider that sends on a value a model
/// passed by its handle sends this (AGENT-38, TOOL-43).
pub fn without_addresses(
    view: &ModelView,
    referents: &[Referent],
) -> Result<(String, Option<Value>), String> {
    let marks = vec![Some(REFERENCE); referents.len()];
    let Substituted { text, fields } = substitute(view, referents, &marks, &[], &[])?;
    Ok((text, fields))
}

/// Whether `character` can be part of an identity, so that an identity
/// next to it is part of a longer one.
fn in_identity(character: char) -> bool {
    character.is_alphanumeric()
}

/// `text` with each whole occurrence of `identifier` replaced: one not
/// preceded or followed by a character that would make it part of a longer
/// identity, such as `of:abc123` inside `of:abc1234` (AGENT-32). An edge of
/// `identifier` that is itself no such character, such as a final `/`, is
/// whole whatever is next to it.
fn replace_whole(text: &str, identifier: &str, replacement: &str) -> String {
    let joins_before = identifier.chars().next().is_some_and(in_identity);
    let joins_after = identifier.chars().next_back().is_some_and(in_identity);
    let mut replaced = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, _) in text.match_indices(identifier) {
        if start < copied {
            continue;
        }
        let end = start + identifier.len();
        let longer_before =
            joins_before && text[..start].chars().next_back().is_some_and(in_identity);
        let longer_after = joins_after && text[end..].chars().next().is_some_and(in_identity);
        if longer_before || longer_after {
            continue;
        }
        replaced.push_str(&text[copied..start]);
        replaced.push_str(replacement);
        copied = end;
    }
    replaced.push_str(&text[copied..]);
    replaced
}

/// Scrubs every string of `value`, member names included. Two members
/// whose names are one name once scrubbed fail the mediation: neither is
/// dropped for the other.
fn scrub_value(value: &mut Value, scrub: &impl Fn(&mut String)) -> Result<(), String> {
    match value {
        Value::String(text) => scrub(text),
        Value::Array(items) => {
            for item in items {
                scrub_value(item, scrub)?;
            }
        }
        Value::Object(members) => {
            let mut scrubbed = serde_json::Map::new();
            for (mut name, mut member) in std::mem::take(members) {
                scrub(&mut name);
                scrub_value(&mut member, scrub)?;
                if scrubbed.insert(name, member).is_some() {
                    return Err(
                        "two fields have one name once their identifiers are removed".into(),
                    );
                }
            }
            *members = scrubbed;
        }
        _ => {}
    }
    Ok(())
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
            &[Some("h_1")],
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

    /// The view of a text and a field that each hold `text`.
    fn plain(text: &str) -> ModelView {
        ModelView {
            text: vec![Span::Text(text.into())],
            fields: Some(json!({ "note": text })),
            field_referents: Vec::new(),
            attachments: Vec::new(),
        }
    }

    #[test]
    fn a_held_value_forwarded_without_addresses_keeps_the_visible_text() {
        let mut view = plain("see of:order");
        view.text.push(Span::Referent(0));
        let row = referent("of:order", Some("orders"));
        let (text, fields) = without_addresses(&view, std::slice::from_ref(&row)).unwrap();
        assert_eq!(text, "see [reference][reference]");
        assert_eq!(fields, Some(json!({"note":"see [reference]"})));
        view.field_referents.push(harness_records::FieldReferent {
            pointer: "/missing".into(),
            referent: 0,
        });
        assert!(without_addresses(&view, std::slice::from_ref(&row)).is_err());
        view.field_referents[0].referent = 1;
        assert!(without_addresses(&view, &[row]).is_err());
    }

    #[test]
    fn agent_32_an_identity_inside_a_longer_one_is_text() {
        let substituted = substitute(
            &plain("of:abc1234 and xof:abc123 and of:abc123"),
            &[referent("of:abc123", None)],
            &[Some("h_1")],
            &[],
            &[],
        )
        .unwrap();

        assert_eq!(substituted.text, "of:abc1234 and xof:abc123 and h_1");
        assert_eq!(
            substituted.fields,
            Some(json!({ "note": "of:abc1234 and xof:abc123 and h_1" }))
        );
    }

    #[test]
    fn agent_32_a_listed_identity_never_survives_next_to_punctuation_quotes_or_slashes() {
        for around in [
            "{}", "\"{}\"", "'{}'", "({})", "[{}]", "<{}>", "{},", "{}.", "{}:", "{};", "/{}",
            "{}/", "{}/x", "x/{}", "see {}", "{} here", "\n{}\n", "`{}`", "{}?", "{}-", "-{}",
            "_{}", "{}_",
        ] {
            let text = around.replace("{}", "of:abc123");
            let substituted = substitute(
                &plain(&text),
                &[referent("of:abc123", Some("did:key:space"))],
                &[Some("h_1")],
                &["/work/out/"],
                &[],
            )
            .unwrap();
            assert!(!substituted.text.contains("of:abc123"), "{text}");
            assert!(substituted.text.contains("h_1"), "{text}");
            let fields = substituted.fields.unwrap().to_string();
            assert!(!fields.contains("of:abc123"), "{text}");
        }
        // A locator whose last character is no part of an identity is
        // replaced whatever follows it.
        let substituted = substitute(
            &plain("kept at /work/out/x"),
            &[],
            &[],
            &["/work/out/"],
            &[],
        )
        .unwrap();
        assert_eq!(substituted.text, "kept at [removed]x");
    }

    #[test]
    fn agent_32_two_fields_whose_names_become_one_fail_the_mediation() {
        let view = ModelView {
            text: Vec::new(),
            fields: Some(json!({ "https://a.example": 1, "https://b.example": 2 })),
            field_referents: Vec::new(),
            attachments: Vec::new(),
        };

        let failed = substitute(
            &view,
            &[],
            &[],
            &["https://a.example", "https://b.example"],
            &[],
        );

        assert!(failed.is_err());
    }

    #[test]
    fn a_view_that_names_a_referent_the_outcome_does_not_list_is_an_error() {
        let view = ModelView {
            text: vec![Span::Referent(1)],
            fields: None,
            field_referents: Vec::new(),
            attachments: Vec::new(),
        };

        let failed = substitute(&view, &[referent("a", None)], &[Some("h_1")], &[], &[]);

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
