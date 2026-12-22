//! A passage is selected from a view already shown in this run. Only its
//! reference returns to the model. The full record stays in the private log.

use harness_loop::{Call, Fault, Observation, include_inputs};
use harness_records::{Class, Content, Digest, Disposition, Label, ModelView, Span, ToolOutcome};
use serde_json::json;

use crate::{Browsing, refused};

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

/// The address a passage keeps of the page at `url` (BD24, BD34): without
/// its fragment, which never reached the network, or a user name or
/// password, which a display must not show. None where the host reported
/// the page's origin alone, as for a document opened from a handle's value,
/// or the address does not parse, since what it holds cannot then be told
/// apart.
fn address(url: &str) -> Option<String> {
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
    b: &Browsing,
    call: Call<'_>,
    label: &mut Label,
    read: Observation<'_>,
    wanted: &str,
) -> Option<ToolOutcome> {
    if !matches!(read.tool, "browse" | "page")
        || !matches!(read.raw["action"].as_str(), Some("snapshot" | "get"))
    {
        return None;
    }
    let content = match &read.shown.cut {
        // The view's fields follow the page's text and are no part of it.
        Some(cut) => {
            let page = read.raw["text_bytes"].as_u64()? as usize;
            read.shown.text.get(..page.min(cut.shown_bytes as usize))?
        }
        None => &read.shown.text,
    };
    let text = shown(content, wanted)
        .or_else(|| shown(read.shown.fields.as_ref()?.get("title")?.as_str()?, wanted))?;
    let site = read.raw["site"].as_str()?;
    // The text is that site's only where the page held no frame of another
    // site, nor one with no site, while the read was made.
    let sites = read.raw["sites"].as_array()?;
    if sites.is_empty() || !sites.iter().all(|s| s.as_str() == Some(site)) {
        return None;
    }
    include_inputs(label, read.label);
    let person = &b.person;
    let written = read.raw["written"].as_bool()?;
    let credentialed = read.raw["credentialed"].as_bool()?;
    let token = crate::token("passage")?;
    let mut passage = json!({"ref":token,"site":site,"text":text,"session":read.raw["session"],
        "confidentiality":label.0.confidentiality,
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
    if let Some(url) = read.raw["url"].as_str().and_then(address) {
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
    // A passage a reading run's value may quote is kept with its scope, and
    // a provider with no scope cites none.
    // The scope is the read's session's, whichever agent selected it.
    let (scope, _) = crate::parse_session(read.raw["session"].as_str()?)?;
    b.readings
        .passage(scope, &token, text, label, passage.clone());
    outcome.raw = Some(Content::Inline(passage));
    let mut confidentiality = Label::default();
    include_inputs(&mut confidentiality, label);
    outcome.label = Some(confidentiality);
    Some(outcome)
}

pub(super) fn select(b: &Browsing, call: Call<'_>) -> Result<ToolOutcome, Fault> {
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
    let mut result = None;
    run.visit(&mut |read| {
        result = mint(b, call, &mut label, read, &wanted);
        result.is_some()
    })?;
    Ok(result.unwrap_or_else(invalid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_keeps_no_fragment_or_user_and_an_origin_alone_is_none() {
        assert_eq!(
            address("https://ada:pw@shop.example:8443/a?b=1#c").as_deref(),
            Some("https://shop.example:8443/a?b=1")
        );
        assert_eq!(
            address("https://shop.example/").as_deref(),
            Some("https://shop.example/")
        );
        assert_eq!(address("https://www.shop.example"), None);
        assert_eq!(address("https://www.shop.example#top"), None);
        assert_eq!(address("not an address"), None);
    }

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
