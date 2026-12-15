//! Usage and cost (AGENT-23, AH-USAGE-1 to AH-USAGE-6).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{AttemptId, CallId, RunId};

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
    /// The model that was called.
    pub model: String,
    /// The counters the service reported.
    pub tokens: TokenCounts,
    /// The cost the service reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost: Option<Money>,
    /// The cost the harness estimated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost: Option<CostEstimate>,
}

/// What consumed the usage of a record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UsageSource {
    /// An attempt of one of the run's own model requests.
    Attempt(AttemptId),
    /// A model call inside the provider of a tool call (TOOL-6).
    Call(CallId),
}

/// The usage of one attempt or of one tool call (AH-USAGE-1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageRecord {
    /// What consumed it.
    pub source: UsageSource,
    /// The gateway adapter that reported it, for an attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
    /// What was consumed.
    pub usage: Usage,
}

/// Why a total has no cost (AH-USAGE-5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CostGap {
    /// A record under the total has no cost.
    IncompleteCoverage,
    /// The price table has no price for a model under the total.
    UnsupportedPricing,
    /// The service did not report what a cost is computed from.
    MissingDetail,
    /// A counter under the total cannot be used.
    InvalidCounters,
}

/// The cost of a total: an amount, or the reason there is none
/// (AH-USAGE-5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CostTotal {
    /// Every record under the total has a cost that can be added.
    Total(Money),
    /// Some record under the total lacks one.
    Absent(CostGap),
}

/// A total over usage records.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageTotal {
    /// The number of records under the total.
    pub records: u64,
    /// The sum of each counter over the records that reported it. A counter
    /// no record reported is absent.
    pub tokens: TokenCounts,
    /// The total of the costs the services reported.
    pub reported_cost: CostTotal,
    /// The total of the costs the harness estimated.
    pub estimated_cost: CostTotal,
}

/// A run's usage, without its children and with them (AH-USAGE-2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunUsage {
    /// The usage of the run's own model requests and tool calls.
    pub direct: UsageTotal,
    /// The usage of the run and of every child under it, with each child
    /// counted once.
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
