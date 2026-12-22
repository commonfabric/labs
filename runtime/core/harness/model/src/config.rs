//! The configuration of model gateways (AGENT-6, AGENT-21).
//!
//! Every value that belongs to one deployment is stated here: a gateway's
//! address, its adapter and wire format, its models, the label of the model
//! service, where its credential comes from, and its price table. The crate
//! holds a default for none of them.

use std::collections::BTreeMap;

use harness_records::{Label, WireFormat};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::http::Target;

/// A gateway adapter (AGENT-21).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Adapter {
    /// The adapter for a gateway that speaks the OpenAI Responses or the
    /// chat completions format.
    OpenaiCompatible,
    /// The adapter for the Codex Responses stream.
    Codex,
}

impl Adapter {
    /// Every adapter, for the capability description (RUN-2).
    pub const ALL: [Self; 2] = [Self::OpenaiCompatible, Self::Codex];

    /// The adapter's name, as the configuration and a snapshot write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenaiCompatible => "openai-compatible",
            Self::Codex => "codex",
        }
    }

    /// The wire formats the adapter speaks.
    pub fn formats(self) -> &'static [WireFormat] {
        match self {
            Self::OpenaiCompatible => &[WireFormat::Responses, WireFormat::ChatCompletions],
            Self::Codex => &[WireFormat::CodexResponses],
        }
    }
}

/// What this crate knows of a wire format.
pub trait Format {
    /// The format's name, as the configuration and a snapshot write it.
    fn name(self) -> &'static str;

    /// The path a request of this format is sent to, under the gateway's
    /// address.
    fn path(self) -> &'static str;
}

impl Format for WireFormat {
    fn name(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletions => "chat-completions",
            Self::CodexResponses => "codex-responses",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Responses => "/v1/responses",
            Self::ChatCompletions => "/v1/chat/completions",
            Self::CodexResponses => "/backend-api/codex/responses",
        }
    }
}

/// Where a gateway's credential comes from (AGENT-22, RUN-21).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CredentialSource {
    /// The gateway takes no credential, and a request carries none.
    None,
    /// An API key, sent as a bearer token.
    ApiKey {
        /// The variable of the harness's environment that holds the key.
        /// Absent, the key is the owner's entry of the credential file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variable: Option<String>,
        /// The owner of the credential where a session names none. A key
        /// from a variable belongs to this owner, or to `deployment` where
        /// this is absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
    },
    /// The tokens of a sign-in, in the owner's entry of the credential
    /// file. The adapter renews the access token with the refresh token.
    SignIn {
        /// The owner of the credential where a session names none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
    },
}

/// How a model service's counters of cached tokens relate to its count of
/// input tokens. The adapter subtracts one counter from another only as
/// this states (AGENT-23, AH-USAGE-3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CacheCounters {
    /// Tokens read from and written to a cache are counted within the input
    /// tokens, as the OpenAI formats define them.
    #[default]
    WithinInput,
    /// Tokens read from and written to a cache are counted beside the input
    /// tokens.
    BesideInput,
}

/// The prices of one model, for each million tokens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prices {
    /// Input tokens that no cache served.
    pub input: f64,
    /// Output tokens.
    pub output: f64,
    /// Tokens read from a cache.
    pub cache_read: f64,
    /// Tokens written to a cache.
    pub cache_write: f64,
    /// The prices of a request with a long context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_context: Option<LongContext>,
}

/// The prices of a request whose input passes a size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LongContext {
    /// The count of input tokens above which the multipliers apply.
    pub above_input_tokens: u64,
    /// What the input's prices are multiplied by.
    pub input_multiplier: f64,
    /// What the output's price is multiplied by.
    pub output_multiplier: f64,
}

/// A price table, from which the adapter estimates a cost (AGENT-23,
/// AH-USAGE-4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceTable {
    /// The table's name, which an estimate states.
    pub name: String,
    /// The table's version, which an estimate states.
    pub version: String,
    /// The currency of the prices.
    pub currency: String,
    /// The prices, by the model's name.
    pub models: BTreeMap<String, Prices>,
}

/// A model service's own tool, as a model's entry lists it (AGENT-56).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeToolEntry {
    /// The tool as the request states it, in the format's own form, such as
    /// `{ "type": "web_search" }`.
    pub tool: Map<String, Value>,
    /// The label of the destination the tool sends a request's content to.
    pub destination: Label,
}

