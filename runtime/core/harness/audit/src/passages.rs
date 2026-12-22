//! Private, owner-facing results derived from a signed log. Each reference
//! resolves only inside the run and the children it started.

use std::{collections::BTreeMap, path::Path};

use harness_records::*;
use serde::Serialize;
use serde_json::{Value, json};

use crate::{Records, Result, require, terminal, verify};

pub(super) type ByRun = BTreeMap<RunId, BTreeMap<String, Value>>;

/// The cited passages of one completed result in first-citation order.
#[derive(Serialize)]
pub struct CitedResult {
    pub run: RunId,
    pub result_label: Confidentiality,
    pub result_label_assumed: bool,
    pub passages: Vec<Value>,
}

/// Reads the private projection only after the export passes replay and
/// signature verification. Pin the signer when reading another host's log.
pub fn cited_passages(directory: &Path, signer: Option<&str>) -> Result<Vec<CitedResult>> {
    let (_, mut root) = verify(directory, signer)?;
    let mut results = Vec::new();
    for event in &root.events {
        let Some(report) = terminal(event) else {
            continue;
        };
        let RunOutcome::Completed {
            result, message, ..
        } = &report.outcome
        else {
            continue;
        };
        let labels = event.labels.as_ref().ok_or("AUD-9: missing result label")?;
        let mut label = labels.conversation.0.clone();
        if let Some(prompt) = &root.snapshot.profile.prompt_confidentiality {
            label = commonfabric_core_kernel::join_labels(&label, &prompt.label().0);
        }
        let answer = result
            .as_ref()
            .map(Value::to_string)
            .unwrap_or_else(|| message.clone().unwrap_or_default());
        let mut held = root.passages.remove(&report.run).unwrap_or_default();
        let passages = answer
            .match_indices("[[passage-")
            .filter_map(|(i, _)| {
                let token = answer.get(i + 2..i + 46)?;
                if answer.get(i + 46..i + 48) != Some("]]") {
                    return None;
                }
                held.remove(token)
            })
            .take(50)
            .collect();
        results.push(CitedResult {
            run: report.run.clone(),
            result_label: Confidentiality(label.confidentiality),
            result_label_assumed: event.schema.revision < 4 || labels.label_assumed,
            passages,
        });
    }
    Ok(results)
}

fn contains(text: &str, wanted: &str) -> bool {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .contains(wanted)
}

impl Records {
    /// Replay the choice against the admitted text, excluding a truncation
    /// notice and any bytes the model did not see.
    fn passage_source(
        &self,
        index: usize,
        provider: &Option<ProviderName>,
        wanted: &str,
    ) -> Result<(Value, &StatedOrigin)> {
        for event in self.events[..index].iter().rev() {
            if event.run.is_none() {
                continue;
            }
            if event.run != self.events[index].run {
                break;
            }
            let EventBody::ToolCallOutcome(out) = &event.body else {
                continue;
            };
            if &out.record.provider != provider
                || out.record.tool != "browser_observe"
                || out.record.outcome.disposition != Disposition::Ok
            {
                continue;
            }
            let Some(view) = &out.record.outcome.view else {
                continue;
            };
            let end = view
                .cut
                .as_ref()
                .map_or(view.text.len(), |cut| cut.shown_bytes as usize);
            let title = view.fields.as_ref().and_then(|f| f["title"].as_str());
            if !view.text.get(..end).is_some_and(|s| contains(s, wanted))
                && !title.is_some_and(|s| contains(s, wanted))
            {
                continue;
            }
            let returned = out
                .raw
                .as_ref()
                .and_then(|raw| raw.outcome.as_ref())
                .ok_or("BD34: missing source")?;
            let source = self.value(returned.raw.as_ref().ok_or("BD34: missing source")?)?;
            require(
                matches!(source["result"]["kind"].as_str(), Some("text" | "dom")),
                "BD34: missing source",
            )?;
            // The fields after the text of a cut view are no part of the page.
            let page = source["result"]["kind"]
                .as_str()
                .and_then(|kind| source["result"][kind].as_str())
                .ok_or("BD34: missing source")?;
            if view.cut.is_some()
                && !view
                    .text
                    .get(..end.min(page.len()))
                    .is_some_and(|s| contains(s, wanted))
            {
                continue;
            }
            return Ok((
                source,
                returned.origin.as_ref().ok_or("BD34: missing origin")?,
            ));
        }
        Err("BD34: missing source")
    }

