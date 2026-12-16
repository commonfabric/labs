//! Loopback pattern index for T-TOOL-17. Verify the bytes received from
//! the binary independently of the provider, before running the script.

use std::{
    io,
    sync::{Arc, Mutex, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

use crate::http::{Address, Bind, Reply, Request, Response, Server};

/// A scripted index bound to one agent, recording even refused requests.
pub struct PatternIndex {
    server: Server,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl PatternIndex {
    /// Starts the index. Only authenticated requests reach `respond`.
    pub fn start(
        agent: impl Into<String>,
        verify: impl Fn(&[u8], &[u8]) -> bool + Send + Sync + 'static,
        respond: impl Fn(Value) -> Response + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let agent = agent.into();
        let requests = Arc::new(Mutex::new(vec![]));
        let received = requests.clone();
        let url = Arc::new(OnceLock::<String>::new());
        let endpoint = url.clone();
        let server = Server::start(
            Bind::Loopback,
            Arc::new(move |request: Request| {
                received.lock().unwrap().push(request.clone());
                let Some(endpoint) = endpoint.get() else {
                    return Reply::Respond(Response::empty(503));
                };
                let mut payload =
                    format!("commonfabric/pattern-index/v1\nPOST\n{endpoint}\n").into_bytes();
                payload.extend_from_slice(&request.body);
                let proof = request
                    .header("x-signature")
                    .and_then(|header| STANDARD.decode(header).ok());
                if request.method != "POST"
                    || request.target != "/index"
                    || request.header("x-agent") != Some(agent.as_str())
                    || !proof.is_some_and(|p| verify(&payload, &p))
                {
                    return Reply::Respond(Response::empty(401));
                }
                Reply::Respond(
                    serde_json::from_slice(&request.body)
                        .map(&respond)
                        .unwrap_or_else(|_| Response::empty(400)),
                )
            }),
        )?;
        let index = Self { server, requests };
        url.set(index.url()).unwrap();
        Ok(index)
    }

    /// The address for sending a deliberately invalid request.
    pub fn address(&self) -> &Address {
        self.server.address()
    }

    /// The full endpoint the agent signs.
    pub fn url(&self) -> String {
        format!("{}/index", self.address().url().unwrap())
    }

    /// The requests in arrival order.
    pub fn recorded(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}
