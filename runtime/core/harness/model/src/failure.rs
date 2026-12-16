//! The failures of an attempt, as the loop reads them (AGENT-17, AGENT-22).
//!
//! A failure states whether its request may be sent again and after how
//! long. Its message is in words a caller may be shown and holds nothing a
//! model service wrote. What the service stated is in the operator's
//! detail, with the adapter's secrets removed.

use harness_loop::{Fault, GatewayFailure};
use harness_records::{Boundary, Class};
use hyper::header::HeaderMap;
use serde_json::Value;

/// What a model service stated of a failure, in its own words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stated {
    pub(crate) kind: Option<String>,
    pub(crate) code: Option<String>,
    pub(crate) message: Option<String>,
}

/// The kinds a service states for a failure that waiting can clear: no
/// capacity, a limit on the rate of requests, and a fault of its own.
const TRANSIENT_KINDS: [&str; 5] = [
    "overloaded_error",
    "rate_limit_error",
    "server_error",
    "service_unavailable_error",
    "timeout_error",
];

/// The codes a service states for the same failures.
const TRANSIENT_CODES: [&str; 6] = [
    "overloaded",
    "rate_limit_exceeded",
    "server_error",
    "server_is_overloaded",
    "service_unavailable",
    "timeout",
];

/// The longest detail of an attempt's failure.
const DETAIL_BOUND: usize = 2048;

/// The detail of a failure, cut to its bound. It is cut after the secrets
/// are removed from it and never before: a cut inside a secret would leave
/// a part of it that is no longer found.
pub(crate) fn bounded(text: &str) -> &str {
    &text[..text.floor_char_boundary(DETAIL_BOUND)]
}

