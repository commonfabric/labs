//! The provider of external tools: the client of the protocol by which a
//! program outside the harness supplies tools (TOOL-39 to TOOL-44).
//!
//! One [`ExternalTools`] serves one entry of a profile in one session. It
//! reads the endpoint's descriptors when it is opened, sends each call with
//! the call's context and the `caller` object of the entry, and returns what
//! the endpoint returned. It decides nothing about labels: the loop applies
//! the entry's trust kind to every outcome, whatever the endpoint says of
//! itself (TOOL-8, TOOL-44).
//!
//! The harness crates are for the machine a harness runs on. On WebAssembly
//! this crate is empty.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod client;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harness_loop::{BoxFuture, Call, Fault, Opening, Provider};
use harness_records::{
    Boundary, CallId, CallRequest, Class, Content, DescribedTool, Digest, Disposition, EffectClass,
    EndpointError, Health, ModelView, PassedValue, ProviderEntry, ProviderSource, Referent, RunsIn,
    Timestamp, ToolList, ToolName, ToolOutcome,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use client::{Address, Client, ClientError, Reply};

/// The bounds of the requests to one endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// How long a connection may take to open.
    pub connect: Duration,
    /// How long the endpoint may take to return its descriptors, its health,
    /// or the end of a cancellation.
    pub respond: Duration,
    /// How long one request waits on a pending call before the endpoint is
    /// asked again.
    pub pending: Duration,
    /// The wait between two requests for a pending call, where the endpoint
    /// returned `pending` at once or could not be reached.
    pub again: Duration,
    /// How many times in a row a request for a pending call may fail before
    /// the run fails.
    pub failures: u32,
    /// The greatest size of a response's body, in bytes.
    pub body_bytes: usize,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(5),
            respond: Duration::from_secs(30),
            pending: Duration::from_secs(60),
            again: Duration::from_secs(1),
            failures: 5,
            body_bytes: 32 * 1024 * 1024,
        }
    }
}

/// The provider for one tool endpoint of a profile.
pub struct ExternalTools {
    client: Client,
    spaces: Vec<String>,
    caller: Option<serde_json::Map<String, Value>>,
    bounds: Bounds,
}

fn fault(boundary: Boundary, class: Class, message: &str, detail: Option<String>) -> Fault {
    Fault {
        boundary,
        class,
        message: message.into(),
        detail,
    }
}

/// The endpoint's entry cannot be used (TOOL-41).
fn refused(message: &str) -> Fault {
    fault(
        Boundary::Configuration,
        Class::configuration(),
        message,
        None,
    )
}

/// What an endpoint that refused a request says, for an operator.
fn refusal(reply: &Reply) -> String {
    let said = serde_json::from_slice::<EndpointError>(&reply.body).map_or_else(
        |_| String::new(),
        |error| {
            let message: String = error.message.chars().take(400).collect();
            format!(", class `{}`: {message}", error.class)
        },
    );
    format!("the endpoint returned the status {}{said}", reply.status)
}

/// The time left until `deadline`.
fn until(deadline: Timestamp) -> Duration {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    Duration::from_millis(deadline.0.saturating_sub(now))
}

impl ExternalTools {
    /// The provider for `entry`, not yet opened. An entry whose address is
    /// neither a Unix socket nor a loopback address is refused before
    /// anything is sent (TOOL-41).
    pub fn new(entry: &ProviderEntry) -> Result<Self, Fault> {
        Self::with_bounds(entry, Bounds::default())
    }

    /// The provider for `entry` with bounds of its own.
    pub fn with_bounds(entry: &ProviderEntry, bounds: Bounds) -> Result<Self, Fault> {
        let ProviderSource::ToolEndpoint(endpoint) = &entry.source else {
            return Err(refused("The provider's entry states no tool endpoint."));
        };
        let address = Address::parse(&endpoint.connect).map_err(refused)?;
        let client = Client::new(address, &endpoint.secret, bounds.connect, bounds.body_bytes)
            .map_err(refused)?;
        Ok(Self {
            client,
            spaces: endpoint.spaces.clone(),
            caller: endpoint.caller.clone(),
            bounds,
        })
    }

    /// The fault of a request that got no response that can be used. It
    /// fails the run, and its detail is the operator's (AGENT-14).
    fn broken(&self, what: &str, detail: impl std::fmt::Display) -> Fault {
        fault(
            Boundary::Tool,
            Class::fault(),
            "A tool endpoint failed.",
            Some(format!(
                "{what} of the endpoint at {}: {detail}",
                self.client.address()
            )),
        )
    }

    fn read<T: DeserializeOwned>(&self, what: &str, reply: &Reply) -> Result<T, Fault> {
        if reply.status != 200 {
            return Err(self.broken(what, refusal(reply)));
        }
        serde_json::from_slice(&reply.body)
            .map_err(|error| self.broken(what, format!("the body does not decode: {error}")))
    }

