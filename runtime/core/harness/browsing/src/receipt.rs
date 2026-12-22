//! The receipts that make a run inspectable (agent browsing, contract D).
//! Each is kept for the raw output of the call that made it, so it is in the
//! harness's records and every export, and is sent to the person's display
//! as a `receipt` message where the host listed `display`. One list of named
//! fields makes both: the raw output's JSON, and the message's record, whose
//! fields are numbered from 1 in the order of the receipt's shape.

use std::time::{SystemTime, UNIX_EPOCH};

use harness_loop::Call;
use harness_records::{Digest, Label};
use serde_json::{Map, Value, json};

use crate::{Browsing, labels, message::ToHost, need::Need, wire::Fields};

/// One field of a receipt, as contract D encodes it.
pub(crate) enum Field {
    /// A string, or an enumeration's word.
    Text(String),
    /// A time, in milliseconds since the Unix epoch: 8 bytes in the message.
    At(u64),
    /// A digest: its 32 bytes in the message, and its hex in the raw output.
    Digest(Digest),
    /// A checker's verdict: the word `yes` or `no`.
    Verdict(bool),
    /// A schema, an answer's value or an evidence atom, as its JSON.
    Json(Value),
    /// A record of named fields.
    Record(Vec<(&'static str, Option<Field>)>),
    /// A list, whose entries repeat the field.
    List(Vec<Field>),
    /// A label: the kernel's encoding in the message, which the host keeps
    /// and never reads.
    Label(Label),
}

/// A string field.
pub(crate) fn text(value: impl Into<String>) -> Option<Field> {
    Some(Field::Text(value.into()))
}

/// The need of a `start` or a `need` receipt: what, level, schema, why, to
/// and at.
pub(crate) fn need(need: &Need) -> Field {
    Field::Record(vec![
        ("what", text(&need.what)),
        ("level", text(&need.level)),
        ("schema", Some(Field::Json(need.schema.clone()))),
        ("why", text(&need.why)),
        (
            "to",
            text(match &need.to {
                crate::need::To::Task => "task",
                crate::need::To::Site(site) => site,
            }),
        ),
        ("at", need.at.as_deref().and_then(text)),
    ])
}

/// The evidence of a label: each of its integrity atoms.
pub(crate) fn evidence(label: &Label) -> Option<Field> {
    Some(Field::List(
        label
            .0
            .integrity
            .iter()
            .filter_map(|atom| serde_json::to_value(atom).ok())
            .map(Field::Json)
            .collect(),
    ))
}

/// One receipt: its type, its own fields in the order of its shape, and the
/// label of what decided it.
pub(crate) struct Receipt {
    pub kind: &'static str,
    pub fields: Vec<(&'static str, Option<Field>)>,
    pub label: Label,
}

fn json_of(field: &Field) -> Value {
    match field {
        Field::Text(text) => json!(text),
        Field::At(at) => json!(at),
        Field::Digest(digest) => json!(digest.to_string()),
        Field::Verdict(verdict) => json!(verdict),
        Field::Json(value) => value.clone(),
        Field::Record(fields) => record_json(fields),
        Field::List(entries) => Value::Array(entries.iter().map(json_of).collect()),
        Field::Label(label) => json!(label),
    }
}

fn record_json(fields: &[(&'static str, Option<Field>)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(name, field)| {
                (
                    (*name).to_owned(),
                    field.as_ref().map_or(Value::Null, json_of),
                )
            })
            .collect::<Map<_, _>>(),
    )
}

fn put(f: &mut Fields, tag: u8, field: &Field) {
    match field {
        Field::Text(text) => {
            f.text(tag, text);
        }
        Field::At(at) => {
            f.u64(tag, *at);
        }
        Field::Digest(digest) => {
            f.bytes(tag, &digest.to_bytes());
        }
        Field::Verdict(verdict) => {
            f.text(tag, if *verdict { "yes" } else { "no" });
        }
        Field::Json(value) => {
            f.text(tag, &value.to_string());
        }
        Field::Record(fields) => {
            f.record(tag, &record(fields));
        }
        Field::List(entries) => {
            for entry in entries {
                put(f, tag, entry);
            }
        }
        Field::Label(label) => {
            if let Some(encoded) = labels::encode(label) {
                f.bytes(tag, &encoded);
            }
        }
    }
}

/// `fields` as a record, numbered from 1, an absent field keeping its
/// number.
fn record(fields: &[(&'static str, Option<Field>)]) -> Fields {
    let mut f = Fields::new();
    for (tag, (_, field)) in (1..).zip(fields) {
        if let Some(field) = field {
            put(&mut f, tag, field);
        }
    }
    f
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Browsing {
    /// Makes `receipt` for `call`: the main agent's context, which covers a
    /// question or a goal it wrote, joins its label; it is kept for the
    /// call's raw output, and sent to the person's display.
    pub(crate) async fn receipt(&self, call: &Call<'_>, receipt: Receipt) {
        let mut fields = vec![
            ("type", text(receipt.kind)),
            ("at", Some(Field::At(now()))),
            ("run", text(call.context.run.as_str())),
        ];
        fields.extend(receipt.fields);
        let label = labels::join(&receipt.label, &call.context.conversation);
        fields.push(("label", Some(Field::Label(label))));
        self.receipts
            .lock()
            .unwrap()
            .entry(call.context.call.clone())
            .or_default()
            .push(record_json(&fields));
        let Some(scope) = self.scope.get() else {
            return;
        };
        let Ok(channel) = self.channel(scope).await else {
            return;
        };
        if channel.has("display") {
            let _ = channel
                .send(ToHost::Receipt(record(&fields).into_bytes()))
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Read;

    #[test]
    fn a_receipt_is_one_list_of_fields_in_its_raw_output_and_its_message() {
        let fields = vec![
            ("type", text("answer")),
            ("at", Some(Field::At(7))),
            ("absent", None),
            (
                "verdicts",
                Some(Field::List(vec![
                    Field::Record(vec![
                        ("by", text("goal")),
                        ("verdict", Some(Field::Verdict(true))),
                    ]),
                    Field::Record(vec![("by", text("scam")), ("verdict", None)]),
                ])),
            ),
            ("value", Some(Field::Json(json!({"due": "2027-01-31"})))),
        ];
        assert_eq!(
            record_json(&fields),
            json!({"type": "answer", "at": 7, "absent": null,
                   "verdicts": [{"by": "goal", "verdict": true}, {"by": "scam", "verdict": null}],
                   "value": {"due": "2027-01-31"}})
        );
        let bytes = record(&fields).into_bytes();
        let read = Read::fields(&bytes).unwrap();
        assert_eq!(read.text(1).unwrap(), Some("answer"));
        assert_eq!(read.u64(2).unwrap(), Some(7));
        assert_eq!(
            read.one(3).unwrap(),
            None,
            "an absent field keeps its number"
        );
        let verdicts = read.records(4).unwrap();
        assert_eq!(verdicts.len(), 2);
        assert_eq!(verdicts[0].text(2).unwrap(), Some("yes"));
        assert_eq!(verdicts[1].one(2).unwrap(), None);
        assert_eq!(read.text(5).unwrap(), Some(r#"{"due":"2027-01-31"}"#));
    }
}
