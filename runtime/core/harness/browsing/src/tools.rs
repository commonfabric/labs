//! Each operation has a fixed effect and a closed input schema. Only the
//! loop can resolve the value of a handle accepted by a form field.

use harness_loop::Call;
use harness_records::{
    Content, HELD_KIND, ModelView, ReferencePosition, RunsIn, Span, ToolDescriptor, ToolEffect,
    ToolName,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::policy::Policy;

const MAX_VALUE: usize = 4096;
pub(crate) const MAX_TEXT: usize = 64 * 1024;

pub(crate) fn descriptor(name: &ToolName) -> Option<ToolDescriptor> {
    let target = json!({"type":"string","minLength":1,"maxLength":80});
    let mut references = Vec::new();
    let (title, effect, properties, required) = match name.as_str() {
        "browser_passage" => (
            "Select up to 500 characters of observed text and cite the returned [[passage-…]] in the answer",
            ToolEffect::Read,
            json!({"text":{"type":"string","minLength":1,"maxLength":500}}),
            vec!["text"],
        ),
        "browser_observe" => (
            "Read quoted page material",
            ToolEffect::Read,
            json!({"kind":{"enum":["text","dom","screenshot"]}}),
            vec!["kind"],
        ),
        "browser_navigate" => (
            "Navigate within the bound site",
            ToolEffect::Change,
            json!({"url":{"type":"string","maxLength":8192}}),
            vec!["url"],
        ),
        "browser_reset" => (
            "Discard the page and start a fresh session",
            ToolEffect::Change,
            json!({}),
            vec![],
        ),
        "browser_click" => (
            "Click a page element",
            ToolEffect::External,
            json!({"target":target}),
            vec!["target"],
        ),
        "browser_type" => {
            references.push(ReferencePosition {
                pointer: "/valueHandle".into(),
                kind: Some(HELD_KIND.into()),
            });
            (
                "Enter text or a held value in a page element",
                ToolEffect::External,
                json!({"target":target,"text":{"type":"string","maxLength":MAX_VALUE},
                       "valueHandle":{"type":"string"}}),
                vec!["target"],
            )
        }
        _ => return None,
    };
    let mut input_schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    if !references.is_empty() {
        input_schema["oneOf"] = json!([{"required":["text"]},{"required":["valueHandle"]}]);
    }
    Some(ToolDescriptor {
        name: name.clone(),
        title: title.into(),
        description: title.into(),
        effect,
        input_schema,
        references,
        concurrent: false,
        repeatable_for_ms: None,
        runs_in: RunsIn::Service,
        owes: vec![],
        view_bytes: Some((MAX_TEXT + 4096) as u64),
    })
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum Operation {
    Navigate { url: String },
    Observe { kind: Observation },
    Click { target: String },
    Type { target: String, text: String },
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Observation {
    Text,
    Dom,
    Screenshot,
}

/// Accepts a scalar text value only. A withheld outcome encloses its
/// model view and referents. None of its metadata belongs in a form.
fn held_text(call: &Call<'_>, identity: &str) -> Option<String> {
    let [reference] = call.references else {
        return None;
    };
    if reference.pointer != "/valueHandle"
        || reference.referent.kind != HELD_KIND
        || reference.referent.identity != identity
    {
        return None;
    }
    let content = &reference.held.as_ref()?.content;
    let value = match content {
        Content::Inline(value) => value.clone(),
        Content::File(file) if file.bytes <= 32768 => {
            let bytes = call.files.read(&file.digest).ok()?;
            serde_json::from_slice(&bytes).ok()?
        }
        _ => return None,
    };
    if let Value::String(text) = value {
        return Some(text);
    }
    if !value.get("referents")?.as_array()?.is_empty() {
        return None;
    }
    let view: ModelView = serde_json::from_value(value.get("view")?.clone()).ok()?;
    if !view.attachments.is_empty() || !view.field_referents.is_empty() {
        return None;
    }
    match (view.text.as_slice(), view.fields) {
        ([Span::Text(text)], None) => Some(text.clone()),
        ([], Some(Value::String(text))) => Some(text),
        _ => None,
    }
}

impl Operation {
    pub fn parse(policy: &Policy, call: &Call<'_>) -> Option<Self> {
        let input = call.input.as_object()?;
        let field = |name: &str| input.get(name)?.as_str().map(str::to_owned);
        let target = || {
            field("target").filter(|s| {
                !crate::passage::names_passage(s)
                    && (1..=80).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
        };
        match call.tool.as_str() {
            "browser_navigate" if input.len() == 1 => {
                let url = field("url")?;
                (policy.allows(&url) && !crate::passage::names_passage(&url))
                    .then_some(Self::Navigate { url })
            }
            "browser_observe" if input.len() == 1 => Some(Self::Observe {
                kind: serde_json::from_value(input.get("kind")?.clone()).ok()?,
            }),
            "browser_click" if input.len() == 1 => Some(Self::Click { target: target()? }),
            "browser_type" if input.len() == 2 => {
                let text = if let Some(identity) = field("valueHandle") {
                    held_text(call, &identity)?
                } else {
                    field("text")?
                };
                if text.len() > MAX_VALUE
                    || text.contains('\0')
                    || crate::passage::names_passage(&text)
                {
                    return None;
                }
                Some(Self::Type {
                    target: target()?,
                    text,
                })
            }
            _ => None,
        }
    }
}
