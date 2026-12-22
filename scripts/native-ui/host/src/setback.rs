//! Tells a server that cannot answer now from one that refuses the reader.

use super::*;
use commonfabric_core_client::Failure;

/// What a failure to connect means for the session and the stored views.
#[derive(Debug, PartialEq)]
pub(super) enum Setback {
    /// The server did not answer, or asked the client to wait this long.
    Wait(Duration),
    /// The server refused the reader, so the stored views end (REPLICA-40).
    Refused,
    /// This client cannot use the server. Stored views keep their deadlines.
    Ended,
}

/// The longest wait that the host takes from a server.
const LONGEST: Duration = Duration::from_secs(300);

impl Setback {
    pub(super) fn of(error: Box<dyn std::error::Error + Send + Sync>) -> (Self, ClientError) {
        let reply = error
            .downcast_ref::<Failure>()
            .map_or(J::Null, |f| f.0.clone());
        let after = Duration::from_millis(reply["retry_after_ms"].as_u64().unwrap_or(0));
        let error = ClientError::classify(error);
        let class = match &error {
            ClientError::Refused { class, .. } => class.as_deref(),
            _ => None,
        };
        let setback = match reply["reason"].as_str().or(class) {
            Some("authentication" | "authority" | "features") => Self::Refused,
            Some("unavailable") => Self::Wait(after.min(LONGEST)),
            _ if Replica::transient_read(&error) => Self::Wait(after.min(LONGEST)),
            _ => Self::Ended,
        };
        (setback, error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn only_a_refusal_of_the_reader_ends_the_stored_views() {
        let reply = |status: &str, reason: &str| {
            Setback::of(
                Failure(json!({"status":status,"reason":reason,"retry_after_ms":7000})).into(),
            )
            .0
        };
        let wait = Setback::Wait(Duration::from_secs(7));
        assert_eq!(reply("refused", "unavailable"), wait);
        assert_eq!(reply("closing", "restart"), wait);
        assert_eq!(reply("busy", ""), wait);
        for reason in ["authentication", "authority", "features"] {
            assert_eq!(reply("refused", reason), Setback::Refused);
            assert_eq!(reply("closing", reason), Setback::Refused);
        }
        assert_eq!(reply("refused", "update-required"), Setback::Ended);
        let failure = |error: ClientError| Setback::of(error.into()).0;
        let now = Setback::Wait(Duration::ZERO);
        assert_eq!(failure(ClientError::Timeout), now);
        assert_eq!(
            failure(ClientError::NotFound(String::new())),
            Setback::Ended
        );
        assert_eq!(
            failure(ClientError::Protocol(String::new())),
            Setback::Ended
        );
    }

    /// A proxy answers with 503 while the server behind it restarts.
    #[tokio::test(flavor = "current_thread")]
    async fn a_failing_server_costs_no_stored_view_and_is_tried_again() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let proxy = TcpListener::bind("127.0.0.1:0")?;
        let env = json!({
            "CF_SERVER":format!("ws://{}", proxy.local_addr()?), "CF_JOURNAL":"journal",
        });
        let (report, mut requests) = channel::channel(2);
        thread::spawn(move || {
            for connection in proxy.incoming() {
                let mut stream = connection.unwrap();
                let mut head = BufReader::new(stream.try_clone().unwrap()).lines();
                while head.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let reply = "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n";
                stream.write_all(reply.as_bytes()).unwrap();
                if report.blocking_send(()).is_err() {
                    return;
                }
            }
        });
        let credentials = Arc::new(Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            deployment: Some(SigningKey::from_seed(&[2; 32]).did().clone()),
            chain: vec![],
            scope: None,
        });
        let storage = Retention {
            store: Replica::open(dir.path(), &credentials, None, [3; 32], 65536)?,
            end: tokio::sync::watch::Sender::new(None),
        };
        let (connected, _lease) = tokio::sync::watch::channel(None);
        let connection = maintain(
            dir.path(),
            &env,
            credentials,
            Some(storage.clone()),
            connected,
        );
        let twice = async {
            requests.recv().await;
            requests.recv().await;
        };
        tokio::select! {
            result = connection => panic!("The session ended: {result:?}"),
            () = twice => (),
        }
        assert!(!storage.store.is_invalid());
        Ok(())
    }
}
