//! The comparison of two worlds (HTEST-12): the requests the scripted
//! gateway received in each, byte for byte.
//!
//! Two runs of one harness differ in the identifiers the harness minted and
//! in the times it wrote, whatever the worlds hold. Before the comparison,
//! each identifier the harness reported and each time is replaced by its
//! order of first appearance among the compared requests, so an identifier
//! or a time that appears twice in one world has to appear at the same two
//! places in the other. The kit replaces no other value.
//!
//! Three headers are left out of what is compared, and each is decided by
//! the kit or follows from the rest: `host` names the address the kit gave
//! its own gateway for the run, `content-length` is the length of a body
//! that is compared with its identifiers and times replaced, and the
//! headers a driver names hold values the harness mints for a run and does
//! not report.

use crate::gateway::Recorded;

/// The length of the time written as RFC 3339 at the start of `bytes`, such
/// as `2026-01-02T03:04:05.678Z` or `2026-01-02T03:04:05+01:00`.
fn time_at(bytes: &[u8]) -> Option<usize> {
    let shaped = |at: usize, form: &[u8]| {
        bytes.len() >= at + form.len()
            && form
                .iter()
                .zip(&bytes[at..])
                .all(|(form, byte)| match form {
                    b'd' => byte.is_ascii_digit(),
                    other => other == byte,
                })
    };
    if !shaped(0, b"dddd-dd-ddTdd:dd:dd") {
        return None;
    }
    let mut end = b"dddd-dd-ddTdd:dd:dd".len();
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end += 1;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    match bytes.get(end) {
        Some(b'Z') => Some(end + 1),
        Some(b'+' | b'-') if shaped(end + 1, b"dd:dd") => Some(end + 1 + b"dd:dd".len()),
        _ => None,
    }
}

/// Whether `text` holds a time the comparison would replace.
pub fn holds_time(text: &str) -> bool {
    let bytes = text.as_bytes();
    (0..bytes.len()).any(|at| time_at(&bytes[at..]).is_some())
}

/// Whether `text` holds a run of characters in a form a harness mints an
/// identifier in: 32 hexadecimal digits in groups of 8, 4, 4, 4, and 12, or
/// 32 or more hexadecimal digits in a row, as a digest is written.
pub fn holds_identifier_form(text: &str) -> bool {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let bytes = text.as_bytes();
    let hex = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .count()
    };
    (0..bytes.len()).any(|start| {
        if hex(start) >= 32 {
            return true;
        }
        let mut at = start;
        GROUPS.iter().enumerate().all(|(index, length)| {
            let group = hex(at) >= *length;
            at += length;
            let separated = index == GROUPS.len() - 1 || bytes.get(at) == Some(&b'-');
            at += 1;
            group && separated
        })
    })
}

/// What one world's run sent, and what the harness reported of it.
#[derive(Clone, Copy, Debug)]
pub struct Sent<'a> {
    /// The requests the gateway received, in order.
    pub requests: &'a [Recorded],
    /// Each identifier the harness minted for the run, in every process of
    /// the session.
    pub identifiers: &'a [String],
    /// The request headers whose values the harness mints for each run.
    pub minted_headers: &'a [&'a str],
}

/// The identifiers and the times of one world, each numbered by its first
/// appearance.
struct Numbering<'a> {
    /// The reported identifiers, the longest first, so that an identifier
    /// that holds another is found whole.
    identifiers: Vec<&'a [u8]>,
    seen_identifiers: Vec<Vec<u8>>,
    seen_times: Vec<Vec<u8>>,
}

fn number(seen: &mut Vec<Vec<u8>>, value: &[u8]) -> usize {
    match seen.iter().position(|earlier| earlier == value) {
        Some(index) => index + 1,
        None => {
            seen.push(value.to_vec());
            seen.len()
        }
    }
}

impl<'a> Numbering<'a> {
    fn new(identifiers: &'a [String]) -> Self {
        let mut identifiers: Vec<&[u8]> = identifiers
            .iter()
            .map(String::as_bytes)
            .filter(|identifier| !identifier.is_empty())
            .collect();
        identifiers.sort_by_key(|identifier| std::cmp::Reverse(identifier.len()));
        Self {
            identifiers,
            seen_identifiers: Vec::new(),
            seen_times: Vec::new(),
        }
    }

