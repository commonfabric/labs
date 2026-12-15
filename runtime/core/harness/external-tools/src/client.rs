//! The HTTP client of the tool endpoint protocol: one request on one
//! connection to a Unix socket or a loopback address (TOOL-40, TOOL-41).
//!
//! A connection is opened for each request and closed when the request's
//! future is dropped, so a call that is canceled holds no connection. The
//! client follows no redirect: a status in the 300s is returned as it is, so
//! the secret is sent to the address of the profile's entry and to no other.

use std::{future::Future, net::SocketAddr, path::PathBuf, time::Duration};

use harness_records::{
    ENDPOINT_SECRET_HEADER, ENDPOINT_SECRET_SCHEME, EndpointAddress, SecretValue,
};
use http_body_util::{BodyExt, Full};
use hyper::{
    Request,
    body::{Bytes, Incoming},
    client::conn::http1,
    header::{CONNECTION, CONTENT_TYPE, HOST, HeaderValue},
};
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, UnixStream},
};

/// A secret shorter than this is a placeholder, and a response is not
/// searched for it, as RUN-21 says of a credential.
const SECRET_MIN_BYTES: usize = 16;

/// Where an endpoint listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Address {
    Loopback(SocketAddr),
    Unix(PathBuf),
}

impl Address {
    /// Reads the address of a profile's entry. One that is neither an
    /// absolute path of a Unix socket nor a loopback address with a port is
    /// refused (TOOL-41). A host is written as a number and never as a name,
    /// so no resolver decides where the secret goes.
    pub(crate) fn parse(stated: &EndpointAddress) -> Result<Self, &'static str> {
        match stated {
            EndpointAddress::Unix(path) => {
                let path = PathBuf::from(path);
                if path.is_absolute() {
                    Ok(Self::Unix(path))
                } else {
                    Err("The path of the endpoint's Unix socket is not absolute.")
                }
            }
            EndpointAddress::Loopback(text) => {
                let address: SocketAddr = text
                    .parse()
                    .map_err(|_| "The endpoint's address is not a loopback address with a port.")?;
                if address.ip().is_loopback() && address.port() != 0 {
                    Ok(Self::Loopback(address))
                } else {
                    Err("The endpoint's address is not a loopback address with a port.")
                }
            }
        }
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Loopback(address) => write!(formatter, "{address}"),
            Self::Unix(path) => write!(formatter, "{}", path.display()),
        }
    }
}

/// Why a request got no response that can be read. No variant holds the
/// secret.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClientError {
    /// The connection could not be made, or ended before the response did.
    Broken(String),
    /// The endpoint did not respond within the request's bound.
    Late,
    /// The response is larger than the bound on a body.
    TooLarge,
    /// The response holds the endpoint's secret.
    SecretRepeated,
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Broken(detail) => write!(formatter, "the connection failed: {detail}"),
            Self::Late => formatter.write_str("the endpoint did not respond in time"),
            Self::TooLarge => formatter.write_str("the response is larger than its bound"),
            Self::SecretRepeated => formatter.write_str("the response repeats the secret"),
        }
    }
}

/// A response, read whole.
#[derive(Debug)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Sends requests to one endpoint.
#[derive(Clone)]
pub(crate) struct Client {
    address: Address,
    authorization: HeaderValue,
    secret: Vec<u8>,
    connect: Duration,
    body_bytes: usize,
}

