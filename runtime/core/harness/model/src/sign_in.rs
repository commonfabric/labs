//! The sign-in of the Codex adapter: getting tokens through a browser or a
//! device code, and renewing them (AGENT-22, RUN-21).
//!
//! The requests go to the sign-in service an entry of the configuration
//! names, and to no other address. No error of this module holds text the
//! service wrote other than the code of a refusal, so a token the service
//! repeats in a response reaches no log line and no record.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpListener,
};

use crate::{
    http::{Client, Header, HttpError, Target},
    secret::Secret,
};

const AUTHORIZE_PATH: &str = "/oauth/authorize";
const TOKEN_PATH: &str = "/oauth/token";
const DEVICE_CODE_PATH: &str = "/api/accounts/deviceauth/usercode";
const DEVICE_TOKEN_PATH: &str = "/api/accounts/deviceauth/token";
const DEVICE_PAGE_PATH: &str = "/codex/device";
const DEVICE_REDIRECT_PATH: &str = "/deviceauth/callback";
const CALLBACK_PATH: &str = "/auth/callback";

/// The port of the redirect that ends a sign-in in a browser, where the
/// entry states none. The sign-in service sends a browser back only to an
/// address it knows for the client, and this is the port of that address.
pub const CALLBACK_PORT: u16 = 1455;

/// The longest a request to the redirect's listener may take to arrive.
const CALLBACK_HEAD_WAIT: Duration = Duration::from_secs(5);
const SCOPE: &str = "openid profile email offline_access";

/// The name the harness gives itself to the Codex service.
pub(crate) const ORIGINATOR: &str = "cf-harness";

/// The claim of a token that names the account it belongs to.
const ACCOUNT_CLAIM: &str = "https://api.openai.com/auth";

/// The greatest size of a response of the sign-in service.
const RESPONSE_BOUND: u64 = 1024 * 1024;

/// How long a device code can be used.
const DEVICE_CODE_LIFETIME_MS: u64 = 15 * 60 * 1000;

/// Why a request to the sign-in service got no tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInError {
    /// The service could not be reached, or its response did not arrive
    /// whole.
    Unreachable,
    /// The service refused the request.
    Refused {
        /// The status of the response.
        status: u16,
        /// The code the service stated.
        code: Option<String>,
    },
    /// The response is not what the service's protocol defines.
    Unreadable,
    /// The redirect that ends a sign-in in a browser did not arrive, or was
    /// not the one this sign-in started.
    Callback(&'static str),
}

impl SignInError {
    /// Whether a person has to sign in again: the service no longer accepts
    /// the refresh token.
    pub fn sign_in_again(&self) -> bool {
        match self {
            // A status of 401 alone may be a refusal of the client, which
            // no sign-in of a person changes.
            Self::Refused { code, .. } => matches!(
                code.as_deref(),
                Some("invalid_grant" | "refresh_token_reused")
            ),
            _ => false,
        }
    }
}

impl fmt::Display for SignInError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable => formatter.write_str("The sign-in service could not be reached."),
            Self::Refused {
                status,
                code: Some(code),
            } => write!(
                formatter,
                "The sign-in service refused the request with the status {status} and the code \
                 `{code}`."
            ),
            Self::Refused { status, code: None } => write!(
                formatter,
                "The sign-in service refused the request with the status {status}."
            ),
            Self::Unreadable => {
                formatter.write_str("The sign-in service's response could not be read.")
            }
            Self::Callback(problem) => write!(formatter, "The sign-in did not finish: {problem}."),
        }
    }
}

impl std::error::Error for SignInError {}

/// The tokens a sign-in or a renewal returned.
#[derive(Clone, Debug)]
pub struct Tokens {
    pub(crate) access_token: Secret,
    /// Absent where a renewal keeps the refresh token it was made with.
    pub(crate) refresh_token: Option<Secret>,
    pub(crate) expires_in_ms: Option<u64>,
    /// The account the tokens belong to, as the tokens themselves state.
    pub(crate) account: Option<Secret>,
}