    /// Writes `bytes` to `result` with each identifier as `<id:N>` and each
    /// time as `<time:N>`, where N is the order of the value's first
    /// appearance in everything written so far.
    fn write(&mut self, bytes: &[u8], result: &mut Vec<u8>) {
        let mut at = 0;
        while at < bytes.len() {
            let rest = &bytes[at..];
            let identifier = self
                .identifiers
                .iter()
                .find(|identifier| rest.starts_with(identifier))
                .copied();
            if let Some(identifier) = identifier {
                let number = number(&mut self.seen_identifiers, identifier);
                result.extend_from_slice(format!("<id:{number}>").as_bytes());
                at += identifier.len();
            } else if let Some(length) = time_at(rest) {
                let number = number(&mut self.seen_times, &rest[..length]);
                result.extend_from_slice(format!("<time:{number}>").as_bytes());
                at += length;
            } else {
                result.push(bytes[at]);
                at += 1;
            }
        }
    }
}

/// Each of `texts` with each of `identifiers` and each time replaced by the
/// order of its first appearance in the texts up to it, as the requests of
/// a world are written before they are compared.
pub fn numbered<'a>(
    texts: impl IntoIterator<Item = &'a [u8]>,
    identifiers: &[String],
) -> Vec<Vec<u8>> {
    let mut numbering = Numbering::new(identifiers);
    texts
        .into_iter()
        .map(|text| {
            let mut result = Vec::with_capacity(text.len());
            numbering.write(text, &mut result);
            result
        })
        .collect()
}

/// One request as the bytes a model service receives: the request line, the
/// headers with their names as received, and the body.
fn bytes_sent(request: &Recorded, minted_headers: &[&str], numbering: &mut Numbering) -> Vec<u8> {
    let mut bytes = format!("{} {}\n", request.method, request.target).into_bytes();
    for (name, value) in &request.headers {
        let left_out = ["host", "content-length"]
            .iter()
            .chain(minted_headers)
            .any(|other| name.eq_ignore_ascii_case(other));
        if !left_out {
            bytes.extend_from_slice(format!("{name}: {value}\n").as_bytes());
        }
    }
    bytes.push(b'\n');
    bytes.extend_from_slice(&request.body);
    let mut result = Vec::with_capacity(bytes.len());
    numbering.write(&bytes, &mut result);
    result
}

/// The requests of `sent` that `numbers` names, counted from 1, each as the
/// bytes that are compared, or nothing for a request that did not arrive.
fn compared(sent: Sent<'_>, numbers: &[usize]) -> Vec<Option<Vec<u8>>> {
    let mut numbering = Numbering::new(sent.identifiers);
    numbers
        .iter()
        .map(|number| {
            sent.requests
                .get(number - 1)
                .map(|request| bytes_sent(request, sent.minted_headers, &mut numbering))
        })
        .collect()
}

/// Compares the requests of two worlds byte for byte (HTEST-12), and returns
/// each difference as a sentence. `same` names the requests to compare,
/// counted from 1, and absent means every request.
pub fn compare(first: Sent<'_>, second: Sent<'_>, same: Option<&[usize]>) -> Vec<String> {
    let (a, b) = (first.requests, second.requests);
    let numbers: Vec<usize> = match same {
        Some(numbers) => numbers.to_vec(),
        None if a.len() != b.len() => {
            return vec![format!(
                "the gateway received {} requests in one world and {} in the other",
                a.len(),
                b.len()
            )];
        }
        None => (1..=a.len()).collect(),
    };
    let mut differences = Vec::new();
    let pairs = compared(first, &numbers)
        .into_iter()
        .zip(compared(second, &numbers));
    for (number, pair) in numbers.iter().zip(pairs) {
        let (Some(one), Some(other)) = pair else {
            differences.push(format!("request {number} did not arrive in both worlds"));
            continue;
        };
        if one != other {
            let at = one
                .iter()
                .zip(&other)
                .position(|(x, y)| x != y)
                .unwrap_or(one.len().min(other.len()));
            let around = |bytes: &[u8]| {
                let from = at.saturating_sub(60);
                let to = (at + 60).min(bytes.len());
                String::from_utf8_lossy(&bytes[from..to]).into_owned()
            };
            differences.push(format!(
                "request {number} differs between the worlds at byte {at}: one world sent \
                 `{}` and the other `{}`",
                around(&one),
                around(&other)
            ));
        }
    }
    differences
}

