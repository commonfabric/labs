//! A session's model context, as a fold of the session's events.
//!
//! A run in flight holds the context in memory, and a session with no run
//! in flight holds none of it: the next turn reads it from the log, from
//! the last replacement of context on (AGENT-19, AGENT-45).

use std::borrow::Cow;

use harness_records::{
    Content, Event, EventBody, MessageSource, PartContent, PromptRole, RecordedPart,
};
use serde_json::Value;

use crate::{
    gateway::{ContextCall, ContextItem},
    provider::Beyond,
};

/// The context of one session.
#[derive(Default)]
pub(crate) struct Context {
    /// The items, in the order a model is shown them.
    pub(crate) items: Vec<ContextItem>,
    /// The prompt parts of the session's last turn, which a replacement of
    /// context keeps (AGENT-19).
    parts: Vec<ContextItem>,
    /// The parts a caller added to the run in flight that no response of
    /// the model has followed yet, each with the position of its event.
    /// They are in the next request, and they enter `items` before the
    /// response to a request that held them, so the items are in the order
    /// the model was sent them (RUN-7).
    queued: Vec<(u64, ContextItem)>,
    /// The size in tokens the model service counted after its last
    /// response.
    counted: Option<u64>,
    /// The bytes of the items added since that count.
    added: u64,
    /// The bytes of all the items.
    bytes: u64,
    /// What the context holds beside the words of the last turn's direct
    /// commands and the text the harness fixed. It only grows.
    beyond: Beyond,
}

/// The bytes an item adds to a request.
fn size(item: &ContextItem) -> u64 {
    let json = |value: &Value| serde_json::to_vec(value).map_or(0, |bytes| bytes.len());
    (match item {
        // The bytes of an image are not text, and no share of them is a
        // count of tokens. Like an outcome's attachments they are counted
        // by the model service alone, with its next response.
        ContextItem::Prompt { text, .. } | ContextItem::Summary { text } => text.len(),
        ContextItem::Model {
            text,
            calls,
            continuation,
        } => {
            text.as_ref().map_or(0, String::len)
                + calls
                    .iter()
                    .map(|call| call.tool.len() + json(&call.input))
                    .sum::<usize>()
                + continuation.as_ref().map_or(0, json)
        }
        ContextItem::Outcome { outcome, .. } => outcome.view.as_ref().map_or(0, |view| {
            view.text.len() + view.fields.as_ref().map_or(0, json)
        }),
    }) as u64
}

/// A recorded prompt part as an item of the context.
fn part_item(part: &RecordedPart) -> ContextItem {
    match &part.content {
        PartContent::Text(text) => ContextItem::Prompt {
            role: part.role,
            text: text.clone(),
            attachments: Vec::new(),
        },
        PartContent::Image(image) => ContextItem::Prompt {
            role: part.role,
            text: String::new(),
            attachments: vec![image.clone()],
        },
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        crate::observe(crate::Work::Drop);
    }
}

impl Context {
    fn push(&mut self, item: ContextItem) {
        let size = size(&item);
        self.added += size;
        self.bytes += size;
        self.items.push(item);
    }

    fn prompt(&mut self, parts: &[RecordedPart]) {
        for part in parts {
            let item = part_item(part);
            self.parts.push(item.clone());
            self.push(item);
        }
    }

    /// Moves into the context the queued parts of the events before the
    /// position `through`.
    pub(crate) fn release(&mut self, through: u64) {
        let held = self
            .queued
            .iter()
            .take_while(|(position, _)| *position < through)
            .count();
        let released: Vec<(u64, ContextItem)> = self.queued.drain(..held).collect();
        for (_, item) in released {
            self.parts.push(item.clone());
            self.push(item);
        }
    }

    /// What the context holds beside the words of the last turn's direct
    /// commands and the text the harness fixed.
    pub(crate) fn beyond(&self) -> Beyond {
        self.beyond
    }

    /// Notes what `parts`, which a caller gave, hold beside a direct
    /// command's words.
    fn given(&mut self, parts: &[RecordedPart]) {
        for part in parts.iter().filter(|p| p.role != PromptRole::DirectCommand) {
            match part.raw.as_ref().and_then(|raw| raw.stated_label.as_ref()) {
                Some(_) => self.beyond.labeled = true,
                None => self.beyond.unlabeled = true,
            }
        }
    }

    /// Whether a caller's parts are stored that no request has held.
    pub(crate) fn has_queued(&self) -> bool {
        !self.queued.is_empty()
    }

    /// The position after the last event whose parts are queued, where any
    /// are. A request built now holds the parts of every event before it.
    pub(crate) fn queued_through(&self) -> Option<u64> {
        self.queued.last().map(|(position, _)| position + 1)
    }