    pub(super) fn collect_passages(
        &mut self,
        descendants: BTreeMap<CallId, Records>,
    ) -> Result<()> {
        for child in descendants.into_values() {
            let parent = child.snapshot.parent.ok_or("AGENT-39: missing parent")?;
            for entries in child.passages.into_values() {
                self.passages
                    .entry(parent.run.clone())
                    .or_default()
                    .extend(entries);
            }
        }
        for (index, event) in self.events.iter().enumerate() {
            let EventBody::ToolCallOutcome(out) = &event.body else {
                continue;
            };
            let record = &out.record;
            if record.tool != "browser_passage" || record.outcome.disposition != Disposition::Ok {
                continue;
            }
            let Some(entry) = self
                .snapshot
                .profile
                .providers
                .iter()
                .find(|entry| Some(&entry.name) == record.provider.as_ref())
            else {
                continue;
            };
            let ProviderSource::BuiltIn { provider, settings } = &entry.source else {
                continue;
            };
            if provider != "browsing" {
                continue;
            }
            let raw = out
                .raw
                .as_ref()
                .and_then(|r| r.outcome.as_ref())
                .and_then(|r| r.raw.as_ref())
                .ok_or("BD34: missing passage")?;
            let p = self.value(raw)?;
            let site = settings
                .get("site")
                .and_then(Value::as_str)
                .ok_or("BD34: missing site")?;
            let person = settings
                .get("person")
                .and_then(Value::as_str)
                .ok_or("BD34: missing person")?;
            let label = out
                .raw
                .as_ref()
                .and_then(|r| r.label.as_ref())
                .ok_or("BD34: missing label")?;
            let token = p["ref"].as_str().ok_or("BD34: missing reference")?;
            let text = p["text"].as_str().ok_or("BD34: missing text")?;
            let spaced = text.split_whitespace().collect::<Vec<_>>().join(" ");
            require(
                token.len() == 44
                    && token.starts_with("passage-")
                    && p["site"] == site
                    && p["confidentiality"] == json!(label.0.confidentiality)
                    && !spaced.is_empty()
                    && text.chars().count() <= 500
                    && record
                        .outcome
                        .view
                        .as_ref()
                        .is_some_and(|view| view.text == format!("[[{token}]]"))
                    && p["label_assumed"].as_bool()
                        == event.labels.as_ref().map(|l| l.label_assumed),
                "BD34: inconsistent passage",
            )?;
            let mut cited = json!({"ref":token,"text":text,"site":p["site"],"label_assumed":p["label_assumed"],
                "label":{"confidentiality":p["confidentiality"]}});
            let (read, origin) = self.passage_source(index, &record.provider, &spaced)?;
            let credentialed = settings.get("locked_down") == Some(&Value::Bool(true));
            let written = read["written"]
                .as_bool()
                .ok_or("BD34: missing write mark")?;
            require(
                read["credentialed"] == credentialed && p.get("observed").is_none() == written,
                "BD34: inconsistent observation",
            )?;
            if let Some(atom) = p.get("observed") {
                let mut expected = json!({
                    "type":"https://commonfabric.org/cfc/atom/browser/BrowserObserved",
                    "view":"passage","viewDigest":format!("sha256:{}",Digest::of(spaced.as_bytes())),
                    "site":site,"credentialed":credentialed,"observedAt":origin.received_at,
                    "harness":{"type":"https://commonfabric.org/cfc/atom/Builtin","name":"browser-passage-v1"}
                });
                if read["tls"] == true {
                    expected["secure"] = json!(true);
                }
                require(atom == &expected, "BD34: inconsistent observation")?;
                cited["label"]["integrity"] = json!([atom]);
            }
            let url = read["url"].as_str().ok_or("BD34: missing origin")?;
            require(
                p.get("address").is_some() == (url != site),
                "BD34: inconsistent address",
            )?;
            if let Some(address) = p.get("address") {
                let mut expected = p["confidentiality"]
                    .as_array()
                    .ok_or("BD34: missing label")?
                    .clone();
                expected.push(json!({"type":"https://commonfabric.org/cfc/atom/Resource",
                    "class":"url-address","subject":person,"scope":{"site":p["site"]}}));
                require(
                    address["confidentiality"] == json!(expected)
                        && address["url"] == url
                        && url
                            .strip_prefix(site)
                            .is_some_and(|tail| tail.starts_with('/'))
                        && !url.contains('#')
                        && commonfabric_core_kernel::valid_fetch_url(url),
                    "BD34: inconsistent address",
                )?;
                cited["address"] =
                    json!({"url":address["url"],"label":{"confidentiality":expected}});
            }
            let run = event.run.as_ref().ok_or("BD34: missing run")?;
            self.passages
                .entry(run.clone())
                .or_default()
                .insert(token.to_owned(), cited);
        }
        Ok(())
    }
}