/// One model of a gateway.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEntry {
    /// The model's context size in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// The model service's own tools the model supports, by the name a
    /// profile turns one on with.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub native_tools: BTreeMap<String, NativeToolEntry>,
    /// The reasoning efforts the model accepts. Empty, the model service
    /// decides which it accepts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_efforts: Vec<String>,
    /// Whether the model service compacts a context of this model itself
    /// (AGENT-19). Only the Responses format has a request for it.
    ///
    /// The request and the reading of its response follow the service's
    /// public description, and no recording of a real response has checked
    /// them. A deployment records one (T-HTEST-6) before it states this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compaction: bool,
}

/// Default idle bound for non-streaming responses (10 minutes).
pub const DEFAULT_NON_STREAMING_IDLE_MS: u64 = 600_000;

/// Default idle bound for streaming responses (2 minutes).
pub const DEFAULT_STREAM_IDLE_MS: u64 = 120_000;

/// The bounds of one gateway's requests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bounds {
    /// The greatest size of a response's body, in bytes. A larger response
    /// fails its attempt.
    pub response_bytes: u64,
    /// How long a connection may take to open, in milliseconds.
    pub connect_ms: u64,
    /// How long the gateway may send nothing while a non-streaming response is
    /// awaited or in progress, in milliseconds, and the fallback bound for
    /// streaming responses when `stream_idle_ms` is absent and `idle_ms` was
    /// configured away from its 600_000 ms default.
    pub idle_ms: u64,
    /// How long the gateway may send nothing while a streamed response is
    /// awaited or in progress, in milliseconds. Absent, streamed responses use
    /// 120_000 ms when `idle_ms` is at its default, or `idle_ms` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_idle_ms: Option<u64>,
    /// The wait the adapter states before the second attempt of a request
    /// where the gateway states none, in milliseconds. It doubles for each
    /// attempt after that (AGENT-17).
    pub retry_delay_ms: u64,
}

impl Bounds {
    /// Effective idle bound in milliseconds for a streamed or non-streamed
    /// request. Non-streaming requests preserve the 600_000 ms default while
    /// streaming defaults to 120_000 ms.
    pub fn idle_ms_for(&self, streamed: bool) -> u64 {
        if !streamed {
            return self.idle_ms;
        }
        if let Some(ms) = self.stream_idle_ms {
            return ms;
        }
        if self.idle_ms == DEFAULT_NON_STREAMING_IDLE_MS {
            DEFAULT_STREAM_IDLE_MS
        } else {
            self.idle_ms
        }
    }
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            response_bytes: 32 * 1024 * 1024,
            connect_ms: 30_000,
            idle_ms: DEFAULT_NON_STREAMING_IDLE_MS,
            stream_idle_ms: None,
            retry_delay_ms: 1_000,
        }
    }
}

/// The service that issues the tokens of a sign-in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInEntry {
    /// The service's address.
    pub address: String,
    /// The identifier the service knows the harness by.
    pub client_id: String,
    /// The port on the loopback address that a sign-in in a browser is
    /// sent back to, or 0 for any free port. Absent, it is the port the
    /// service knows for the client.
    #[serde(default = "callback_port")]
    pub callback_port: u16,
}

fn callback_port() -> u16 {
    crate::sign_in::CALLBACK_PORT
}

/// One gateway of the configuration, which a profile names (RUN-13).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayEntry {
    /// The adapter (AGENT-21).
    pub adapter: Adapter,
    /// The wire format, which is one of the adapter's (AGENT-21).
    pub format: WireFormat,
    /// The gateway's address: a URL with the scheme `https`, a host, and
    /// optionally a port and a path the format's own path is added to.
    pub address: String,
    /// The service that issues and renews the tokens of a sign-in. An
    /// entry whose credential is a sign-in states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignInEntry>,
    /// The label of the model service. A session's ceiling is within it,
    /// and each request is sent only while the conversation's label flows
    /// to it (AGENT-26, AGENT-56).
    pub service: Label,
    /// Where the credential comes from.
    pub credential: CredentialSource,
    /// The models of the gateway, by the name the gateway knows each by.
    pub models: BTreeMap<String, ModelEntry>,
    /// Whether a response is asked for as a stream. Absent, it is. The
    /// Codex Responses stream is always one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    /// Whether a request carries the session's attribution as headers. An
    /// entry that does not state it sends none, so attribution goes only
    /// to a gateway the configuration names for it (AGENT-24).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub attribution: bool,
    /// Whether the address may have the scheme `http` and a host that is
    /// not this machine. A request then carries its credential unencrypted.
    /// Without it a connection that is not encrypted is made to the
    /// loopback address alone (AGENT-22).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plaintext: bool,
    /// The price table for estimates. An entry of the adapter `codex` has
    /// none: the use of a subscription is not converted to a cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prices: Option<PriceTable>,
    /// How the service counts cached tokens.
    #[serde(default)]
    pub cache_counters: CacheCounters,
    /// The bounds of the gateway's requests.
    #[serde(default)]
    pub bounds: Bounds,
}