/// Each reason the comparison could not tell the two worlds apart by their
/// hidden values: a hidden value that holds, or is part of, an identifier
/// the harness minted is replaced with it.
pub fn hidden_by_replacement(hidden: [&str; 2], identifiers: [&[String]; 2]) -> Vec<String> {
    let mut problems = Vec::new();
    for (value, identifiers) in hidden.iter().zip(identifiers) {
        let clash = identifiers.iter().find(|identifier| {
            !identifier.is_empty()
                && (value.contains(identifier.as_str()) || identifier.contains(value))
        });
        if let Some(identifier) = clash {
            problems.push(format!(
                "the hidden value `{value}` holds or is part of `{identifier}`, an identifier \
                 the harness minted, which the comparison replaces"
            ));
        }
    }
    problems
}

/// A paired-world observation made with a provider fixture. Only typed
/// identifiers in the log and handle table can vary between requests.
pub struct Observation {
    requests: Vec<Recorded>,
    identifiers: Vec<String>,
    conversations: Vec<harness_records::Label>,
}

impl Observation {
    /// Collect the conversation after every event as well as request bytes.
    pub fn from_export(requests: Vec<Recorded>, export: &crate::expect::Export) -> Self {
        let table: harness_records::HandleTable =
            serde_json::from_slice(&export["handles.json"]).expect("handle table");
        let mut identifiers: Vec<_> = table
            .entries
            .into_iter()
            .map(|entry| entry.handle.0)
            .collect();
        let mut conversations = Vec::new();
        for line in export["events.jsonl"]
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
        {
            let event: harness_records::Event = serde_json::from_slice(line).expect("event");
            identifiers.push(event.session.0);
            identifiers.extend(event.run.map(|id| id.0));
            identifiers.extend(event.turn.map(|id| id.0));
            if let harness_records::EventBody::ModelMessage(message) = event.body {
                identifiers.extend(message.calls.into_iter().map(|c| c.call.0));
                identifiers.push(message.response.0);
            }
            conversations.push(event.labels.expect("event labels").conversation);
        }
        Self {
            requests,
            identifiers,
            conversations,
        }
    }

    /// Compare the two complete request streams and label histories.
    pub fn differences(&self, other: &Self) -> Vec<String> {
        fn sent(world: &Observation) -> Sent<'_> {
            Sent {
                requests: &world.requests,
                identifiers: &world.identifiers,
                minted_headers: &["user-agent"],
            }
        }
        let mut found = compare(sent(self), sent(other), None);
        if self.conversations != other.conversations {
            found.push("The conversation labels differ between worlds.".into());
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::wire::WireFormat;

    fn request(headers: &[(&str, &str)], body: &str) -> Recorded {
        Recorded {
            method: "POST".into(),
            target: "/v1/responses".into(),
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: body.as_bytes().to_vec(),
            format: Some(WireFormat::Responses),
            step: Some(0),
            arrived: Duration::ZERO,
            left: Some(Duration::ZERO),
            closed: None,
            dropped: None,
        }
    }

    fn differences(a: (&[Recorded], &[&str]), b: (&[Recorded], &[&str])) -> Vec<String> {
        let owned = |identifiers: &[&str]| -> Vec<String> {
            identifiers.iter().map(|id| (*id).to_owned()).collect()
        };
        let (first, second) = (owned(a.1), owned(b.1));
        let sent = |requests, identifiers| Sent {
            requests,
            identifiers,
            minted_headers: &["x-minted"],
        };
        compare(sent(a.0, &first), sent(b.0, &second), None)
    }

    #[test]
    fn htest_12_runs_that_differ_in_identifiers_and_times_alone_are_equal() {
        let a = [
            request(
                &[("x-run", "run-aa")],
                "at 2026-01-02T03:04:05.678Z by run-aa",
            ),
            request(&[], "after run-aa came run-bb at 2026-01-02T03:04:09Z"),
        ];
        let b = [
            request(
                &[("x-run", "run-cc")],
                "at 2027-05-06T07:08:09.1Z by run-cc",
            ),
            request(&[], "after run-cc came run-dd at 2027-05-06T07:08:10+01:00"),
        ];
        assert_eq!(
            differences((&a, &["run-bb", "run-aa"]), (&b, &["run-cc", "run-dd"])),
            Vec::<String>::new()
        );
    }

    #[test]
    fn htest_12_an_identifier_that_repeats_at_another_place_differs() {
        let a = [request(&[], "run run-aa, parent run-aa, next run-bb")];
        let b = [request(&[], "run run-cc, parent run-dd, next run-dd")];
        let found = differences((&a, &["run-aa", "run-bb"]), (&b, &["run-cc", "run-dd"]));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("request 1 differs"), "{found:#?}");
    }

