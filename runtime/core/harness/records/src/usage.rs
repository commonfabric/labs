//! Usage and cost (AGENT-23, AH-USAGE-1 to AH-USAGE-6).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AttemptId, CallId, ProviderName, RunId};

/// The counters a model service reported. A counter the service did not
/// report is absent and is never zero, and each keeps the meaning its
/// service documents (AH-USAGE-1, AH-USAGE-3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TokenCounts {
    /// Input tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    /// Output tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    /// Tokens read from a cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    /// Tokens written to a cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    /// Reasoning tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
}

/// An amount of money.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Money {
    /// The amount.
    pub amount: f64,
    /// The currency.
    pub currency: String,
}

/// A cost the harness estimated from a price table (AH-USAGE-4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CostEstimate {
    /// The amount.
    pub amount: f64,
    /// The currency.
    pub currency: String,
    /// The price table the estimate was made with.
    pub price_table: String,
    /// The version of the price table.
    pub price_table_version: String,
}

/// What one model call consumed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    /// The model that was called, as its reporter names it: for an attempt
    /// of the session's own, the one the session selected; for a model call
    /// inside a tool provider, the one the provider states.
    pub model: String,
    /// The model the service says answered, where it says so. A service
    /// often reports a more specific name than the one selected, and a name
    /// that differs is not a failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_model: Option<String>,
    /// The counters the service reported.
    pub tokens: TokenCounts,
    /// The cost the service reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost: Option<Money>,
    /// The cost the harness estimated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost: Option<CostEstimate>,
    /// Why the harness estimated no cost, where it estimated none and had
    /// a price table to estimate with (AH-USAGE-4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_gap: Option<CostGap>,
}

/// What consumed the usage of a record, and who reported it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum UsageSource {
    /// An attempt of one of the run's own model requests (AGENT-23).
    Attempt {
        /// The attempt.
        attempt: AttemptId,
        /// The gateway adapter that reported the usage.
        adapter: String,
    },
    /// A model call inside the provider of a tool call (TOOL-6).
    Call {
        /// The tool call.
        call: CallId,
        /// The provider that reported the usage.
        provider: ProviderName,
    },
}

/// The usage of one attempt or of one tool call (AH-USAGE-1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageRecord {
    /// What consumed it.
    pub source: UsageSource,
    /// What was consumed.
    pub usage: Usage,
}

/// Who reported a counter. A counter keeps the meaning its reporter
/// documents (AH-USAGE-3).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CounterSource {
    /// A gateway adapter, for the run's own model requests.
    Adapter(String),
    /// A tool provider, for the model calls inside it.
    Provider(ProviderName),
}

/// The counters of the records that one source reported. Counters of two
/// sources are never added, because no adapter states that they mean the
/// same (AGENT-23, AH-USAGE-3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TokenTotal {
    /// Who reported the counters.
    pub source: CounterSource,
    /// The number of records under the total.
    pub records: u64,
    /// The sum of each counter over the records that reported it. A counter
    /// no record reported is absent.
    pub tokens: TokenCounts,
}

/// Why a total has no cost (AH-USAGE-5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CostGap {
    /// The total has no records under it, so it has no currency to state an
    /// amount in.
    NoRecords,
    /// A record under the total has no cost.
    IncompleteCoverage,
    /// The price table has no price for a model under the total.
    UnsupportedPricing,
    /// The service did not report what a cost is computed from.
    MissingDetail,
    /// A counter under the total cannot be used.
    InvalidCounters,
    /// The costs under the total cannot be added: they are in different
    /// currencies, or were estimated with different price tables or
    /// different versions of one.
    Incompatible,
}

/// The total of the costs that services reported: an amount, or the reason
/// there is none (AH-USAGE-5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CostTotal {
    /// Every record under the total has a reported cost, all in one
    /// currency.
    Total(Money),
    /// Some record under the total lacks a cost that can be added.
    Absent(CostGap),
}

/// The total of the costs the harness estimated: an amount with the price
/// table it was estimated with, or the reason there is none (AH-USAGE-4,
/// AH-USAGE-5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EstimateTotal {
    /// Every record under the total has an estimate, all in one currency
    /// and from one version of one price table.
    Total(CostEstimate),
    /// Some record under the total lacks an estimate that can be added.
    Absent(CostGap),
}

/// A total over usage records.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageTotal {
    /// The number of records under the total.
    pub records: u64,
    /// The counters, with one entry for each source that reported any. A
    /// run's own model requests are under their adapters, and the model
    /// calls inside tool providers are under their providers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<TokenTotal>,
    /// The total of the costs the services reported.
    pub reported_cost: CostTotal,
    /// The total of the costs the harness estimated.
    pub estimated_cost: EstimateTotal,
}

/// A run's usage. Each total states which records are under it, and the
/// run's own usage is kept apart from its children's (AH-USAGE-2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunUsage {
    /// The usage of the run's own model requests: its records of the kind
    /// `attempt`.
    pub direct: UsageTotal,
    /// The usage of the model calls inside the providers of the run's tool
    /// calls: its records of the kind `call` (TOOL-6).
    pub tool_calls: UsageTotal,
    /// The usage of the run and of every child under it: the records of
    /// `direct` and of `tool_calls`, and the same records of each child,
    /// with each record counted once.
    pub with_children: UsageTotal,
}

/// The usage of one run, as an entry of a session's ledger.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunUsageEntry {
    /// The run.
    pub run: RunId,
    /// The run's records, in the order they were recorded.
    pub records: Vec<UsageRecord>,
    /// The run's totals.
    pub totals: RunUsage,
}