/// A sign-in in a browser that has started: the page a person opens, the
/// listener the browser is sent back to, and what the redirect is checked
/// against.
///
/// The listener is bound to the loopback address alone, on the port the
/// sign-in chose, so no other machine can reach it. It reads one path, and
/// takes a code only from a request that carries the state this sign-in
/// started with.
pub struct Authorization {
    /// The address of the page a person signs in on.
    pub url: String,
    state: Secret,
    verifier: Secret,
    redirect: String,
    listener: TcpListener,
    head_wait: Duration,
}

impl fmt::Debug for Authorization {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The page's address holds the state, which is left out.
        let page = self
            .url
            .split_once('?')
            .map_or(self.url.as_str(), |(page, _)| page);
        formatter
            .debug_struct("Authorization")
            .field("page", &page)
            .field("redirect", &self.redirect)
            .finish_non_exhaustive()
    }
}

/// What a request to the redirect's listener is.
enum Arrival {
    /// The redirect of this sign-in, with its code.
    Code(Secret),
    /// The redirect of this sign-in with no code: the person or the
    /// service ended the sign-in.
    Ended,
    /// Something other than the redirect of this sign-in.
    Other {
        status: &'static str,
        problem: &'static str,
    },
}

/// Whether two texts are the same, in a time that does not depend on
/// where they differ.
fn same(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0, |difference, (left, right)| difference | (left ^ right))
            == 0
}

/// A sign-in with a device code that has started.
#[derive(Clone, Debug)]
pub struct DeviceCode {
    /// The code a person enters.
    pub user_code: String,
    /// The address of the page the code is entered on.
    pub verification_url: String,
    /// How long to wait between two polls, in milliseconds.
    pub interval_ms: u64,
    /// How long the code can be used, in milliseconds.
    pub lifetime_ms: u64,
    id: Secret,
}

/// What a poll of a device code returned.
#[derive(Clone, Debug)]
pub enum DevicePoll {
    /// The person has not entered the code yet.
    Pending {
        /// Whether the service asked for a longer wait between polls: five
        /// seconds more.
        slow_down: bool,
    },
    /// The person signed in.
    Signed(Tokens),
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' => {
                let digits = text.get(at + 1..at + 3)?;
                decoded.push(u8::from_str_radix(digits, 16).ok()?);
                at += 3;
            }
            b'+' => {
                decoded.push(b' ');
                at += 1;
            }
            byte => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn random() -> Result<String, SignInError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| SignInError::Unreadable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// The account a token names in its claims. The token is not verified
/// here: the service that issued it sent it over a connection the adapter
/// verified, and the claim only says which account the tokens are kept for.
pub(crate) fn account_of(token: &str) -> Option<Secret> {
    let payload = token.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    let account = claims
        .get(ACCOUNT_CLAIM)?
        .get("chatgpt_account_id")?
        .as_str()?;
    (!account.is_empty()).then(|| Secret::new(account))
}

/// The codes of a refusal that the service's protocol and OAuth define.
const REFUSAL_CODES: [&str; 14] = [
    "access_denied",
    "authorization_pending",
    "deviceauth_authorization_pending",
    "expired_token",
    "invalid_client",
    "invalid_grant",
    "invalid_request",
    "invalid_scope",
    "refresh_token_reused",
    "server_error",
    "slow_down",
    "temporarily_unavailable",
    "unauthorized_client",
    "unsupported_grant_type",
];

/// What a refusal states as its code, in the service's own words.
fn stated_code(body: &Value) -> Option<&str> {
    let error = body.get("error")?;
    error
        .as_str()
        .or_else(|| error.get("code")?.as_str())
        .or_else(|| error.get("type")?.as_str())
}

/// The code of a refusal, where it is one the protocol defines. Anything
/// else the service wrote is left out, because it may be a token the
/// service repeats.
fn refusal_code(body: &Value) -> Option<String> {
    let stated = stated_code(body)?;
    REFUSAL_CODES.contains(&stated).then(|| stated.to_owned())
}

fn read_tokens(body: &Value) -> Result<Tokens, SignInError> {
    let text = |name: &str| {
        body.get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    let access_token = text("access_token").ok_or(SignInError::Unreadable)?;
    let account = text("id_token")
        .and_then(account_of)
        .or_else(|| account_of(access_token));
    let expires_in_ms = body
        .get("expires_in")
        .and_then(Value::as_f64)
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| (seconds * 1000.0) as u64);
    Ok(Tokens {
        access_token: Secret::new(access_token),
        refresh_token: text("refresh_token").map(Secret::new),
        expires_in_ms,
        account,
    })
}

