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
    /// The reason an enforcing run would have stopped this call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<harness_records::Class>,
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
            Subject::Call(call) | Subject::OutcomePart { call, .. } => {
                (GapSubject::Call, tools.get(call).copied())
            }
            Subject::Prompt | Subject::PromptPart(_) => (GapSubject::Prompt, None),
            Subject::Handle(_) => (GapSubject::Handle, None),
            Subject::Child(_) => (GapSubject::Child, None),
            Subject::ModelRequest(_) => (GapSubject::ModelRequest, None),
        };
        let known = gaps.iter_mut().find(|gap| {
            gap.check == decision.check
                && gap.class == decision.class
                && gap.subject == subject
                && gap.tool.as_deref() == tool
        });
        match known {
            Some(gap) => gap.count += 1,
            None => gaps.push(Gaps {
                check: decision.check,
                class: decision.class.clone(),
                subject,
                tool: tool.map(str::to_owned),
                count: 1,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_records::Decision;
    use serde_json::{Value, json};

    /// The events of the records' example session, with `decided` in place of
    /// its decisions.
    fn session(decided: &[(Value, Verdict)]) -> Vec<Event> {
        let mut events: Vec<Event> = include_str!("../../records/examples/Event.session.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let decision = events
            .iter()
            .find(|event| matches!(event.body, EventBody::Decision(_)))
            .unwrap()
            .clone();
        events.retain(|event| !matches!(event.body, EventBody::Decision(_)));
        events.extend(decided.iter().map(|(subject, verdict)| Event {
            body: EventBody::Decision(Decision {
                reason: None,
                warning: None,
                check: Check::Gate,
                subject: serde_json::from_value(subject.clone()).unwrap(),
                verdict: *verdict,
                class: None,
                raw: None,
            }),
            ..decision.clone()
        }));
        events
    }

    #[test]
    fn gaps_are_counted_by_subject_and_tool_over_every_session() {
        let order = json!({"call": "run_1:resp_2:0"});
        let first = session(&[
            (order.clone(), Verdict::Gap),
            (order.clone(), Verdict::Refused),
            (order.clone(), Verdict::Allowed),
            (json!({"call": "run_1:resp_1:0"}), Verdict::Gap),
            (json!({"call": "run_9:resp_1:0"}), Verdict::Gap),
            (json!("prompt"), Verdict::Gap),
            (json!({"prompt_part": 1}), Verdict::Gap),
            (json!({"handle": "h_k3v9"}), Verdict::Gap),
            (json!({"child": "research"}), Verdict::Gap),
            (json!({"model_request": "att_1"}), Verdict::Gap),
        ]);
        let second = session(&[(order, Verdict::Gap)]);

        let mut gaps = Vec::new();
        count(&first, &mut gaps);
        count(&second, &mut gaps);

        let gap =
            |subject: &str, count| json!({"check": "gate", "subject": subject, "count": count});
        let call = |tool: &str, count| json!({"check": "gate", "subject": "call", "tool": tool, "count": count});
        assert_eq!(
            serde_json::to_value(gaps).unwrap(),
            json!([
                call("confirm_order", 2),
                call("list_flavors", 1),
                // No message of the model holds this call.
                gap("call", 1),
                gap("prompt", 2),
                gap("handle", 1),
                gap("child", 1),
                gap("model-request", 1),
            ])
        );
    }
}