    async fn descriptors(&self) -> Result<Vec<DescribedTool>, Fault> {
        let what = "reading the descriptors";
        let reply = self
            .client
            .send("GET", "/tools", None, self.bounds.respond)
            .await
            .map_err(|error| self.broken(what, error))?;
        if matches!(reply.status, 401 | 403) {
            return Err(fault(
                Boundary::Tool,
                Class::authority(),
                "A tool endpoint refused the secret of its entry.",
                Some(format!(
                    "{what} of the endpoint at {}: {}",
                    self.client.address(),
                    refusal(&reply)
                )),
            ));
        }
        let listed: ToolList = self.read(what, &reply)?;
        // A tool of an endpoint runs outside the sandbox, and a descriptor
        // that says otherwise would be listed among the sandbox's tools
        // (TOOL-11).
        if let Some(tool) = listed
            .tools
            .iter()
            .find(|tool| tool.descriptor.runs_in != RunsIn::Service)
        {
            return Err(self.broken(
                what,
                format!(
                    "the tool `{}` is described as running elsewhere than in a service",
                    tool.descriptor.name
                ),
            ));
        }
        Ok(listed.tools)
    }

    /// The refusal of a call whose reference positions name something the
    /// endpoint's entry does not admit (TOOL-43). The loop has matched each
    /// handle's kind to its position before. No entry admits a referent whose
    /// space is not known. A value passed by its handle is sent as the value
    /// and names no address (AGENT-38).
    fn inadmissible(&self, call: Call<'_>) -> Option<ToolOutcome> {
        let outside = call.references.iter().any(|reference| {
            let space = &reference.referent.space;
            reference.held.is_none()
                && space
                    .as_ref()
                    .is_none_or(|space| !self.spaces.contains(space))
        });
        outside.then(|| {
            ToolOutcome::of(Disposition::Refused {
                class: Class::new("space").expect("the class has the form of one"),
            })
        })
    }

    /// The values the call passes by handle, each with its label, which
    /// travels with it (AGENT-38).
    fn values(&self, call: Call<'_>) -> Result<Vec<PassedValue>, Fault> {
        let mut values = Vec::new();
        for reference in call.references {
            let Some(held) = &reference.held else {
                continue;
            };
            let unreadable = |error: serde_json::Error| {
                fault(
                    Boundary::Store,
                    Class::fault(),
                    "A value the session holds could not be read.",
                    Some(error.to_string()),
                )
            };
            let content: Value = match &held.content {
                Content::Inline(value) => value.clone(),
                Content::File(file) => {
                    serde_json::from_slice(&call.files.read(&file.digest)?).map_err(unreadable)?
                }
            };
            let view: ModelView =
                serde_json::from_value(content.get("view").cloned().unwrap_or_default())
                    .map_err(unreadable)?;
            let referents: Vec<Referent> =
                serde_json::from_value(content.get("referents").cloned().unwrap_or_default())
                    .map_err(unreadable)?;
            // The entry may not admit the space of what the value names, so
            // the value is sent with no address (TOOL-43).
            let (text, fields) =
                harness_loop::without_addresses(&view, &referents).map_err(|what| {
                    fault(
                        Boundary::Store,
                        Class::fault(),
                        "A value the session holds could not be read.",
                        Some(what),
                    )
                })?;
            values.push(PassedValue {
                pointer: reference.pointer.clone(),
                label: held.label.clone(),
                text,
                fields,
            });
        }
        Ok(values)
    }

    async fn call(&self, call: Call<'_>) -> Result<ToolOutcome, Fault> {
        if let Some(refused) = self.inadmissible(call) {
            return Ok(refused);
        }
        let request = CallRequest {
            ifc: call.ifc.cloned(),
            context: call.context.clone(),
            tool: call.tool.clone(),
            input: call.input.clone(),
            values: self.values(call)?,
            caller: self.caller.clone(),
        };
        let what = "a call";
        let body =
            serde_json::to_vec(&request).map_err(|error| self.broken(what, error.to_string()))?;
        let reply = self
            .client
            .send("POST", "/calls", Some(body), until(call.context.deadline))
            .await
            .map_err(|error| self.broken(what, error))?;
        self.read_outcome(call, what, &reply).await
    }