impl Client {
    pub(crate) fn new(
        address: Address,
        secret: &SecretValue,
        connect: Duration,
        body_bytes: usize,
    ) -> Result<Self, &'static str> {
        if secret.value.is_empty() {
            return Err("The endpoint's entry states an empty secret.");
        }
        let mut authorization =
            HeaderValue::from_str(&format!("{ENDPOINT_SECRET_SCHEME} {}", secret.value))
                .map_err(|_| "The endpoint's secret cannot be sent in a header.")?;
        authorization.set_sensitive(true);
        Ok(Self {
            address,
            authorization,
            secret: secret.value.clone().into_bytes(),
            connect,
            body_bytes,
        })
    }

    pub(crate) fn address(&self) -> &Address {
        &self.address
    }

    async fn open(&self) -> std::io::Result<Box<dyn Io>> {
        Ok(match &self.address {
            Address::Loopback(address) => {
                let stream = TcpStream::connect(address).await?;
                // A request is written whole, so nothing is gained by
                // delaying small writes.
                stream.set_nodelay(true)?;
                Box::new(stream)
            }
            Address::Unix(path) => Box::new(UnixStream::connect(path).await?),
        })
    }

    /// Sends one request and reads its response whole. The response has to
    /// be complete within `within`.
    pub(crate) async fn send(
        &self,
        method: &'static str,
        path: &str,
        body: Option<Vec<u8>>,
        within: Duration,
    ) -> Result<Reply, ClientError> {
        tokio::time::timeout(within, self.exchange(method, path, body))
            .await
            .map_err(|_| ClientError::Late)?
    }

    async fn exchange(
        &self,
        method: &'static str,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Reply, ClientError> {
        let broken = |error: &dyn std::fmt::Display| ClientError::Broken(error.to_string());
        let host = match &self.address {
            Address::Loopback(address) => address.to_string(),
            Address::Unix(_) => "localhost".into(),
        };
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, host)
            .header(CONNECTION, "close")
            .header(ENDPOINT_SECRET_HEADER, self.authorization.clone());
        if body.is_some() {
            request = request.header(CONTENT_TYPE, "application/json");
        }
        let request = request
            .body(Full::new(Bytes::from(body.unwrap_or_default())))
            .map_err(|error| broken(&error))?;

        let io = tokio::time::timeout(self.connect, self.open())
            .await
            .map_err(|_| ClientError::Broken("the connection was not made in time".into()))?
            .map_err(|error| broken(&error))?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(io))
            .await
            .map_err(|error| broken(&error))?;
        let exchange = async {
            let response = sender
                .send_request(request)
                .await
                .map_err(|error| broken(&error))?;
            let status = response.status().as_u16();
            let body = self.read(response.into_body()).await?;
            Ok(Reply { status, body })
        };
        let reply = alongside(connection, exchange).await?;
        let repeats = self.secret.len() >= SECRET_MIN_BYTES
            && reply
                .body
                .windows(self.secret.len())
                .any(|window| window == self.secret);
        if repeats {
            return Err(ClientError::SecretRepeated);
        }
        Ok(reply)
    }

    async fn read(&self, mut incoming: Incoming) -> Result<Vec<u8>, ClientError> {
        let mut body = Vec::new();
        while let Some(frame) = incoming.frame().await {
            let frame = frame.map_err(|error| ClientError::Broken(error.to_string()))?;
            if let Ok(data) = frame.into_data() {
                if body.len() + data.len() > self.body_bytes {
                    return Err(ClientError::TooLarge);
                }
                body.extend_from_slice(&data);
            }
        }
        Ok(body)
    }
}

/// Runs `work` while `connection` carries its bytes. Both are dropped
/// together, which closes the connection.
async fn alongside<T>(connection: impl Future, work: impl Future<Output = T>) -> T {
    tokio::pin!(connection, work);
    let mut open = true;
    loop {
        tokio::select! {
            biased;
            output = &mut work => return output,
            _ = &mut connection, if open => open = false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_41_an_address_is_an_absolute_socket_path_or_a_loopback_address_with_a_port() {
        let loopback = |text: &str| Address::parse(&EndpointAddress::Loopback(text.into()));
        assert!(loopback("127.0.0.1:7801").is_ok());
        assert!(loopback("127.9.9.9:1").is_ok());
        assert!(loopback("[::1]:7801").is_ok());
        for refused in [
            "127.0.0.1",
            "127.0.0.1:0",
            "0.0.0.0:7801",
            "10.0.0.1:7801",
            "[::]:7801",
            "[::ffff:10.0.0.1]:7801",
            "localhost:7801",
            "endpoint.example:7801",
            "http://127.0.0.1:7801",
            "",
        ] {
            assert!(loopback(refused).is_err(), "{refused}");
        }
        let unix = |text: &str| Address::parse(&EndpointAddress::Unix(text.into()));
        assert!(unix("/run/endpoint.sock").is_ok());
        assert!(unix("endpoint.sock").is_err());
    }

    #[test]
    fn a_secret_that_is_empty_or_that_no_header_can_hold_is_refused() {
        for value in ["", "one\r\nHost: other", "line\n"] {
            let client = Client::new(
                Address::Unix("/run/endpoint.sock".into()),
                &SecretValue {
                    value: value.into(),
                },
                Duration::from_secs(1),
                1,
            );
            assert!(client.is_err(), "{value:?}");
        }
    }
}