impl Stated {
    /// Reads what a payload states: its `error` member where it has one,
    /// and otherwise the payload itself. A payload with no kind, no code,
    /// and no message states nothing.
    pub(crate) fn of(payload: &Value) -> Option<Self> {
        let nested = payload.get("error").filter(|error| error.is_object());
        let source = nested.unwrap_or(payload);
        let text = |name: &str| {
            source
                .get(name)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        // The `type` of an event that states an error is `error`, which is
        // the event's type and not the failure's.
        let kind = text("type").filter(|kind| nested.is_some() || kind != "error");
        let (code, message) = (text("code"), text("message"));
        if kind.is_none() && code.is_none() && message.is_none() {
            return None;
        }
        Some(Self {
            kind,
            code,
            message,
        })
    }

    /// Whether the service stated a failure that waiting can clear. The
    /// kind or the code decides, and the message never does.
    pub(crate) fn transient(&self) -> bool {
        self.kind
            .as_deref()
            .is_some_and(|kind| TRANSIENT_KINDS.contains(&kind))
            || self
                .code
                .as_deref()
                .is_some_and(|code| TRANSIENT_CODES.contains(&code))
    }

    /// The statement as one line: the kind and the code before the message.
    pub(crate) fn describe(&self) -> String {
        let named: Vec<&str> = [self.kind.as_deref(), self.code.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let named = (!named.is_empty()).then(|| named.join(" / "));
        let said: Vec<&str> = [named.as_deref(), self.message.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        said.join(": ")
    }
}

/// Whether a request that got this status may be sent again (AGENT-17).
pub(crate) fn status_is_retried(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
}

/// The days from 1970-01-01 to a date of the Gregorian calendar.
fn days_from_epoch(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The seconds from the epoch to an HTTP date in its fixed form, such as
/// `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut fields = text.split_ascii_whitespace().skip(1);
    let day: i64 = fields.next()?.parse().ok()?;
    let month = fields.next()?;
    let month = MONTHS.iter().position(|name| *name == month)? as i64 + 1;
    // A year of more than four digits is no date of this form, and the
    // seconds to it could leave the range of the number.
    let year: i64 = fields.next()?.parse().ok()?;
    let mut clock = fields.next()?.split(':');
    let mut part = || clock.next()?.parse::<i64>().ok();
    let (hour, minute, second) = (part()?, part()?, part()?);
    (fields.next()? == "GMT").then_some(())?;
    let in_range = (0..=9999).contains(&year)
        && (1..=31).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..=60).contains(&second);
    in_range.then_some(())?;
    Some(days_from_epoch(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The wait a response states before its request is sent again, in
/// milliseconds: `retry-after-ms`, or `retry-after` as a number of seconds
/// or as a date, which is read against the response's own `date`.
pub(crate) fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let header = |name: &str| headers.get(name)?.to_str().ok().map(str::trim);
    if let Some(milliseconds) = header("retry-after-ms").and_then(|text| text.parse::<f64>().ok())
        && milliseconds.is_finite()
        && milliseconds >= 0.0
    {
        return Some(milliseconds.ceil() as u64);
    }
    let stated = header("retry-after")?;
    if let Ok(seconds) = stated.parse::<f64>() {
        return (seconds.is_finite() && seconds >= 0.0).then(|| (seconds * 1000.0).ceil() as u64);
    }
    let until = http_date(stated)?;
    let now = http_date(header("date")?)?;
    Some(u64::try_from(until - now).unwrap_or(0).saturating_mul(1000))
}

/// A failure after which the run fails at once.
pub(crate) fn fails(message: impl Into<String>, detail: Option<String>) -> GatewayFailure {
    GatewayFailure {
        class: Class::gateway(),
        message: message.into(),
        detail: detail.map(Into::into),
        retry_after_ms: None,
        usage: None,
    }
}

/// A failure after which the request may be sent again once `wait`
/// milliseconds have passed.
pub(crate) fn retried(
    message: impl Into<String>,
    detail: Option<String>,
    wait: u64,
) -> GatewayFailure {
    GatewayFailure {
        retry_after_ms: Some(wait),
        ..fails(message, detail)
    }
}

/// The failure of an attempt whose run was canceled.
pub(crate) fn canceled() -> GatewayFailure {
    fails("The model request was canceled.", None)
}

/// The failure of an attempt whose response the service gave a failure in:
/// in a body, or in an event of a stream. A failure a stream states is
/// retried where the service stated a kind or a code that waiting can
/// clear, which is how a stream states what a status of 429 or of 500 and
/// above states (AGENT-17).
pub(crate) fn stated(stated: &Stated, wait: u64) -> GatewayFailure {
    let detail = Some(format!("The model service stated: {}", stated.describe()));
    if stated.transient() {
        retried(
            "The model service reported a failure that waiting can clear.",
            detail,
            wait,
        )
    } else {
        fails("The model service reported a failure.", detail)
    }
}

/// The class of a failure whose response the model service cut at its
/// limit of output.
pub const OUTPUT_LIMIT: &str = "output-limit";

/// The class of a failure whose credential the gateway refused.
pub const CREDENTIAL_REFUSED: &str = "credential-refused";

/// The failure of an attempt whose credential the gateway refused, with a
/// class of its own, so that a reader of the record tells it from a
/// failure that waiting clears (AGENT-17).
pub(crate) fn credential_refused(detail: Option<String>) -> GatewayFailure {
    GatewayFailure {
        // The name has the form of a class, so the fallback is never used.
        class: Class::new(CREDENTIAL_REFUSED).unwrap_or_else(|_| Class::gateway()),
        ..fails("The model gateway refused the credential.", detail)
    }
}

/// The class of a failure whose response repeated the credential it was
/// sent.
pub const CREDENTIAL_REPEATED: &str = "credential-repeated";

/// The failure of an attempt whose response repeated the credential it was
/// sent. Nothing of the response is in it, and the request is not sent
/// again (RUN-21).
pub(crate) fn credential_repeated() -> GatewayFailure {
    GatewayFailure {
        // The name has the form of a class, so the fallback is never used.
        class: Class::new(CREDENTIAL_REPEATED).unwrap_or_else(|_| Class::gateway()),
        ..fails(
            "The model gateway's response repeated the credential it was sent, and was not kept.",
            None,
        )
    }
}

/// The failure of an attempt whose response stopped at the service's limit
/// of output. The response is not complete, so it is not a message, and
/// the same request would stop at the same place, so it is not sent again
/// (AGENT-20).
pub(crate) fn output_limit() -> GatewayFailure {
    GatewayFailure {
        // The name has the form of a class, so the fallback is never used.
        class: Class::new(OUTPUT_LIMIT).unwrap_or_else(|_| Class::gateway()),
        ..fails(
            "The model's response reached the model service's limit of output before it was \
             complete.",
            None,
        )
    }
}

/// The failure of an attempt whose response the service's content filter
/// stopped.
pub(crate) fn filtered() -> GatewayFailure {
    fails(
        "The model service's content filter stopped the response.",
        None,
    )
}

/// The failure of an attempt whose response stopped before it was
/// complete for a reason the adapter does not know.
pub(crate) fn stopped(reason: &str) -> GatewayFailure {
    fails(
        "The model's response stopped before it was complete.",
        Some(format!("The model service stated the reason: {reason}")),
    )
}

/// The failure of an attempt whose response is not what its format
/// defines. Sending the request again would get the same response.
pub(crate) fn unreadable(what: impl AsRef<str>) -> GatewayFailure {
    fails(
        "The model gateway's response could not be read.",
        Some(what.as_ref().to_owned()),
    )
}

/// The failure of an attempt whose response stopped before its last event.
pub(crate) fn cut_short(what: impl AsRef<str>, wait: u64) -> GatewayFailure {
    retried(
        "The model gateway's response ended before it was complete.",
        Some(what.as_ref().to_owned()),
        wait,
    )
}

/// Whether a message of a response is the model's own, which is what every
/// format defines: its role is `assistant`, or it states none.
pub(crate) fn of_the_model(message: &Value) -> bool {
    message
        .get("role")
        .is_none_or(|role| role.is_null() || role == "assistant")
}

/// A fault of a part of the harness that an attempt read, such as a file
/// of an attachment, as the failure of the attempt.
pub(crate) fn of_fault(fault: Fault) -> GatewayFailure {
    GatewayFailure {
        class: fault.class,
        message: fault.message,
        detail: fault.detail.map(Into::into),
        retry_after_ms: None,
        usage: None,
    }
}

/// A refusal of a configuration (AGENT-6).
pub(crate) fn configuration(message: impl Into<String>, detail: Option<String>) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail,
    }
}

#[cfg(test)]
mod tests {
    use hyper::header::{HeaderName, HeaderValue};
    use serde_json::json;

    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    HeaderName::from_static(name),
                    HeaderValue::from_str(value).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn a_statement_is_read_from_an_error_member_or_from_the_payload() {
        let nested = Stated::of(&json!({ "error": {
            "type": "service_unavailable_error", "code": "server_is_overloaded",
            "message": "Our servers are overloaded." } }))
        .unwrap();
        assert_eq!(
            nested.describe(),
            "service_unavailable_error / server_is_overloaded: Our servers are overloaded."
        );
        assert!(nested.transient());
        let flat =
            Stated::of(&json!({ "type": "error", "code": "bad", "message": "No." })).unwrap();
        assert_eq!(flat.kind, None);
        assert_eq!(flat.describe(), "bad: No.");
        assert!(!flat.transient());
        // A kind or a code with no message is a statement too.
        let code = Stated::of(&json!({ "error": { "code": "bad" } })).unwrap();
        assert_eq!(code.describe(), "bad");
        let kind = Stated::of(&json!({ "error": { "type": "rate_limit_error" } })).unwrap();
        assert!(kind.transient());
        assert_eq!(Stated::of(&json!({ "error": { "message": "" } })), None);
        assert_eq!(Stated::of(&json!({ "type": "error" })), None);
    }

    #[test]
    fn a_message_alone_never_makes_a_statement_transient() {
        let stated = Stated::of(&json!({ "error": { "message": "server_error overloaded" } }));
        assert!(!stated.unwrap().transient());
    }

    #[test]
    fn the_statuses_that_are_retried_are_408_429_and_500_and_above() {
        let retried: Vec<u16> = (100..600)
            .filter(|status| status_is_retried(*status))
            .collect();
        let expected: Vec<u16> = [408, 429].into_iter().chain(500..600).collect();
        assert_eq!(retried, expected);
    }

    #[test]
    fn a_stated_wait_is_read_as_milliseconds_seconds_or_a_date() {
        assert_eq!(
            retry_after(&headers(&[("retry-after-ms", "1500")])),
            Some(1500)
        );
        assert_eq!(retry_after(&headers(&[("retry-after", "2")])), Some(2000));
        assert_eq!(retry_after(&headers(&[("retry-after", "0.25")])), Some(250));
        assert_eq!(
            retry_after(&headers(&[
                ("retry-after", "Sun, 06 Nov 1994 08:49:47 GMT"),
                ("date", "Sun, 06 Nov 1994 08:49:37 GMT"),
            ])),
            Some(10_000)
        );
        assert_eq!(
            retry_after(&headers(&[
                ("retry-after", "Sun, 06 Nov 1994 08:49:37 GMT"),
                ("date", "Mon, 07 Nov 1994 08:49:37 GMT"),
            ])),
            Some(0)
        );
    }

    #[test]
    fn a_date_out_of_range_states_no_wait() {
        for year in ["100000000000", "9223372036854775807", "-1"] {
            let stated = format!("Sun, 06 Nov {year} 08:49:47 GMT");
            let date = ("date", "Sun, 06 Nov 1994 08:49:37 GMT");
            assert_eq!(
                retry_after(&headers(&[("retry-after", stated.as_str()), date])),
                None,
                "{year}"
            );
        }
        assert_eq!(http_date("Sun, 99 Nov 1994 08:49:47 GMT"), None);
        assert_eq!(
            http_date("Sun, 06 Nov 1994 9223372036854775807:0:0 GMT"),
            None
        );
        assert!(http_date("Fri, 31 Dec 9999 23:59:59 GMT").is_some());
    }

    #[test]
    fn a_wait_that_cannot_be_read_is_absent() {
        assert_eq!(retry_after(&headers(&[])), None);
        assert_eq!(retry_after(&headers(&[("retry-after", "soon")])), None);
        assert_eq!(retry_after(&headers(&[("retry-after", "-1")])), None);
        assert_eq!(
            retry_after(&headers(&[(
                "retry-after",
                "Sun, 06 Nov 1994 08:49:47 GMT"
            )])),
            None
        );
    }

    #[test]
    fn a_date_is_counted_from_the_epoch() {
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            http_date("Tue, 15 Dec 2026 12:00:00 GMT"),
            Some(1_797_336_000)
        );
        assert_eq!(
            http_date("Tue, 29 Feb 2028 00:00:00 GMT"),
            Some(1_835_395_200)
        );
    }
}