/// The sign-in service of one gateway entry.
#[derive(Clone)]
pub struct SignIn {
    pub(crate) client: Client,
    pub(crate) target: Target,
    pub(crate) client_id: String,
    /// The port of the redirect's listener, or 0 for any free one.
    pub(crate) callback_port: u16,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SignIn")
            .field("issuer", &self.target.origin())
            .finish_non_exhaustive()
    }
}

impl SignIn {
    /// The origin of the service, which a stored sign-in is bound to.
    pub fn issuer(&self) -> String {
        self.target.origin()
    }

    async fn post(
        &self,
        path: &str,
        content_type: &'static str,
        body: String,
    ) -> Result<(u16, Value), SignInError> {
        let headers = [
            Header::plain("content-type", content_type),
            Header::plain("accept", "application/json"),
        ];
        let mut reply = self
            .client
            .send(&self.target, "POST", path, &headers, body.into_bytes())
            .await
            .map_err(|error| match error {
                HttpError::Request => SignInError::Unreadable,
                _ => SignInError::Unreachable,
            })?;
        let status = reply.status;
        let body = reply
            .collect(RESPONSE_BOUND, || {})
            .await
            .map_err(|_| SignInError::Unreachable)?;
        // A body that is not JSON states nothing the protocol defines.
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    async fn tokens(&self, pairs: &[(&str, &str)]) -> Result<Tokens, SignInError> {
        let (status, body) = self
            .post(TOKEN_PATH, "application/x-www-form-urlencoded", form(pairs))
            .await?;
        if !(200..300).contains(&status) {
            return Err(SignInError::Refused {
                status,
                code: refusal_code(&body),
            });
        }
        read_tokens(&body)
    }

    /// Starts a sign-in in a browser: binds the listener of the redirect
    /// and returns the page a person opens. The listener is on the
    /// loopback address, at the port the entry states.
    pub async fn authorization(&self) -> Result<Authorization, SignInError> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, self.callback_port))
            .await
            .map_err(|_| SignInError::Callback("the port of the redirect cannot be listened on"))?;
        let port = listener
            .local_addr()
            .map_err(|_| SignInError::Callback("the listener of the redirect has no address"))?
            .port();
        // The service knows the address by this name, which a browser
        // resolves to the loopback address.
        let redirect = format!("http://localhost:{port}{CALLBACK_PATH}");
        let verifier = random()?;
        let state = random()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let query = form(&[
            ("response_type", "code"),
            ("client_id", &self.client_id),
            ("redirect_uri", &redirect),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
            ("id_token_add_organizations", "true"),
            ("codex_cli_simplified_flow", "true"),
            ("originator", ORIGINATOR),
        ]);
        Ok(Authorization {
            url: format!("{}?{query}", self.target.url(AUTHORIZE_PATH)),
            state: Secret::new(state),
            verifier: Secret::new(verifier),
            redirect,
            listener,
            head_wait: self.client.idle.min(CALLBACK_HEAD_WAIT),
        })
    }

    /// Ends a sign-in in a browser: exchanges the code of the redirect for
    /// tokens.
    pub async fn exchange(
        &self,
        authorization: &Authorization,
        code: &Secret,
    ) -> Result<Tokens, SignInError> {
        self.tokens(&[
            ("grant_type", "authorization_code"),
            ("client_id", &self.client_id),
            ("code", code.expose()),
            ("code_verifier", authorization.verifier.expose()),
            ("redirect_uri", &authorization.redirect),
        ])
        .await
    }

    /// Renews the tokens of a sign-in.
    pub(crate) async fn refresh(&self, refresh_token: &Secret) -> Result<Tokens, SignInError> {
        self.tokens(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.expose()),
            ("client_id", &self.client_id),
        ])
        .await
    }

    /// Starts a sign-in with a device code.
    pub async fn device_code(&self) -> Result<DeviceCode, SignInError> {
        let body = json!({ "client_id": self.client_id }).to_string();
        let (status, body) = self
            .post(DEVICE_CODE_PATH, "application/json", body)
            .await?;
        if !(200..300).contains(&status) {
            return Err(SignInError::Refused {
                status,
                code: refusal_code(&body),
            });
        }
        let text = |name: &str| {
            body.get(name)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        };
        let (Some(id), Some(user_code)) = (text("device_auth_id"), text("user_code")) else {
            return Err(SignInError::Unreadable);
        };
        // The service writes the interval as a number or as its digits.
        let interval = body.get("interval").and_then(|interval| {
            interval
                .as_f64()
                .or_else(|| interval.as_str()?.parse().ok())
        });
        let seconds = interval.filter(|seconds| seconds.is_finite() && *seconds >= 1.0);
        Ok(DeviceCode {
            user_code: user_code.to_owned(),
            verification_url: self.target.url(DEVICE_PAGE_PATH),
            interval_ms: (seconds.unwrap_or(5.0) * 1000.0) as u64,
            lifetime_ms: DEVICE_CODE_LIFETIME_MS,
            id: Secret::new(id),
        })
    }

    /// Asks once whether the person entered the device code, and where
    /// they did, exchanges what the service returns for tokens.
    pub async fn device_poll(&self, device: &DeviceCode) -> Result<DevicePoll, SignInError> {
        let body = json!({
            "device_auth_id": device.id.expose(),
            "user_code": device.user_code,
        })
        .to_string();
        let (status, body) = self
            .post(DEVICE_TOKEN_PATH, "application/json", body)
            .await?;
        if !(200..300).contains(&status) {
            let code = refusal_code(&body);
            return match stated_code(&body) {
                Some("deviceauth_authorization_pending") => {
                    Ok(DevicePoll::Pending { slow_down: false })
                }
                Some("slow_down") => Ok(DevicePoll::Pending { slow_down: true }),
                // The service states no code while the person has not
                // entered theirs.
                None if status == 403 || status == 404 => {
                    Ok(DevicePoll::Pending { slow_down: false })
                }
                _ => Err(SignInError::Refused { status, code }),
            };
        }
        let text = |name: &str| {
            body.get(name)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        };
        let (Some(code), Some(verifier)) = (text("authorization_code"), text("code_verifier"))
        else {
            return Err(SignInError::Unreadable);
        };
        let redirect = self.target.url(DEVICE_REDIRECT_PATH);
        self.tokens(&[
            ("grant_type", "authorization_code"),
            ("client_id", &self.client_id),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", &redirect),
        ])
        .await
        .map(DevicePoll::Signed)
    }
}

