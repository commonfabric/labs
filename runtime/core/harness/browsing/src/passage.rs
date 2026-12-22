//! A passage is selected from a view already shown in this run. Only its
//! reference returns to the model. The full record stays in the private log.

use harness_loop::{Call, Fault, Observation, include_inputs};
use harness_records::{Class, Content, Digest, Disposition, Label, ModelView, Span, ToolOutcome};
use serde_json::json;

use crate::{Session, policy::Policy, refused};

const LIMIT: usize = 500;

fn spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The byte range of the match in the view, before collapsing white space.
fn shown<'a>(text: &'a str, wanted: &'a str) -> Option<&'a str> {
    let flat = spaced(text);
    let at = flat.find(wanted)?;
    let mut positions = text.char_indices().filter(|(_, c)| !c.is_whitespace());
    let skip = flat[..at].chars().filter(|c| *c != ' ').count();
    let (start, first) = positions.nth(skip)?;
    let count = wanted.chars().filter(|c| *c != ' ').count();
    let (end, last) = if count == 1 {
        (start, first)
    } else {
        positions.nth(count - 2)?
    };
    let raw = &text[start..end + last.len_utf8()];
    Some(if raw.chars().count() > LIMIT {
        wanted
    } else {
        raw
    })
}

/// A reference is opaque, including to an agent that knows a call ID.
fn reference() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let id = format!("{:032x}", u128::from_be_bytes(bytes));
    Some(format!(
        "passage-{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    ))
}

pub(super) fn names_passage(text: &str) -> bool {
    let compact: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    compact.match_indices("passage").any(|(i, _)| {
        compact
            .get(i + 7..i + 39)
            .is_some_and(|id| id.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

fn mint(
    policy: &Policy,
    call: Call<'_>,
    label: &mut Label,
    read: Observation<'_>,
    wanted: &str,
) -> Option<ToolOutcome> {
    if read.tool != "browser_observe"
        || !matches!(read.raw["result"]["kind"].as_str(), Some("text" | "dom"))
    {
        return None;
    }
    let result = &read.raw["result"];
    let page = result[result["kind"].as_str()?].as_str()?;
    let content = match &read.shown.cut {
        // The view's fields follow the page's text and are no part of it.
        Some(cut) => {
            let end = page.len().min(cut.shown_bytes as usize);
            read.shown.text.get(..end)?
        }
        None => &read.shown.text,
    };
    let text = shown(content, wanted)
        .or_else(|| shown(read.shown.fields.as_ref()?.get("title")?.as_str()?, wanted))?;
    include_inputs(label, read.label);
    let person = policy.person.as_ref()?;
    let site = &policy.site;
    let written = read.raw["written"].as_bool()?;
    let credentialed = read.raw["credentialed"].as_bool()?;
    let token = reference()?;
    let mut passage = json!({"ref":token,"site":site,"text":text,"confidentiality":label.0.confidentiality,
        "label_assumed":call.observations?.label_assumed()});
    if !written {
        let mut atom = json!({
            "type":"https://commonfabric.org/cfc/atom/browser/BrowserObserved",
            "view":"passage","viewDigest":format!("sha256:{}",Digest::of(wanted.as_bytes())),
            "site":site,"credentialed":credentialed,"observedAt":read.origin.received_at,
            "harness":{"type":"https://commonfabric.org/cfc/atom/Builtin","name":"browser-passage-v1"}
        });
        if read.raw["tls"] == true {
            atom["secure"] = json!(true);
        }
        passage["observed"] = atom;
    }
    if let Some(url) = read.raw["url"]
        .as_str()
        .filter(|url| *url != site && policy.allows(url))
    {
        let mut confidentiality = passage["confidentiality"].as_array()?.clone();
        confidentiality.push(json!({"type":"https://commonfabric.org/cfc/atom/Resource",
            "class":"url-address","subject":person,"scope":{"site":site}}));
        passage["address"] = json!({"url":url,"confidentiality":confidentiality});
    }
    let mut outcome = ToolOutcome::of(Disposition::Ok);
    outcome.view = Some(ModelView {
        text: vec![Span::Text(format!("[[{token}]]"))],
        ..Default::default()
    });
    outcome.raw = Some(Content::Inline(passage));
    let mut confidentiality = Label::default();
    include_inputs(&mut confidentiality, label);
    outcome.label = Some(confidentiality);
    Some(outcome)
}

pub(super) fn select(
    policy: &Policy,
    session: &Session,
    call: Call<'_>,
) -> Result<ToolOutcome, Fault> {
    let invalid = || refused(Class::invalid());
    let Some(run) = call.observations else {
        return Ok(invalid());
    };
    let Some(input) = call
        .input
        .as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("text")?.as_str())
    else {
        return Ok(invalid());
    };
    let wanted = spaced(input);
    if wanted.is_empty() || input.chars().count() > LIMIT || names_passage(input) {
        return Ok(invalid());
    }
    let mut label = call.context.conversation.clone();
    if let Some(prompt) = &session.prompt {
        let mut declared = Label::default();
        declared.0.confidentiality.clone_from(&prompt.0);
        include_inputs(&mut label, &declared);
    }
    let mut result = None;
    run.visit(&mut |read| {
        result = mint(policy, call, &mut label, read, &wanted);
        result.is_some()
    })?;
    Ok(result.unwrap_or_else(invalid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matched_range_keeps_white_space_within_the_character_limit() {
        assert_eq!(shown("αβ  a.\n  [β] more", "a. [β]"), Some("a.\n  [β]"));
        assert_eq!(shown("foo  bar", "o b"), Some("o  b"));
        assert_eq!(shown("αβγ", "β"), Some("β"));
        assert_eq!(shown("αβγ", "δε"), None);
        for n in [498, 499] {
            let raw = format!("α{}β", "\n".repeat(n));
            assert_eq!(
                shown(&raw, "α β"),
                Some(if n == 498 { raw.as_str() } else { "α β" })
            );
        }
    }
}