    /// The items of a request built now: the context, and after it the
    /// queued parts.
    pub(crate) fn request(&self) -> Cow<'_, [ContextItem]> {
        if self.queued.is_empty() {
            return Cow::Borrowed(&self.items);
        }
        let queued = self.queued.iter().map(|(_, item)| item.clone());
        Cow::Owned(self.items.iter().cloned().chain(queued).collect())
    }

    /// Adds what `event` puts in the context. `read` returns the content of
    /// one of the session's files, for an input too large for its event's
    /// row. The error says what of the event cannot be read.
    pub(crate) fn apply(
        &mut self,
        event: &Event,
        read: &dyn Fn(&Content) -> Result<Value, String>,
    ) -> Result<(), String> {
        match &event.body {
            EventBody::TurnStarted(started) => {
                // Parts that arrived for the turn before, after its model's
                // last response, are context of this one.
                self.release(u64::MAX);
                // So is everything earlier turns held, which no consent of
                // this one covers.
                self.beyond.labeled |= !self.items.is_empty();
                self.given(&started.parts);
                self.parts.clear();
                self.prompt(&started.parts);
            }
            EventBody::TurnMessage(message) => match message.source {
                // A note is recorded by the run itself, where the model is
                // to read it.
                MessageSource::Loop => self.prompt(&message.parts),
                MessageSource::Caller => {
                    self.given(&message.parts);
                    for part in &message.parts {
                        self.queued.push((event.position, part_item(part)));
                    }
                }
            },
            EventBody::ModelMessage(message) => {
                let raw = message
                    .raw
                    .as_ref()
                    .filter(|raw| raw.inputs.len() == message.calls.len())
                    .ok_or("a model's message lacks the inputs of its calls")?;
                if let Some(through) = raw.through {
                    self.release(through);
                }
                let mut calls = Vec::with_capacity(message.calls.len());
                for (call, input) in message.calls.iter().zip(&raw.inputs) {
                    calls.push(ContextCall {
                        call: call.call.clone(),
                        tool: call.tool.clone(),
                        input: read(input)?,
                    });
                }
                self.push(ContextItem::Model {
                    text: message.text.clone(),
                    calls,
                    continuation: raw.continuation.clone(),
                });
                self.counted(raw.context_tokens);
            }
            EventBody::ToolCallOutcome(outcome) => {
                self.beyond.labeled = true;
                self.push(ContextItem::Outcome {
                    call: outcome.record.call.clone(),
                    tool: outcome.record.tool.clone(),
                    outcome: outcome.record.outcome.clone(),
                });
            }
            EventBody::ContextReplaced(replaced) => {
                // A context read from the log starts at its last
                // replacement, whose summary may hold anything before it.
                self.beyond = Beyond::BOTH;
                // The context after a replacement holds every prompt part of
                // the turn with its role, and the summary as context. It
                // holds no call, so none is without its result (AGENT-19).
                self.items.clear();
                self.bytes = 0;
                self.counted = None;
                for part in std::mem::take(&mut self.parts) {
                    self.parts.push(part.clone());
                    self.push(part);
                }
                if let Some(summary) = &replaced.summary {
                    self.push(ContextItem::Summary {
                        text: summary.clone(),
                    });
                }
                // What the model service compacted the context into is a
                // message of the model that the adapter sends back.
                if let Some(continuation) = replaced
                    .raw
                    .as_ref()
                    .and_then(|raw| raw.continuation.clone())
                {
                    self.push(ContextItem::Model {
                        text: None,
                        calls: Vec::new(),
                        continuation: Some(continuation),
                    });
                }
                self.added = 0;
            }
            _ => {}
        }
        Ok(())
    }

    /// Takes the size the model service counted after the response that was
    /// just added.
    pub(crate) fn counted(&mut self, tokens: Option<u64>) {
        if tokens.is_some() {
            self.counted = tokens;
            self.added = 0;
        }
    }

    /// The size of the context in tokens, which is what the threshold for
    /// replacing it and the limit on its size are measured on: the count
    /// the adapter reported with the last response, and for what was added
    /// since `bytes_per_token` bytes to a token, or that estimate for all of
    /// it where the adapter has reported no count (AGENT-19).
    pub(crate) fn tokens(&self, bytes_per_token: u64) -> u64 {
        let per_token = bytes_per_token.max(1);
        let queued: u64 = self.queued.iter().map(|(_, item)| size(item)).sum();
        match self.counted {
            Some(counted) => counted + (self.added + queued).div_ceil(per_token),
            None => (self.bytes + queued).div_ceil(per_token),
        }
    }
}
