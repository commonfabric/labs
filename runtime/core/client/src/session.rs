//! Discovery and signed leases share a deployment authority and TLS roots.

use std::{sync::Arc, time::Duration};

use commonfabric_core_abi::session::{ClientKind, Control, Limits, Open};
use commonfabric_core_address::Authority;
use commonfabric_core_identity::{
    Delegation, MlDsa65Did, Scope, SigningKey, verify_chain, verify_principal_signature,
};
use commonfabric_core_server::{
    auth::PROTOCOL,
    lifecycle::{description_bytes, open_bytes, renew_bytes, welcome_bytes},
    protocol::{Refusal, ServerMessage},
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

use crate::{Failure, Id, Journal, Json, Result, json, now, random, usage};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const TIMEOUT: Duration = Duration::from_secs(60);

/// Key and ordered authority statements for one session.
pub struct Credentials {
    pub signer: SigningKey,
    pub chain: Vec<Delegation>,
    pub scope: Option<Scope>,
    pub deployment: Option<MlDsa65Did>,
}

/// Holds a single active request or subscription and its renewal state.
pub struct Client {
    socket: Socket,
    pub(crate) credentials: Arc<Credentials>,
    pub(crate) endpoint: String,
    pub(crate) journal: Journal,
    pub(crate) authority: Authority,
    pub(crate) deployment: MlDsa65Did,
    pub(crate) principal: MlDsa65Did,
    pub(crate) branch: Option<u64>,
    token: Id,
    nonce: [u8; 16],
    renew_at: u64,
    expires: u64,
    renewing: bool,
    sequence: u64,
    pub retry_window_ms: u64,
    pub limits: Limits,
}

async fn discover(authority: &str, tls: bool) -> Result<Json> {
    let host = authority.parse::<hyper::http::uri::Authority>()?;
    let name = host.host().trim_matches(['[', ']']);
    let tcp =
        TcpStream::connect((name, host.port_u16().unwrap_or(if tls { 443 } else { 80 }))).await?;
    let stream = if tls {
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[expect(
            deprecated,
            reason = "Use the same ring provider as the WebSocket transport"
        )]
        let config = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        MaybeTlsStream::Rustls(
            TlsConnector::from(Arc::new(config))
                .connect(name.to_owned().try_into()?, tcp)
                .await?,
        )
    } else {
        MaybeTlsStream::Plain(tcp)
    };
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let response = sender
        .send_request(
            Request::get("/.well-known/cf-server")
                .header("host", authority)
                .body(Empty::<Bytes>::new())?,
        )
        .await?;
    if !response.status().is_success() {
        return Err(format!("Discovery failed with {}", response.status()).into());
    }
    let bytes = Limited::new(response.into_body(), 1024 * 1024)
        .collect()
        .await?
        .to_bytes();
    let mut body: Json = serde_json::from_slice(&bytes)?;
    let signature = body
        .as_object_mut()
        .and_then(|m| m.remove("signature"))
        .ok_or("Unsigned description")?;
    verify_principal_signature(
        body["identity"].as_str().ok_or("Missing identity")?,
        &description_bytes(authority, &body),
        &hex::decode(signature.as_str().ok_or("Missing signature")?)?,
    )?;
    Ok(body)
}

async fn binary(socket: &mut Socket) -> Result<Vec<u8>> {
    loop {
        match socket
            .next()
            .await
            .ok_or(std::io::ErrorKind::UnexpectedEof)
            .map_err(std::io::Error::from)??
        {
            Message::Binary(bytes) => return Ok(bytes.to_vec()),
            Message::Ping(_) => socket.flush().await?,
            Message::Pong(_) => (),
            Message::Close(_) => {
                return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted).into());
            }
            _ => return Err("Expected binary session message".into()),
        }
    }
}

fn control(bytes: &[u8]) -> Result<Option<Control>> {
    match Control::decode(bytes) {
        Some(Control::Refused {
            reason,
            features,
            retry_after_ms,
        }) => Err(Failure(json!({
            "status": "refused", "reason": reason, "features": features,
            "retry_after_ms": retry_after_ms
        }))
        .into()),
        Some(Control::Closing {
            reason,
            retry_after_ms,
        }) => Err(Failure(json!({
            "status": "closing", "reason": reason, "retry_after_ms": retry_after_ms
        }))
        .into()),
        other => Ok(other),
    }
}

