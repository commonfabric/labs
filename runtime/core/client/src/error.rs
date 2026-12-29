//! Classifies service failures while preserving the CLI's structured replies.

use crate::{Failure, json};
use commonfabric_core_ir::plan::UnavailableReason;
use std::io;

/// Result of a service operation. A committed or rejected verb has a normal outcome.
pub type ClientResult<T> = std::result::Result<T, ClientError>;

/// Failures before a normal protocol outcome is available.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("Deployment unreachable: {0}")]
    Unreachable(String),
    #[error("Client operation timed out")]
    Timeout,
    #[error("{message}")]
    Refused {
        class: Option<String>,
        message: String,
    },
    #[error("{0}")]
    NotFound(String),
    #[error("List unavailable: {}", format!("{:?}", .0).to_lowercase())]
    Unavailable(UnavailableReason),
    /// The deployment asked for the request again later: the space is
    /// moving, waking or over a quota. The client retries for itself
    /// first, as its [`BusyRetry`](crate::BusyRetry) policy allows.
    #[error("{message}")]
    Busy {
        retry_after_ms: Option<u32>,
        message: String,
    },
    /// The caller read a subscription too slowly and missed deliveries. The
    /// connection is unaffected, and a new subscription starts afresh.
    #[error("Subscription queue overflow")]
    SubscriptionOverflow,
    #[error("Event ID already journaled. Use outcome or replay. ({0})")]
    JournalAlreadyUsed(String),
    #[error("Unknown journal event {0}")]
    JournalUnknown(String),
    /// The event has no recorded outcome, so its entry has to stay.
    #[error("Event {0} is pending. Query its outcome first.")]
    JournalPending(String),
    #[error("Journal error: {0}")]
    Journal(String),
    #[error("{0}")]
    Usage(String),
    #[error("Protocol error: {0}")]
    Protocol(String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0}")]
    Other(String),
}

impl ClientError {
    /// Converts errors returned by the JSON and labeled client APIs.
    pub fn classify(error: Box<dyn std::error::Error + Send + Sync>) -> Self {
        let error = match error.downcast::<Self>() {
            Ok(e) => return *e,
            Err(e) => e,
        };
        if let Some(Failure(reply)) = error.downcast_ref() {
            let class = reply["class"]
                .as_str()
                .or_else(|| reply["reason"].as_str())
                .map(str::to_owned);
            let message = reply["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| reply.to_string());
            return match reply["status"].as_str() {
                Some("closing") => Self::Unreachable(
                    reply["reason"]
                        .as_str()
                        .map(str::to_owned)
                        .or(class)
                        .unwrap_or(message),
                ),
                Some("usage") => Self::Usage(message),
                Some("busy") => Self::Busy {
                    retry_after_ms: reply["retry_after_ms"]
                        .as_u64()
                        .map(|ms| u32::try_from(ms).unwrap_or(u32::MAX)),
                    message,
                },
                Some("not-found") => Self::NotFound(message),
                _ if class.as_deref() == Some("not-found") => Self::NotFound(message),
                _ => Self::Refused { class, message },
            };
        }
        if matches!(
            error.downcast_ref(),
            Some(commonfabric_core_identity::IdentityError::InvalidDelegation)
        ) {
            return Self::Refused {
                class: Some("authority".into()),
                message: error.to_string(),
            };
        }
        if error.is::<tokio::time::error::Elapsed>() {
            return Self::Timeout;
        }
        if error.is::<tokio_tungstenite::tungstenite::Error>()
            || error.is::<hyper::Error>()
            || error.is::<tokio::sync::oneshot::error::RecvError>()
        {
            return Self::Unreachable(error.to_string());
        }
        if let Some(e) = error.downcast_ref::<io::Error>() {
            return match e.kind() {
                io::ErrorKind::TimedOut => Self::Timeout,
                kind if is_transport_kind(kind) => Self::Unreachable(e.to_string()),
                _ => Self::Io(*error.downcast().unwrap()),
            };
        }
        Self::Protocol(error.to_string())
    }

    /// The refusal of a request with the number of an answer that this client
    /// does not know (CONN-28).
    pub(crate) fn unknown_answer(number: u8) -> Failure {
        Failure(json!({"status":"refused","class":"unknown","number":number}))
    }

    /// The number of the unknown answer that refused a request. The server can
    /// mean anything by it, so a client does not ask again by itself.
    pub fn unknown_number(error: &(dyn std::error::Error + Send + Sync + 'static)) -> Option<u8> {
        let Failure(reply) = error.downcast_ref()?;
        if reply["status"] != "refused" || reply["class"] != "unknown" {
            return None;
        }
        reply["number"].as_u64()?.try_into().ok()
    }

    /// Whether an error from the JSON and labeled client APIs leaves the
    /// connection unusable or in doubt: a transport failure, an exceeded
    /// deadline, or a server that is closing.
    pub fn is_lost_connection(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
        if let Some(Failure(reply)) = error.downcast_ref() {
            return reply["status"] == "closing";
        }
        if let Some(error) = error.downcast_ref::<Self>() {
            return error.is_unreachable() || error.is_timeout();
        }
        if let Some(error) = error.downcast_ref::<io::Error>() {
            return is_transport_kind(error.kind());
        }
        error.is::<tokio::time::error::Elapsed>()
            || error.is::<tokio_tungstenite::tungstenite::Error>()
            || error.is::<hyper::Error>()
            || error.is::<tokio::sync::oneshot::error::RecvError>()
    }

    /// Reports a transport failure.
    pub fn is_unreachable(&self) -> bool {
        matches!(self, Self::Unreachable(_))
    }

    /// Reports a deadline exceeded.
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout)
    }

