//! A scripted sign-in service for the kit's loopback gateways (AGENT-17,
//! AGENT-22). Its requests are separate from the model attempts (HTEST-9).

use std::{
    io,
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};

use crate::http::{Bind, Reply, Request, Response, Server};

/// A token in the form of a JWT whose claims name `account`. It is made up
/// and signed by nobody.
fn token(account: &str, mark: &str) -> String {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    let claims = json!({
        "https://api.openai.com/auth": { "chatgpt_account_id": account },
        "mark": mark,
    });
    format!(
        "{}.{}.made-up-signature-{mark}",
        URL_SAFE_NO_PAD.encode("{\"alg\":\"none\"}"),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

/// The body of a token response of a sign-in service.
pub fn tokens(account: &str, mark: &str, expires_in: u64) -> Value {
    json!({
        "access_token": token(account, &format!("access-{mark}")),
        "refresh_token": format!("made-up-refresh-{mark}"),
        "id_token": token(account, &format!("identity-{mark}")),
        "expires_in": expires_in,
    })
}

/// A token endpoint with one reply per renewal. A missing reply drops
/// the connection before the service sends any headers.
pub struct TokenEndpoint {
    server: Server,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl TokenEndpoint {
    /// Starts the service at an origin of its own.
    pub fn start(replies: Vec<Option<Response>>) -> io::Result<Self> {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let server = Server::start(
            Bind::Loopback,
            Arc::new(move |request: Request| {
                let renewal = request.method == "POST" && request.target == "/oauth/token";
                let mut seen = received.lock().unwrap();
                let index = seen.len();
                seen.push(request);
                if !renewal {
                    return Reply::Respond(Response::empty(404));
                }
                match replies.get(index) {
                    Some(Some(response)) => Reply::Respond(response.clone()),
                    Some(None) => Reply::Drop,
                    None => Reply::Respond(Response::empty(400)),
                }
            }),
        )?;
        Ok(Self { server, requests })
    }

    /// The issuer the kit's credential and gateway entry name.
    pub fn url(&self) -> String {
        self.server.address().url().unwrap()
    }

    /// Every request, including unexpected ones, in arrival order.
    pub fn recorded(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}