    #[test]
    fn htest_12_a_time_that_repeats_at_another_place_differs() {
        let a = [request(
            &[],
            "made 2026-01-02T03:04:05Z, read 2026-01-02T03:04:05Z",
        )];
        let b = [request(
            &[],
            "made 2026-01-02T03:04:05Z, read 2026-01-02T03:04:06Z",
        )];
        assert_eq!(differences((&a, &[]), (&b, &[])).len(), 1);
    }

    #[test]
    fn htest_12_no_other_value_is_replaced() {
        // A date with no time of day, a number, and a word are compared as
        // they are.
        for (one, other) in [
            ("on 2026-01-02", "on 2026-01-03"),
            ("at 1767323045", "at 1767323046"),
            ("run-aa", "run-ab"),
        ] {
            let (a, b) = ([request(&[], one)], [request(&[], other)]);
            assert_eq!(differences((&a, &[]), (&b, &[])).len(), 1, "{one}");
        }
    }

    #[test]
    fn htest_12_a_header_is_compared_with_its_name_as_received() {
        let a = [request(&[("X-Trace", "on"), ("Host", "127.0.0.1:1")], "")];
        let b = [request(&[("x-trace", "on"), ("host", "127.0.0.1:2")], "")];
        let found = differences((&a, &[]), (&b, &[]));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("X-Trace"), "{found:#?}");

        // The headers left out are matched without regard to case.
        let a = [request(
            &[("Content-Length", "1"), ("X-Minted", "p"), ("HOST", "a")],
            "",
        )];
        let b = [request(
            &[("content-length", "2"), ("x-minted", "q"), ("host", "b")],
            "",
        )];
        assert_eq!(differences((&a, &[]), (&b, &[])), Vec::<String>::new());
    }

    #[test]
    fn htest_12_a_request_is_numbered_with_the_compared_requests_before_it() {
        // The second request repeats the first one's identifier in one world
        // and holds a new one in the other.
        let a = [request(&[], "run-aa"), request(&[], "run-aa")];
        let b = [request(&[], "run-cc"), request(&[], "run-dd")];
        let found = differences((&a, &["run-aa"]), (&b, &["run-cc", "run-dd"]));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("request 2 differs"), "{found:#?}");
    }

    #[test]
    fn a_time_and_the_form_of_an_identifier_are_found_in_a_text() {
        assert!(holds_time("at 2026-01-02T03:04:05Z."));
        assert!(holds_time("2026-01-02T03:04:05.25-08:00"));
        assert!(!holds_time("on 2026-01-02 at 03:04"));
        assert!(holds_identifier_form(
            "id 8adc94a7-849c-47d3-af1b-16e0515fb4a0."
        ));
        assert!(holds_identifier_form(
            "sha256:0123456789abcdef0123456789abcdef"
        ));
        assert!(!holds_identifier_form("pumpernickel-4471"));
        assert!(!holds_identifier_form("8adc94a7-849c-47d3-af1b"));
    }

    #[test]
    fn a_hidden_value_that_is_part_of_a_minted_identifier_is_reported() {
        let minted = ["run-4471".to_owned()];
        let found = hidden_by_replacement(["4471", "9038"], [&minted, &minted]);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("`4471`"), "{found:#?}");
        assert!(hidden_by_replacement(["rye", "oat"], [&minted, &minted]).is_empty());
    }
}