    /// Includes targets hidden by access restrictions.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound(_))
    }

    /// Reports a duplicate local event ID.
    pub fn is_journal_conflict(&self) -> bool {
        matches!(self, Self::JournalAlreadyUsed(_))
    }

    /// Reports a refusal from the deployment.
    pub fn is_refused(&self) -> bool {
        matches!(self, Self::Refused { .. })
    }

    /// Reports a request to try again later.
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Busy { .. })
    }

    /// How long a busy deployment asked the client to wait.
    pub fn retry_after_ms(&self) -> Option<u32> {
        match self {
            Self::Busy { retry_after_ms, .. } => *retry_after_ms,
            _ => None,
        }
    }
}

fn is_transport_kind(kind: io::ErrorKind) -> bool {
    use io::ErrorKind::*;
    matches!(
        kind,
        TimedOut
            | ConnectionAborted
            | ConnectionRefused
            | ConnectionReset
            | BrokenPipe
            | UnexpectedEof
            | NotConnected
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn refusal_preserves_the_reason_without_parsing_the_message() {
        for reason in ["authentication", "expired", "authority", "unavailable"] {
            let reply = json!({"status":"refused","reason":reason,"message":"Session refused"});
            let error = ClientError::classify(Failure(reply).into());
            assert!(
                matches!(error, ClientError::Refused { class: Some(class), .. } if class == reason)
            );
        }
    }

    #[test]
    fn busy_keeps_the_requested_delay() {
        for (reply, expected) in [
            (json!({"status":"busy","retry_after_ms":250}), Some(250)),
            (json!({"status":"busy","retry_after_ms":0}), Some(0)),
            (json!({"status":"busy"}), None),
            (
                json!({"status":"busy","retry_after_ms":u64::MAX}),
                Some(u32::MAX),
            ),
        ] {
            let error = ClientError::classify(Failure(reply).into());
            assert!(error.is_busy() && !error.is_refused(), "{error:?}");
            assert_eq!(error.retry_after_ms(), expected);
        }
        let refused = ClientError::classify(Failure(json!({"status":"refused"})).into());
        assert!(!refused.is_busy());
        assert_eq!(refused.retry_after_ms(), None);
    }

    #[test]
    fn expired_delegation_at_challenge_is_an_authority_refusal() {
        let error = ClientError::classify(
            commonfabric_core_identity::IdentityError::InvalidDelegation.into(),
        );
        assert!(
            matches!(error, ClientError::Refused { class: Some(class), .. } if class == "authority")
        );
    }

    #[test]
    fn closing_reports_the_lease_failure_reason() {
        for (field, expected) in [
            ("reason", "restart"),
            ("reason", "expired"),
            ("class", "shutdown"),
        ] {
            let reply = json!({"status":"closing", (field):expected});
            let error = ClientError::classify(Failure(reply).into());
            assert!(matches!(error, ClientError::Unreachable(reason) if reason == expected));
        }
    }
}