impl Authorization {
    /// The address the listener of the redirect is bound to.
    pub fn address(&self) -> Option<SocketAddr> {
        self.listener.local_addr().ok()
    }

    fn arrival(&self, target: &str) -> Arrival {
        let other = |status, problem| Arrival::Other { status, problem };
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != CALLBACK_PATH {
            return other("404 Not Found", "the redirect has another path");
        }
        let mut code = None;
        let mut state = None;
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let Some(value) = percent_decode(value) else {
                return other("400 Bad Request", "the redirect's query cannot be read");
            };
            match name {
                "code" => code = Some(value),
                "state" => state = Some(value),
                _ => {}
            }
        }
        // A request without the state this sign-in started with is not its
        // redirect, so a page cannot hand the harness a code of another
        // account, and cannot end the sign-in either.
        if !state.is_some_and(|state| same(&state, self.state.expose())) {
            return other(
                "400 Bad Request",
                "the redirect does not carry the state the sign-in started with",
            );
        }
        match code.filter(|code| !code.is_empty()) {
            Some(code) => Arrival::Code(Secret::new(code)),
            None => Arrival::Ended,
        }
    }

    /// Reads the code from the target of the redirect's request, such as
    /// `/auth/callback?code=...&state=...`, for a caller that was handed
    /// the redirect some other way than through the listener. A redirect
    /// that does not carry the state this sign-in started with is refused.
    pub fn code(&self, target: &str) -> Result<Secret, SignInError> {
        match self.arrival(target) {
            Arrival::Code(code) => Ok(code),
            Arrival::Ended => Err(SignInError::Callback("the redirect carries no code")),
            Arrival::Other { problem, .. } => Err(SignInError::Callback(problem)),
        }
    }

    /// Waits on the listener for the redirect and returns its code. A
    /// request that is not the redirect of this sign-in gets a refusal,
    /// and the wait goes on. The redirect of this sign-in with no code
    /// ends the wait with an error. The caller bounds the wait.
    pub async fn receive(&self) -> Result<Secret, SignInError> {
        const HEAD_BOUND: usize = 16 * 1024;
        loop {
            let (mut stream, _) = self
                .listener
                .accept()
                .await
                .map_err(|_| SignInError::Callback("the listener stopped"))?;
            let mut head = Vec::new();
            // A connection that sends no request is left after a short
            // time, so it cannot keep the redirect waiting.
            let read = async {
                let mut buffer = [0u8; 1024];
                while !head.windows(4).any(|window| window == b"\r\n\r\n")
                    && head.len() < HEAD_BOUND
                {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(read) => head.extend_from_slice(&buffer[..read]),
                    }
                }
            };
            let _ = tokio::time::timeout(self.head_wait, read).await;
            let head = String::from_utf8_lossy(&head);
            let mut line = head.lines().next().unwrap_or_default().split(' ');
            let arrival = match (line.next(), line.next()) {
                (Some("GET"), Some(target)) => self.arrival(target),
                _ => Arrival::Other {
                    status: "400 Bad Request",
                    problem: "the request is not a redirect",
                },
            };
            let (status, text) = match &arrival {
                Arrival::Code(_) => (
                    "200 OK",
                    "The sign-in was received. Return to the harness to finish it.",
                ),
                Arrival::Ended => (
                    "400 Bad Request",
                    "The sign-in ended without a code. Return to the harness.",
                ),
                Arrival::Other { status, .. } => {
                    (*status, "This is not the redirect of the sign-in.")
                }
            };
            // The address of the request holds the code, so the page is
            // not to be kept and names no address it came from.
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: \
                 {}\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: \
                 close\r\n\r\n{text}",
                text.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
            match arrival {
                Arrival::Code(code) => return Ok(code),
                Arrival::Ended => {
                    return Err(SignInError::Callback("the redirect carries no code"));
                }
                Arrival::Other { .. } => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign_in() -> SignIn {
        SignIn {
            client: Client {
                pool: Default::default(),
                tls: crate::http::tls().unwrap(),
                connect: std::time::Duration::from_secs(5),
                idle: std::time::Duration::from_secs(5),
            },
            target: Target::parse("https://sign-in.example").unwrap(),
            client_id: "app_made_up".into(),
            callback_port: 0,
        }
    }

    fn token(claims: &Value) -> String {
        format!(
            "{}.{}.signature",
            URL_SAFE_NO_PAD.encode("{\"alg\":\"none\"}"),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        )
    }

    fn query(url: &str) -> std::collections::BTreeMap<String, String> {
        url.split_once('?')
            .unwrap()
            .1
            .split('&')
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap();
                (name.to_owned(), percent_decode(value).unwrap())
            })
            .collect()
    }

    #[tokio::test]
    async fn an_authorization_states_a_challenge_of_its_verifier_and_a_state() {
        let authorization = sign_in().authorization().await.unwrap();
        assert!(
            authorization
                .url
                .starts_with("https://sign-in.example/oauth/authorize?")
        );
        let query = query(&authorization.url);
        assert_eq!(query["client_id"], "app_made_up");
        // The listener is on the loopback address, and the redirect names
        // the port it was bound to.
        let address = authorization.address().unwrap();
        assert!(address.ip().is_loopback());
        assert_eq!(
            query["redirect_uri"],
            format!("http://localhost:{}/auth/callback", address.port())
        );
        assert_eq!(query["scope"], SCOPE);
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["state"], authorization.state.expose());
        assert!(!format!("{authorization:?}").contains(authorization.state.expose()));
        assert_eq!(
            query["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(authorization.verifier.expose().as_bytes()))
        );
        assert!(!authorization.url.contains(authorization.verifier.expose()));
        assert!(!format!("{authorization:?}").contains(authorization.verifier.expose()));
    }

    #[tokio::test]
    async fn two_authorizations_share_neither_state_nor_verifier() {
        let first = sign_in().authorization().await.unwrap();
        let second = sign_in().authorization().await.unwrap();
        assert_ne!(first.state, second.state);
        assert_ne!(first.verifier, second.verifier);
        assert_eq!(first.state.expose().len(), 43);
    }

    #[tokio::test]
    async fn a_redirect_is_read_only_with_the_state_of_its_sign_in() {
        let authorization = sign_in().authorization().await.unwrap();
        let state = authorization.state.expose();
        let code = authorization
            .code(&format!("/auth/callback?code=made%2Dup+code&state={state}"))
            .unwrap();
        assert_eq!(code.expose(), "made-up code");
        for target in [
            "/auth/callback?code=made-up&state=another".to_owned(),
            "/auth/callback?code=made-up".to_owned(),
            format!("/auth/callback?state={state}"),
            format!("/auth/callback?code=&state={state}"),
            format!("/other?code=made-up&state={state}"),
            format!("/auth/callback?code=%zz&state={state}"),
        ] {
            assert!(
                matches!(authorization.code(&target), Err(SignInError::Callback(_))),
                "{target}"
            );
        }
    }

    #[test]
    fn the_account_is_read_from_a_tokens_claims() {
        let claims = json!({ ACCOUNT_CLAIM: { "chatgpt_account_id": "made-up-account" } });
        assert_eq!(
            account_of(&token(&claims)).unwrap().expose(),
            "made-up-account"
        );
        assert_eq!(account_of(&token(&json!({ "sub": "someone" }))), None);
        assert_eq!(account_of("not a token"), None);
        assert_eq!(account_of("a.%%%.c"), None);
    }

    #[test]
    fn tokens_are_read_with_the_account_of_the_identity_token_first() {
        let identity = token(&json!({ ACCOUNT_CLAIM: { "chatgpt_account_id": "from-identity" } }));
        let access = token(&json!({ ACCOUNT_CLAIM: { "chatgpt_account_id": "from-access" } }));
        let tokens = read_tokens(&json!({
            "access_token": access, "refresh_token": "made-up-refresh",
            "id_token": identity, "expires_in": 3600,
        }))
        .unwrap();
        assert_eq!(tokens.account.unwrap().expose(), "from-identity");
        assert_eq!(tokens.expires_in_ms, Some(3_600_000));
        let renewed = read_tokens(&json!({ "access_token": access })).unwrap();
        assert_eq!(renewed.account.unwrap().expose(), "from-access");
        assert_eq!(renewed.refresh_token, None);
        assert_eq!(renewed.expires_in_ms, None);
        assert!(matches!(
            read_tokens(&json!({ "refresh_token": "made-up-refresh" })),
            Err(SignInError::Unreadable)
        ));
    }

    #[test]
    fn a_refusal_keeps_only_a_code_the_protocol_could_define() {
        assert_eq!(
            refusal_code(&json!({ "error": "invalid_grant", "error_description": "secret text" })),
            Some("invalid_grant".into())
        );
        assert_eq!(
            refusal_code(&json!({ "error": { "code": "refresh_token_reused" } })),
            Some("refresh_token_reused".into())
        );
        assert_eq!(
            refusal_code(&json!({ "error": "a sentence, not a code" })),
            None
        );
        assert_eq!(refusal_code(&json!({ "message": "no" })), None);
        // A value of the form of a code that is not one of the protocol's
        // may be a token.
        let unknown = json!({ "error": "secretToken0123" });
        assert_eq!(refusal_code(&unknown), None);
        assert_eq!(stated_code(&unknown), Some("secretToken0123"));
    }

    #[test]
    fn a_person_signs_in_again_only_when_the_refresh_token_is_refused() {
        let refused = |status, code: Option<&str>| SignInError::Refused {
            status,
            code: code.map(str::to_owned),
        };
        assert!(refused(400, Some("invalid_grant")).sign_in_again());
        assert!(refused(400, Some("refresh_token_reused")).sign_in_again());
        assert!(refused(401, Some("invalid_grant")).sign_in_again());
        assert!(!refused(401, None).sign_in_again());
        assert!(!refused(401, Some("invalid_client")).sign_in_again());
        assert!(!refused(500, None).sign_in_again());
        assert!(!refused(400, Some("invalid_request")).sign_in_again());
        assert!(!SignInError::Unreachable.sign_in_again());
    }

    #[test]
    fn a_form_encodes_every_byte_that_is_not_unreserved() {
        assert_eq!(
            form(&[("redirect_uri", "http://localhost:1455/a b"), ("x", "é&=")]),
            "redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fa%20b&x=%C3%A9%26%3D"
        );
    }
}