impl Client {
    /// Discovers a signed description before presenting any credentials.
    pub async fn connect(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
    ) -> Result<Self> {
        timeout(TIMEOUT, Self::open(endpoint, credentials, journal, branch)).await?
    }

    async fn open(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
    ) -> Result<Self> {
        let uri: Uri = endpoint
            .parse()
            .map_err(|_| usage("Expected a WebSocket origin"))?;
        let scheme = uri
            .scheme_str()
            .filter(|s| matches!(*s, "ws" | "wss"))
            .ok_or_else(|| usage("Expected ws or wss"))?;
        let host = uri
            .authority()
            .filter(|a| {
                !a.as_str().contains('@')
                    && matches!(uri.path(), "" | "/" | "/ws")
                    && uri.query().is_none()
            })
            .ok_or_else(|| usage("Expected a WebSocket origin"))?;
        let authority = Authority::new(host.host(), host.port_u16())?;
        let host = host.as_str();
        let body = discover(host, scheme == "wss").await?;
        let deployment: MlDsa65Did = body["identity"]
            .as_str()
            .ok_or("No deployment identity")?
            .parse()?;
        if credentials
            .deployment
            .as_ref()
            .is_some_and(|d| d != &deployment)
        {
            return Err("Deployment identity mismatch".into());
        }
        let path = body["socket"]
            .as_str()
            .filter(|p| p.starts_with('/') && !p.starts_with("//"))
            .ok_or("Expected same-origin socket path")?;
        let mut request = format!("{scheme}://{host}{path}").into_client_request()?;
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse()?);
        let (mut socket, response) = connect_async(request).await?;
        if response
            .headers()
            .get("sec-websocket-protocol")
            .is_none_or(|h| h != PROTOCOL)
        {
            return Err("Row protocol missing".into());
        }
        let Some(Control::Challenge {
            nonce,
            identity,
            time,
            ..
        }) = control(&binary(&mut socket).await?)?
        else {
            return Err("Expected challenge".into());
        };
        if identity != deployment.as_str() {
            return Err("Challenge identity mismatch".into());
        }
        let key = &credentials.signer;
        let actor = verify_chain(
            &credentials.chain,
            key.did(),
            credentials.scope.as_ref(),
            time,
            |_| false,
        )?;
        let client_nonce = random()?;
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            understands: vec!["base".into()],
            requires: vec!["base".into()],
            client_nonce,
            signing_key: key.did().to_string(),
            signature: key.try_sign(&open_bytes(&nonce, &identity, host))?.to_vec(),
            chain: credentials
                .chain
                .iter()
                .map(Delegation::encode)
                .collect::<std::result::Result<_, _>>()?,
            scope: credentials.scope.as_ref().map(Scope::encode).transpose()?,
            client: None,
        });
        socket
            .send(Message::Binary(open.encode().ok_or("Invalid open")?.into()))
            .await?;
        let Some(Control::Welcome {
            principal,
            expires,
            renewal_nonce,
            retry_window_ms,
            limits,
            token,
            server_signature,
        }) = control(&binary(&mut socket).await?)?
        else {
            return Err("Expected welcome".into());
        };
        verify_principal_signature(
            &identity,
            &welcome_bytes(&client_nonce, &principal),
            &server_signature,
        )?;
        if principal != actor.principal.as_str() || expires <= time {
            return Err("Invalid session principal or expiry".into());
        }
        Ok(Self {
            socket,
            credentials,
            endpoint: endpoint.into(),
            journal,
            authority,
            deployment,
            principal: actor.principal,
            branch,
            token,
            nonce: renewal_nonce,
            renew_at: time.midpoint(expires),
            expires,
            renewing: false,
            sequence: 0,
            retry_window_ms,
            limits,
        })
    }

    pub fn principal(&self) -> &MlDsa65Did {
        &self.principal
    }

    /// Bearer credential for this lease's same-deployment HTTP headers.
    pub fn token(&self) -> &Id {
        &self.token
    }

    pub(crate) fn sequence(&mut self, seq: u64) -> Result<()> {
        if seq != self.sequence + 1 {
            return Err("Out-of-order session delivery".into());
        }
        self.sequence = seq;
        Ok(())
    }

    pub(crate) async fn send(&mut self, bytes: Vec<u8>) -> Result<()> {
        if bytes.len() > self.limits.message as usize {
            return Err(usage("Request exceeds deployment limit").into());
        }
        timeout(TIMEOUT, self.socket.send(Message::Binary(bytes.into()))).await??;
        Ok(())
    }

    pub(crate) async fn exchange(&mut self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        self.send(bytes).await?;
        timeout(TIMEOUT, self.receive()).await?
    }

    /// Renews idle subscriptions without assuming renewals precede pending replies.
    pub(crate) async fn receive(&mut self) -> Result<Vec<u8>> {
        loop {
            let wait = if self.renewing {
                self.expires
            } else {
                self.renew_at
            };
            let bytes = tokio::select! {
                reply = binary(&mut self.socket) => reply?,
                _ = sleep(Duration::from_millis(wait.saturating_sub(now()))) => {
                    if self.renewing || now()>=self.expires {return Err("Lease expired".into());}
                    let signature = self.credentials.signer.try_sign(&renew_bytes(&self.nonce))?.to_vec();
                    self.send(Control::Renew{signature}.encode().ok_or("Invalid renewal")?).await?;
                    self.renewing=true;
                    continue
                }
            };
            match control(&bytes)? {
                Some(Control::Renewed {
                    expires,
                    renewal_nonce,
                }) if self.renewing && expires > now() => {
                    self.nonce = renewal_nonce;
                    self.renew_at = if expires <= self.expires {
                        expires
                    } else {
                        now().midpoint(expires)
                    };
                    self.expires = expires;
                    self.renewing = false;
                }
                Some(_) => return Err("Unexpected control message".into()),
                None => {
                    if let Ok(ServerMessage::Refusal(m)) = ServerMessage::decode(&bytes) {
                        self.sequence(m.seq)?;
                        let detail = match m.reason {
                            Refusal::Busy { retry_after_ms } => {
                                json!({"status":"busy","retry_after_ms":retry_after_ms})
                            }
                            Refusal::NotFound => json!({"status":"refused","class":"not-found"}),
                            Refusal::Refused => json!({"status":"refused"}),
                        };
                        return Err(Failure(detail).into());
                    }
                    return Ok(bytes);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_abi::session::Closing;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::protocol::Role;

    #[tokio::test]
    async fn idle_lease_signs_the_current_nonce_and_reports_closing() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let tcp = TcpStream::connect(listener.local_addr()?).await?;
        let (peer, _) = listener.accept().await?;
        let socket =
            WebSocketStream::from_raw_socket(MaybeTlsStream::Plain(tcp), Role::Client, None).await;
        let mut server =
            WebSocketStream::from_raw_socket(MaybeTlsStream::Plain(peer), Role::Server, None).await;
        let signer = SigningKey::from_seed(&[1; 32]);
        let principal = signer.did().clone();
        let mut client = Client {
            socket,
            credentials: Arc::new(Credentials {
                signer,
                chain: vec![],
                scope: None,
                deployment: None,
            }),
            endpoint: String::new(),
            journal: Journal(Default::default()),
            authority: Authority::new("localhost", None)?,
            deployment: SigningKey::from_seed(&[2; 32]).did().clone(),
            principal: principal.clone(),
            branch: None,
            token: [3; 32],
            nonce: [4; 16],
            renew_at: 0,
            expires: now() + 60_000,
            renewing: false,
            sequence: 0,
            retry_window_ms: 60_000,
            limits: Limits {
                message: 65536,
                window: 100,
                events_per_second: 1,
            },
        };
        let expires = now() + 120_000;
        let respond = async {
            let Some(Control::Renew { signature }) = control(&binary(&mut server).await?)? else {
                return Err("Expected signed renewal".into());
            };
            verify_principal_signature(principal.as_str(), &renew_bytes(&[4; 16]), &signature)?;
            for message in [
                Control::Renewed {
                    expires,
                    renewal_nonce: [5; 16],
                },
                Control::Closing {
                    reason: Closing::Restart,
                    retry_after_ms: Some(25),
                },
            ] {
                server
                    .send(Message::Binary(message.encode().unwrap().into()))
                    .await?;
            }
            Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
        };
        let (response, received) = timeout(Duration::from_secs(5), async {
            tokio::join!(respond, client.receive())
        })
        .await?;
        response?;
        let status = received.unwrap_err().downcast::<Failure>().unwrap().0;
        assert_eq!(status["status"], "closing");
        assert_eq!(status["retry_after_ms"], 25);
        assert_eq!(client.token(), &[3; 32]);
        assert_eq!(client.nonce, [5; 16]);
        assert_eq!(client.expires, expires);
        assert!(!client.renewing);
        Ok(())
    }
}