/// The gateways of the configuration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    /// The entries, by the name a profile's `model.gateway` states.
    #[serde(default)]
    pub gateways: BTreeMap<String, GatewayEntry>,
}

/// An entry that passed its checks, with its addresses read.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) config: GatewayEntry,
    pub(crate) target: Target,
    pub(crate) sign_in: Option<(Target, String, u16)>,
}

fn address(what: &str, text: &str, plaintext: bool) -> Result<Target, String> {
    let target = Target::parse(text).map_err(|problem| format!("{what} {problem}"))?;
    if !target.tls() && !target.loopback() && !plaintext {
        return Err(format!(
            "{what} has the scheme `http` and a host that is not this machine, and the entry does \
             not state `plaintext`"
        ));
    }
    Ok(target)
}

fn finite(what: &str, value: f64) -> Result<(), String> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(format!(
            "the price table's {what} is not a number of zero or more"
        ))
    }
}

impl GatewayEntry {
    /// Checks the entry and reads its addresses. The error says what of the
    /// entry cannot be used.
    pub(crate) fn checked(&self, name: &str) -> Result<Entry, String> {
        if !self.adapter.formats().contains(&self.format) {
            return Err(format!(
                "the adapter `{}` does not speak the format `{}`",
                self.adapter.name(),
                self.format.name()
            ));
        }
        let target = address("the address", &self.address, self.plaintext)?;
        let sign_in = match (&self.credential, &self.sign_in) {
            (CredentialSource::SignIn { .. }, Some(sign_in)) => {
                if sign_in.client_id.is_empty() {
                    return Err("the entry's `sign_in` states no `client_id`".into());
                }
                let target = address("the sign-in address", &sign_in.address, self.plaintext)?;
                Some((target, sign_in.client_id.clone(), sign_in.callback_port))
            }
            (CredentialSource::SignIn { .. }, None) => {
                return Err("the credential is a sign-in and the entry states no `sign_in`".into());
            }
            (_, Some(_)) => {
                return Err(
                    "the entry states a `sign_in` and its credential is not a sign-in".into(),
                );
            }
            (_, None) => None,
        };
        match (self.adapter, &self.credential) {
            (Adapter::Codex, CredentialSource::SignIn { .. }) => {}
            (Adapter::Codex, _) => {
                return Err("the adapter `codex` takes the credential of a sign-in".into());
            }
            (Adapter::OpenaiCompatible, CredentialSource::SignIn { .. }) => {
                return Err(
                    "the adapter `openai-compatible` takes an API key or no credential".into(),
                );
            }
            (Adapter::OpenaiCompatible, _) => {}
        }
        if let CredentialSource::ApiKey {
            owner: Some(owner), ..
        }
        | CredentialSource::SignIn { owner: Some(owner) } = &self.credential
            && owner.is_empty()
        {
            return Err("the credential names an owner with no name".into());
        }
        if let CredentialSource::ApiKey {
            variable: Some(variable),
            ..
        } = &self.credential
            && variable.is_empty()
        {
            return Err("the credential names a variable with no name".into());
        }
        if self.adapter == Adapter::Codex {
            if self.prices.is_some() {
                return Err(
                    "an entry of the adapter `codex` states a price table, and the use of a \
                     subscription is not converted to a cost"
                        .into(),
                );
            }
            if self.stream == Some(false) {
                return Err("the Codex Responses stream is always a stream".into());
            }
        }
        if let Some(prices) = &self.prices {
            if prices.name.is_empty() || prices.version.is_empty() || prices.currency.is_empty() {
                return Err(
                    "the price table lacks a name, a version, or a currency (AH-USAGE-4)".into(),
                );
            }
            for (model, prices) in &prices.models {
                finite(&format!("input price of `{model}`"), prices.input)?;
                finite(&format!("output price of `{model}`"), prices.output)?;
                finite(&format!("cache read price of `{model}`"), prices.cache_read)?;
                finite(
                    &format!("cache write price of `{model}`"),
                    prices.cache_write,
                )?;
                if let Some(long) = &prices.long_context {
                    finite(
                        &format!("long context input multiplier of `{model}`"),
                        long.input_multiplier,
                    )?;
                    finite(
                        &format!("long context output multiplier of `{model}`"),
                        long.output_multiplier,
                    )?;
                }
            }
        }
        for (model, entry) in &self.models {
            if model.is_empty() {
                return Err("a model has no name".into());
            }
            if entry.compaction && self.format != WireFormat::Responses {
                return Err(format!(
                    "the model `{model}` states `compaction`, and the format `{}` has no request \
                     for it",
                    self.format.name()
                ));
            }
        }
        if self.bounds.response_bytes == 0
            || self.bounds.connect_ms == 0
            || self.bounds.idle_ms == 0
            || self.bounds.stream_idle_ms == Some(0)
        {
            return Err("a bound of the entry is zero".into());
        }
        Ok(Entry {
            name: name.to_owned(),
            config: self.clone(),
            target,
            sign_in,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn entry(change: Value) -> Result<Entry, String> {
        let mut entry = json!({
            "adapter": "openai-compatible",
            "format": "responses",
            "address": "https://gateway.example/base/",
            "service": Label::default(),
            "credential": { "kind": "api-key" },
            "models": { "example-large": {} },
        });
        for (name, value) in change.as_object().cloned().unwrap_or_default() {
            entry[name] = value;
        }
        serde_json::from_value::<GatewayEntry>(entry)
            .map_err(|error| error.to_string())?
            .checked("main")
    }

    #[test]
    fn an_entry_states_its_adapter_and_format_by_name() {
        let entry = entry(json!({})).unwrap();
        assert_eq!(entry.config.adapter.name(), "openai-compatible");
        assert_eq!(entry.config.format.name(), "responses");
        assert_eq!(entry.target.origin(), "https://gateway.example");
        assert_eq!(
            entry.target.path(WireFormat::Responses.path()),
            "/base/v1/responses"
        );
    }

    #[test]
    fn the_configuration_the_readme_shows_can_be_used() {
        let readme = include_str!("../README.md");
        let sample = readme.split("```json\n").nth(1).unwrap();
        let sample = sample.split("```").next().unwrap();
        let configuration: Configuration = serde_json::from_str(sample).unwrap();
        assert_eq!(configuration.gateways.len(), 2);
        for (name, entry) in &configuration.gateways {
            entry.checked(name).unwrap();
        }
    }

    #[test]
    fn a_formats_name_is_the_one_the_records_write() {
        for adapter in Adapter::ALL {
            for format in adapter.formats() {
                assert_eq!(serde_json::to_value(format).unwrap(), format.name());
            }
        }
    }

    #[test]
    fn an_owner_with_no_name_is_refused() {
        for credential in [
            json!({ "kind": "api-key", "variable": "MODEL_KEY", "owner": "" }),
            json!({ "kind": "api-key", "owner": "" }),
        ] {
            let problem = entry(json!({ "credential": credential })).unwrap_err();
            assert!(problem.contains("owner"), "{problem}");
        }
        let problem = entry(json!({
            "adapter": "codex", "format": "codex-responses",
            "credential": { "kind": "sign-in", "owner": "" },
            "sign_in": { "address": "https://sign-in.example", "client_id": "app_made_up" },
        }))
        .unwrap_err();
        assert!(problem.contains("owner"), "{problem}");
    }

    #[test]
    fn an_adapter_is_refused_a_format_it_does_not_speak() {
        let problem = entry(json!({ "format": "codex-responses" })).unwrap_err();
        assert!(problem.contains("does not speak"), "{problem}");
        let problem = entry(json!({ "adapter": "codex" })).unwrap_err();
        assert!(problem.contains("does not speak"), "{problem}");
    }

    #[test]
    fn a_member_the_configuration_does_not_define_is_refused() {
        let problem = entry(json!({ "fallback": "https://other.example" })).unwrap_err();
        assert!(problem.contains("unknown field"), "{problem}");
    }

    #[test]
    fn an_unencrypted_address_is_refused_unless_it_is_this_machine_or_stated() {
        let problem = entry(json!({ "address": "http://gateway.example" })).unwrap_err();
        assert!(problem.contains("plaintext"), "{problem}");
        assert!(entry(json!({ "address": "http://127.0.0.1:8080" })).is_ok());
        assert!(entry(json!({ "address": "http://localhost:8080" })).is_ok());
        assert!(entry(json!({ "address": "http://gateway.example", "plaintext": true })).is_ok());
    }

    #[test]
    fn an_address_with_a_user_name_a_query_or_another_scheme_is_refused() {
        for address in [
            "https://user:word@gateway.example",
            "https://gateway.example/v1?key=1",
            "ftp://gateway.example",
            "gateway.example",
        ] {
            assert!(entry(json!({ "address": address })).is_err(), "{address}");
        }
    }

    #[test]
    fn the_codex_adapter_takes_a_sign_in_and_no_price_table() {
        let codex = json!({
            "adapter": "codex",
            "format": "codex-responses",
            "credential": { "kind": "sign-in" },
            "sign_in": { "address": "https://sign-in.example", "client_id": "app_made_up" },
        });
        assert!(entry(codex.clone()).is_ok());
        let mut priced = codex.clone();
        priced["prices"] =
            json!({ "name": "list", "version": "1", "currency": "USD", "models": {} });
        assert!(entry(priced).unwrap_err().contains("subscription"));
        let mut keyed = codex.clone();
        keyed["credential"] = json!({ "kind": "api-key" });
        keyed.as_object_mut().unwrap().remove("sign_in");
        assert!(entry(keyed).unwrap_err().contains("sign-in"));
        let mut unaddressed = codex;
        unaddressed.as_object_mut().unwrap().remove("sign_in");
        assert!(entry(unaddressed).unwrap_err().contains("`sign_in`"));
    }

    #[test]
    fn compaction_is_refused_where_the_format_has_no_request_for_it() {
        let problem = entry(json!({
            "format": "chat-completions",
            "models": { "example-large": { "compaction": true } },
        }))
        .unwrap_err();
        assert!(problem.contains("compaction"), "{problem}");
    }

    #[test]
    fn a_price_that_is_not_a_number_of_zero_or_more_is_refused() {
        let problem = entry(json!({ "prices": {
            "name": "list", "version": "1", "currency": "USD",
            "models": { "example-large": {
                "input": -1.0, "output": 1.0, "cache_read": 0.1, "cache_write": 1.25 } },
        } }))
        .unwrap_err();
        assert!(problem.contains("input price"), "{problem}");
    }

    #[test]
    fn idle_bounds_default_separately_for_streaming_and_non_streaming_and_honor_overrides() {
        let defaults = Bounds::default();
        assert_eq!(defaults.idle_ms, DEFAULT_NON_STREAMING_IDLE_MS);
        assert_eq!(defaults.stream_idle_ms, None);
        assert_eq!(defaults.idle_ms_for(false), 600_000);
        assert_eq!(defaults.idle_ms_for(true), 120_000);

        let custom_idle = Bounds {
            idle_ms: 45_000,
            ..Bounds::default()
        };
        assert_eq!(custom_idle.idle_ms_for(false), 45_000);
        assert_eq!(custom_idle.idle_ms_for(true), 45_000);

        let split = Bounds {
            idle_ms: 45_000,
            stream_idle_ms: Some(15_000),
            ..Bounds::default()
        };
        assert_eq!(split.idle_ms_for(false), 45_000);
        assert_eq!(split.idle_ms_for(true), 15_000);

        // Explicit `idle_ms: 600_000` with omitted `stream_idle_ms` still uses
        // the 2-minute streaming default; deployments wanting 10-minute streams
        // must set `stream_idle_ms: 600_000`.
        let explicit_default_idle = entry(json!({ "bounds": { "idle_ms": 600_000 } })).unwrap();
        assert_eq!(
            explicit_default_idle.config.bounds.idle_ms_for(false),
            600_000
        );
        assert_eq!(
            explicit_default_idle.config.bounds.idle_ms_for(true),
            120_000
        );

        let ten_min_stream = entry(json!({
            "bounds": { "idle_ms": 600_000, "stream_idle_ms": 600_000 }
        }))
        .unwrap();
        assert_eq!(ten_min_stream.config.bounds.idle_ms_for(false), 600_000);
        assert_eq!(ten_min_stream.config.bounds.idle_ms_for(true), 600_000);

        let problem = entry(json!({ "bounds": { "stream_idle_ms": 0 } })).unwrap_err();
        assert!(problem.contains("bound"), "{problem}");
    }
}
