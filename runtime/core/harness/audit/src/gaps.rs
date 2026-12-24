//! The failed checks that a mode that does not enforce let pass (AGENT-33).

use std::collections::BTreeMap;

use harness_records::{CallId, Check, Event, EventBody, Subject, Verdict};
use serde::Serialize;

/// What the check of a gap was about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GapSubject {
    /// A call of a tool, or what the call returned.
    Call,
    /// The prompt or one of its parts.
    Prompt,
    /// A handle a parent named for a child.
    Handle,
    /// The profile of a child run.
    Child,
    /// A model request.
    ModelRequest,
}

/// The gaps of one kind in an export, child runs included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Gaps {
    /// The check that failed.
    pub check: Check,
    /// What it was about.
    pub subject: GapSubject,
    /// The tool, where the check was about a call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// How often it failed.
    pub count: usize,
}

/// Adds the gaps of one session's `events` to `gaps`. A call that no model
/// message holds is counted without a tool.
pub(crate) fn count(events: &[Event], gaps: &mut Vec<Gaps>) {
    let tools: BTreeMap<&CallId, &str> = events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::ModelMessage(message) => Some(&message.calls),
            _ => None,
        })
        .flatten()
        .map(|call| (&call.call, call.tool.as_str()))
        .collect();
    for event in events {
        let EventBody::Decision(decision) = &event.body else {
            continue;
        };
        if decision.verdict != Verdict::Gap {
            continue;
        }
        let (subject, tool) = match &decision.subject {
            Subject::Call(call) => (GapSubject::Call, tools.get(call).copied()),
            Subject::Prompt | Subject::PromptPart(_) => (GapSubject::Prompt, None),
            Subject::Handle(_) => (GapSubject::Handle, None),
            Subject::Child(_) => (GapSubject::Child, None),
            Subject::ModelRequest(_) => (GapSubject::ModelRequest, None),
        };
        let known = gaps.iter_mut().find(|gap| {
            gap.check == decision.check && gap.subject == subject && gap.tool.as_deref() == tool
        });
        match known {
            Some(gap) => gap.count += 1,
            None => gaps.push(Gaps {
                check: decision.check,
                subject,
                tool: tool.map(str::to_owned),
                count: 1,
            }),
        }
    }
}