    /// Only settled outcomes have attachments (TOOL-6). The endpoint serves
    /// the bytes of each at `/calls/{call}/attachments/{digest}`, as they
    /// are. Validate the whole set before writing any file. A digest alone
    /// cannot select a file the session holds for another provider.
    /// Together the attachments are held to the bound of one body. A request
    /// for an attachment that fails, or whose bytes are not those the outcome
    /// names, fails the call, and is sent within the call's deadline.
    async fn read_outcome(
        &self,
        call: Call<'_>,
        what: &str,
        reply: &Reply,
    ) -> Result<ToolOutcome, Fault> {
        let outcome: ToolOutcome = self.read(what, reply)?;
        let attachments = outcome
            .view
            .as_ref()
            .map_or(&[][..], |view| &view.attachments);
        if matches!(outcome.disposition, Disposition::Pending { .. }) && !attachments.is_empty() {
            return Err(self.broken(what, "a pending outcome has attachments"));
        }
        let declared = attachments
            .iter()
            .try_fold(0u64, |sum, attachment| sum.checked_add(attachment.bytes));
        if declared.is_none_or(|sum| sum > self.bounds.body_bytes as u64) {
            return Err(self.broken(what, "the attachments exceed a body's bound"));
        }
        let mut files = Vec::new();
        for attachment in attachments {
            let fetched = self
                .client
                .send(
                    "GET",
                    &format!(
                        "{}/attachments/{}",
                        path(&call.context.call),
                        attachment.digest
                    ),
                    None,
                    until(call.context.deadline),
                )
                .await
                .map_err(|error| self.broken(what, error))?;
            let bytes = fetched.body;
            if fetched.status != 200 {
                return Err(self.broken(what, "an attachment's bytes were not served"));
            }
            if bytes.len() as u64 != attachment.bytes || Digest::of(&bytes) != attachment.digest {
                return Err(self.broken(what, "attachment size or digest mismatch"));
            }
            files.push((bytes, attachment.media_type.clone()));
        }
        for (bytes, media_type) in files {
            call.files.put(bytes, Some(media_type)).await?;
        }
        Ok(outcome)
    }

    /// Asks for the outcome of a call by its identifier. `None` where the
    /// endpoint holds no such call (TOOL-12).
    async fn ask(&self, call: Call<'_>) -> Result<Result<Option<ToolOutcome>, Fault>, ClientError> {
        let reply = self
            .client
            .send("GET", &path(&call.context.call), None, self.bounds.pending)
            .await?;
        if reply.status == 404 {
            return Ok(Ok(None));
        }
        Ok(self
            .read_outcome(call, "the outcome of a call", &reply)
            .await
            .map(Some))
    }

    async fn settle(&self, call: Call<'_>) -> Result<ToolOutcome, Fault> {
        let what = "the outcome of a pending call";
        let mut failures = 0;
        loop {
            let asked = tokio::time::Instant::now();
            match self.ask(call).await {
                Ok(outcome) => match outcome? {
                    Some(outcome)
                        if !matches!(outcome.disposition, Disposition::Pending { .. }) =>
                    {
                        return Ok(outcome);
                    }
                    Some(_) => failures = 0,
                    None => {
                        return Err(
                            self.broken(what, "the endpoint no longer holds the pending call")
                        );
                    }
                },
                // The endpoint was still waiting, as TOOL-40 lets it.
                Err(ClientError::Late) => failures = 0,
                Err(error) => {
                    failures += 1;
                    if failures >= self.bounds.failures {
                        return Err(self.broken(what, error));
                    }
                }
            }
            // An endpoint that waits while a call is pending is asked again
            // at once, and one that returns `pending` at once is not asked
            // without pause.
            tokio::time::sleep_until(asked + self.bounds.again).await;
        }
    }
}

/// The path of a call. A call's identifier is the loop's own, of letters,
/// digits, and hyphens.
fn path(call: &CallId) -> String {
    format!("/calls/{call}")
}

impl Provider for ExternalTools {
    fn open<'a>(
        &'a self,
        _opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(self.descriptors())
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            let what = "reading the health";
            let health = match self
                .client
                .send("GET", "/health", None, self.bounds.respond)
                .await
            {
                Ok(reply) => self.read::<Health>(what, &reply),
                Err(error) => Err(self.broken(what, error)),
            };
            health.unwrap_or_else(|fault| Health {
                reachable: false,
                detail: fault.detail,
            })
        })
    }

    fn authority(&self) -> Option<String> {
        Some(format!(
            "the secret of the profile's entry, sent to the tool endpoint at {}",
            self.client.address()
        ))
    }

    fn effect_of(&self, _tool: &ToolName, _input: &Value) -> EffectClass {
        // The protocol has no request for the class of one call, so a tool
        // whose class depends on its input has the widest class.
        EffectClass::External
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(self.call(call))
    }

    fn outcome<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async move {
            if let Some(refused) = self.inadmissible(call) {
                return Ok(Some(refused));
            }
            match self.ask(call).await {
                Ok(outcome) => outcome,
                // The endpoint holds the call and is waiting on it.
                Err(ClientError::Late) => self.settle(call).await.map(Some),
                Err(error) => Err(self.broken("the outcome of a call", error)),
            }
        })
    }

    fn settled<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(self.settle(call))
    }

    fn cancel<'a>(&'a self, call: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            // An endpoint that cannot be reached, or that holds no such
            // call, has nothing the harness could end.
            let _ = self
                .client
                .send("DELETE", &path(call), None, self.bounds.respond)
                .await;
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}
