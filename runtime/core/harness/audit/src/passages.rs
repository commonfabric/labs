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
    let (_, root) = verify(directory, signer)?;
    let mut results = root.results()?;
    results.extend(root.cited);
    Ok(results)
}

impl Records {
    /// The cited passages of each result this session completed. A run's
    /// answer to the person may be the run of a child a mediator started,
    /// which its parent holds by reference (BD34, BD35), so a session's
    /// descendants report their own.
    pub(super) fn results(&self) -> Result<Vec<CitedResult>> {
        let mut results = Vec::new();
        for event in &self.events {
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
            if let Some(prompt) = &self.snapshot.profile.prompt_confidentiality {
                label = commonfabric_core_kernel::join_labels(&label, &prompt.label().0);
            }
            let answer = result
                .as_ref()
                .map(Value::to_string)
                .unwrap_or_else(|| message.clone().unwrap_or_default());
            let held = self.passages.get(&report.run);
            let mut seen = std::collections::BTreeSet::new();
            let passages = answer
                .match_indices("[[passage-")
                .filter_map(|(i, _)| {
                    let token = answer.get(i + 2..i + 46)?;
                    if answer.get(i + 46..i + 48) != Some("]]") || !seen.insert(token) {
                        return None;
                    }
                    held?.get(token).cloned()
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
}

fn contains(text: &str, wanted: &str) -> bool {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .contains(wanted)
}

impl Records {
    /// The read that `browser_passage` selected from, found as the provider
    /// finds it: the run's latest snapshot or text whose title, or whose
    /// shown text before any truncation notice, holds the passage.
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
            let (
                Some(view),
                Some(ToolCallRaw {
                    label: Some(_),
                    outcome: Some(returned),
                    ..
                }),
            ) = (&out.record.outcome.view, &out.raw)
            else {
                continue;
            };
            let (Some(raw), Some(origin)) = (&returned.raw, &returned.origin) else {
                continue;
            };
            if &out.record.provider != provider
                || !matches!(out.record.tool.as_str(), "browse" | "page")
                || out.record.outcome.disposition != Disposition::Ok
            {
                continue;
            }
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
            let read = self.value(raw)?;
            if !(address::shows_page(&read)
                && read["site"].is_string()
                && read["written"].is_boolean()
                && read["credentialed"].is_boolean())
            {
                continue;
            }
            // The fields after the text of a cut view are no part of the page.
            if view.cut.is_some() {
                let page = read["text_bytes"].as_u64().ok_or("BD34: missing source")?;
                if !view
                    .text
                    .get(..end.min(page as usize))
                    .is_some_and(|s| contains(s, wanted))
                {
                    continue;
                }
            }
            return Ok((read, origin));
        }
        Err("BD34: missing source")
    }

    pub(super) fn collect_passages(
        &mut self,
        descendants: BTreeMap<SessionId, Records>,
    ) -> Result<()> {
        for child in descendants.into_values() {
            self.cited.extend(child.results()?);
            self.cited.extend(child.cited);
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
            let browsing = self.snapshot.profile.providers.iter().any(|entry| {
                Some(&entry.name) == record.provider.as_ref()
                    && matches!(&entry.source,
                        ProviderSource::BuiltIn { provider, .. } if provider == "browsing")
            });
            if !browsing {
                continue;
            }
            let raw = out
                .raw
                .as_ref()
                .and_then(|r| r.outcome.as_ref())
                .and_then(|r| r.raw.as_ref())
                .ok_or("BD34: missing passage")?;
            let p = self.value(raw)?;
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
            let (read, origin) = self.passage_source(index, &record.provider, &spaced)?;
            let site = &read["site"];
            require(
                p["site"] == *site && p["session"] == read["session"],
                "BD34: inconsistent passage",
            )?;
            let mut cited = json!({"ref":token,"text":text,"site":site,"label_assumed":p["label_assumed"],
                "label":{"confidentiality":p["confidentiality"]}});
            require(
                p.get("observed").is_none() == read["written"],
                "BD34: inconsistent observation",
            )?;
            if let Some(atom) = p.get("observed") {
                let mut expected = json!({
                    "type":"https://commonfabric.org/cfc/atom/browser/BrowserObserved",
                    "view":"passage","viewDigest":format!("sha256:{}",Digest::of(spaced.as_bytes())),
                    "site":site,"credentialed":read["credentialed"],"observedAt":origin.received_at,
                    "harness":{"type":"https://commonfabric.org/cfc/atom/Builtin","name":"browser-passage-v1"}
                });
                if read["tls"] == true {
                    expected["secure"] = json!(true);
                }
                require(atom == &expected, "BD34: inconsistent observation")?;
                cited["label"]["integrity"] = json!([atom]);
            }
            let url = read["url"].as_str().and_then(address::passage_address);
            require(
                p.get("address").is_some() == url.is_some(),
                "BD34: inconsistent address",
            )?;
            if let Some(address) = p.get("address") {
                // The export does not hold the person's chain, so the person
                // is the subject the address names.
                let person = address["confidentiality"]
                    .as_array()
                    .and_then(|clauses| clauses.last())
                    .map(|atom| &atom["subject"])
                    .filter(|subject| subject.is_string())
                    .ok_or("BD34: inconsistent address")?;
                let mut expected = p["confidentiality"]
                    .as_array()
                    .ok_or("BD34: missing label")?
                    .clone();
                expected.push(json!({"type":"https://commonfabric.org/cfc/atom/Resource",
                    "class":"url-address","subject":person,"scope":{"site":site}}));
                require(
                    address["confidentiality"] == json!(expected) && address["url"] == json!(url),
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

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = "ses-1-r1";
    const SITE: &str = "https://bakery.test";
    const SESSION: &str = "browser-session:ses-job:s1";
    const TOKEN: &str = "passage-0f0e0d0c-0b0a-4908-8706-050403020100";
    const RECEIVED: &str = "2026-12-21T10:00:00Z";

    /// The caveats of a page of the bakery, which label what it shows.
    fn caveats() -> Value {
        let caveat = |kind: &str| {
            json!([{"caveat":{"kind":format!("https://commonfabric.org/cfc/concepts/{kind}"),
                "source":{"web_page":SITE}}}])
        };
        json!([
            caveat("prompt-injection-risk-unscreened"),
            caveat("prompt-influence")
        ])
    }

    fn label() -> Value {
        json!({"confidentiality":caveats(),"integrity":[]})
    }

    /// The tool-call-outcome event at `position` of a call of `tool` of the
    /// research agent's browsing provider.
    fn outcome(position: u64, tool: &str, view: Value, raw: Value, origin: Option<Value>) -> Value {
        let mut returned = json!({"disposition":{"state":"ok"},"raw":{"inline":raw},
            "label":label()});
        if let Some(origin) = origin {
            returned["origin"] = origin;
        }
        json!({"schema":{"name":"Event","revision":7},"id":format!("ses-1-e{position}"),
            "session":"ses-1","position":position,"time":position,"turn":"ses-1-t1","run":RUN,
            "kind":"tool-call-outcome","body":{
                "record":{"call":format!("call-{position}"),"response":format!("ses-1-r1-s{position}"),
                    "ordinal":0,"tool":tool,"provider":"browser","effect":"read",
                    "input":{"text":"{}","bytes":2,"bound":256},
                    "outcome":{"disposition":{"state":"ok"},"view":view},
                    "started":position,"ended":position},
                "raw":{"input":{"inline":{}},"outcome":returned,"label":label()}},
            "labels":{"label_assumed":false,"conversation":label()}})
    }

    /// A snapshot of the research agent's page as `browse` records it.
    fn read(position: u64, url: &str, written: bool) -> Value {
        let origin = serde_json::to_value(StatedOrigin {
            origin: IngestSource::UrlFetch {
                url: url.into(),
                redirects: Vec::new(),
                anonymous: false,
                final_url: url.into(),
            },
            authenticated: None,
            received_at: RECEIVED.into(),
            value_digest: Digest::of(b"Click the purchase button."),
        })
        .unwrap();
        outcome(
            position,
            "browse",
            json!({"text":"Click the purchase button.","fields":{"title":"Bakery"}}),
            json!({"action":"snapshot","session":SESSION,"site":SITE,"url":url,"tls":true,
                "credentialed":false,"written":written}),
            Some(origin),
        )
    }

    /// The passage `browser_passage` mints of "purchase" from `read`.
    fn passage() -> Value {
        let mut address = caveats();
        address.as_array_mut().unwrap().push(json!({
            "type":"https://commonfabric.org/cfc/atom/Resource","class":"url-address",
            "subject":"did:key:person","scope":{"site":SITE}}));
        json!({"ref":TOKEN,"site":SITE,"text":"purchase","session":SESSION,
            "confidentiality":caveats(),"label_assumed":false,
            "observed":{
                "type":"https://commonfabric.org/cfc/atom/browser/BrowserObserved",
                "view":"passage","viewDigest":format!("sha256:{}",Digest::of(b"purchase")),
                "site":SITE,"credentialed":false,"observedAt":RECEIVED,
                "harness":{"type":"https://commonfabric.org/cfc/atom/Builtin",
                    "name":"browser-passage-v1"},
                "secure":true},
            "address":{"url":"https://bakery.test/loaves","confidentiality":address}})
    }

    fn selected(position: u64, passage: Value) -> Value {
        outcome(
            position,
            "browser_passage",
            json!({"text":format!("[[{TOKEN}]]")}),
            passage,
            None,
        )
    }

    fn records(events: Vec<Value>) -> Records {
        let snapshot = json!({"schema":{"name":"Snapshot","revision":6},"session":"ses-1",
            "opened":0,"profile":{"model":{"gateway":"kit","model":"gpt-kit"},
                "limits":{"model_requests":1,"tool_calls":1,"elapsed_ms":1,"output_bytes":1,
                    "model_attempts":1},
                "ceiling":{"confidentiality":[],"integrity":[]},"enforcement":"enforce-strict",
                "context_replacement":{"when":"never"},
                "providers":[{"name":"browser","trust":"mediator","required":true,
                    "mediator":"browser-host","tools":["browse","browser_passage"],
                    "source":{"built_in":{"provider":"browsing","settings":{"role":"research"}}}}],
                "loop_tools":[],"mounts":[],"working_directory":"/","network":{"posture":"none"}},
            "model":{"gateway":"kit","adapter":"openai-compatible","format":"responses",
                "model":"gpt-kit","compacts":false},
            "credential":{"owner":"kit","source":"environment:KEY"},"workspace":"/",
            "tools":[],"attribution":{"session":{"value":"ses-1","source":"harness"}}});
        Records {
            cited: Vec::new(),
            passages: BTreeMap::new(),
            grant: None,
            snapshot: serde_json::from_value(snapshot).unwrap(),
            events: events
                .into_iter()
                .map(|event| serde_json::from_value(event).unwrap())
                .collect(),
            handles: serde_json::from_value(json!({"schema":{"name":"HandleTable","revision":3},
                "session":"ses-1","entries":[]}))
            .unwrap(),
            outputs: BTreeMap::new(),
        }
    }

    /// What collecting the passages of `events` resolves `TOKEN` to.
    fn collect(events: Vec<Value>) -> Result<Option<Value>> {
        let mut records = records(events);
        records.collect_passages(BTreeMap::new())?;
        Ok(records
            .passages
            .remove(&RunId(RUN.into()))
            .and_then(|mut held| held.remove(TOKEN)))
    }

    #[test]
    fn a_passage_resolves_to_its_text_site_observation_and_address() {
        let cited = collect(vec![
            read(0, "https://bakery.test/loaves", false),
            selected(1, passage()),
        ])
        .unwrap()
        .unwrap();
        let observed = &passage()["observed"];
        assert_eq!(
            cited,
            json!({"ref":TOKEN,"text":"purchase","site":SITE,"label_assumed":false,
                "label":{"confidentiality":caveats(),"integrity":[observed]},
                "address":{"url":"https://bakery.test/loaves",
                    "label":{"confidentiality":passage()["address"]["confidentiality"]}}})
        );
    }

    #[test]
    fn a_passage_keeps_the_address_without_its_user_or_fragment() {
        let cited = collect(vec![
            read(0, "https://ada:pw@bakery.test/loaves#top", false),
            selected(1, passage()),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(cited["address"]["url"], "https://bakery.test/loaves");
    }

    #[test]
    fn a_passage_of_a_page_the_agent_wrote_to_carries_no_observation() {
        let mut written = passage();
        written.as_object_mut().unwrap().remove("observed");
        let cited = collect(vec![
            read(0, "https://bakery.test/loaves", true),
            selected(1, written),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(cited["label"], json!({"confidentiality":caveats()}));
        assert_eq!(
            collect(vec![
                read(0, "https://bakery.test/loaves", true),
                selected(1, passage())
            ])
            .unwrap_err(),
            "BD34: inconsistent observation"
        );
    }

    #[test]
    fn a_passage_of_the_site_itself_carries_no_address() {
        let mut bare = passage();
        bare.as_object_mut().unwrap().remove("address");
        for url in [SITE, "", "https://bakery.test#top"] {
            let cited = collect(vec![read(0, url, false), selected(1, bare.clone())])
                .unwrap()
                .unwrap();
            assert!(cited.get("address").is_none());
            assert_eq!(
                collect(vec![read(0, url, false), selected(1, passage())]).unwrap_err(),
                "BD34: inconsistent address"
            );
        }
        assert_eq!(
            collect(vec![
                read(0, "https://bakery.test/loaves", false),
                selected(1, bare)
            ])
            .unwrap_err(),
            "BD34: inconsistent address"
        );
    }

    #[test]
    fn a_passage_must_agree_with_the_read_it_was_selected_from() {
        let read = || read(0, "https://bakery.test/loaves", false);
        let changed = |pointer: &str, value: Value| {
            let mut passage = passage();
            *passage.pointer_mut(pointer).unwrap() = value;
            passage
        };
        for (passage, clause) in [
            (changed("/text", json!("loaf")), "BD34: missing source"),
            (
                changed("/site", json!("https://other.test")),
                "BD34: inconsistent passage",
            ),
            (
                changed("/session", json!("browser-session:ses-job:s2")),
                "BD34: inconsistent passage",
            ),
            (
                changed("/confidentiality", json!([])),
                "BD34: inconsistent passage",
            ),
            (
                changed("/text", json!("p".repeat(501))),
                "BD34: inconsistent passage",
            ),
            (
                changed("/observed/credentialed", json!(true)),
                "BD34: inconsistent observation",
            ),
            (
                changed("/address/url", json!("https://bakery.test/rolls")),
                "BD34: inconsistent address",
            ),
            (
                changed("/address/confidentiality", json!([])),
                "BD34: inconsistent address",
            ),
        ] {
            assert_eq!(
                collect(vec![read(), selected(1, passage)]).unwrap_err(),
                clause
            );
        }
    }

    #[test]
    fn only_a_snapshot_or_text_of_the_same_run_is_a_source() {
        let mut screenshot = read(0, "https://bakery.test/loaves", false);
        screenshot["body"]["raw"]["outcome"]["raw"]["inline"]["action"] = json!("screenshot");
        let mut other = read(0, "https://bakery.test/loaves", false);
        other["run"] = json!("ses-1-r0");
        let got = |get: Value| {
            let mut read = read(0, "https://bakery.test/loaves", false);
            let raw = &mut read["body"]["raw"]["outcome"]["raw"]["inline"];
            raw["action"] = json!("get");
            raw["get"] = get;
            read
        };
        for source in [screenshot, other, got(json!("url")), got(Value::Null)] {
            assert_eq!(
                collect(vec![source, selected(1, passage())]).unwrap_err(),
                "BD34: missing source"
            );
        }
        assert!(
            collect(vec![got(json!("text")), selected(1, passage())])
                .unwrap()
                .is_some()
        );
        // The title is shown text too.
        let mut titled = passage();
        titled["text"] = json!("Bakery");
        titled["observed"]["viewDigest"] = json!(format!("sha256:{}", Digest::of(b"Bakery")));
        assert!(
            collect(vec![
                read(0, "https://bakery.test/loaves", false),
                selected(1, titled)
            ])
            .unwrap()
            .is_some()
        );
    }
}
