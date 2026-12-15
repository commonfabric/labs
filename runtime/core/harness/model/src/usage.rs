//! Usage: the counters a model service reports, and the estimate of a cost
//! (AGENT-23, AH-USAGE-1 to AH-USAGE-4).
//!
//! A counter the service does not report stays absent and is never written
//! as zero. No counter is added to or taken from another: the estimate
//! works out the input tokens no cache served only where the entry states
//! how the service counts cached tokens, and the record keeps the counters
//! as they were reported.

use harness_records::{CostEstimate, CostGap, Money, TokenCounts, Usage, WireFormat};
use serde_json::Value;

use crate::config::{CacheCounters, PriceTable};

/// What a response reports of its use.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reported {
    pub(crate) usage: Usage,
    /// The tokens the context held, as the service counted them.
    pub(crate) context_tokens: Option<u64>,
}

/// A counter: a whole number of zero or more. Anything else is absent.
fn counter(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value.as_u64().or_else(|| {
        let number = value.as_f64()?;
        // The greatest count as a float is one more than itself, so a
        // number has to be below it.
        (number >= 0.0 && number.fract() == 0.0 && number < u64::MAX as f64)
            .then_some(number as u64)
    })
}

/// How the entry prices the use of its models.
#[derive(Clone, Copy)]
pub(crate) struct Pricing<'a> {
    pub(crate) table: Option<&'a PriceTable>,
    pub(crate) cache_counters: CacheCounters,
}

/// The estimate of a cost from a price table, or why there is none
/// (AH-USAGE-4). An estimate needs a price for the model and each of the
/// four counters it is made from. `unusable` says that the service wrote
/// one of them as something other than a count.
fn estimate(
    table: &PriceTable,
    cache_counters: CacheCounters,
    model: &str,
    tokens: &TokenCounts,
    unusable: bool,
) -> Result<CostEstimate, CostGap> {
    let prices = table.models.get(model).ok_or(CostGap::UnsupportedPricing)?;
    if unusable {
        return Err(CostGap::InvalidCounters);
    }
    let stated = |counter: Option<u64>| counter.ok_or(CostGap::MissingDetail);
    let (input, output) = (stated(tokens.input)?, stated(tokens.output)?);
    let (read, write) = (stated(tokens.cache_read)?, stated(tokens.cache_write)?);
    let split = match cache_counters {
        // Counters that claim more cached tokens than input tokens
        // contradict each other, and no estimate is made from them.
        CacheCounters::WithinInput => input
            .checked_sub(read)
            .and_then(|rest| rest.checked_sub(write))
            .map(|uncached| (uncached, input)),
        CacheCounters::BesideInput => input
            .checked_add(read)
            .and_then(|sum| sum.checked_add(write))
            .map(|all| (input, all)),
    };
    let (uncached, all_input) = split.ok_or(CostGap::InvalidCounters)?;
    let (input_multiplier, output_multiplier) = match &prices.long_context {
        Some(long) if all_input > long.above_input_tokens => {
            (long.input_multiplier, long.output_multiplier)
        }
        _ => (1.0, 1.0),
    };
    // The prices are for a million tokens. The division comes last, so the
    // sum is made of whole numbers of tokens times their prices.
    let priced = |count: u64, price: f64| count as f64 * price;
    let amount = (input_multiplier
        * (priced(uncached, prices.input)
            + priced(read, prices.cache_read)
            + priced(write, prices.cache_write))
        + output_multiplier * priced(output, prices.output))
        / 1_000_000.0;
    if !amount.is_finite() {
        return Err(CostGap::InvalidCounters);
    }
    Ok(CostEstimate {
        amount,
        currency: table.currency.clone(),
        price_table: table.name.clone(),
        price_table_version: table.version.clone(),
    })
}

/// Reads the `usage` member of a response. `model` is the model the request
/// selected, which the estimate is priced by, and `observed` the one the
/// service says it used. A response with no usage object reports nothing.
pub(crate) fn read(
    format: WireFormat,
    usage: Option<&Value>,
    model: &str,
    observed: Option<&str>,
    pricing: Pricing<'_>,
) -> Option<Reported> {
    let usage = usage?.as_object()?;
    let (input, output, input_details, output_details) = match format {
        WireFormat::Responses | WireFormat::CodexResponses => (
            "input_tokens",
            "output_tokens",
            "input_tokens_details",
            "output_tokens_details",
        ),
        WireFormat::ChatCompletions => (
            "prompt_tokens",
            "completion_tokens",
            "prompt_tokens_details",
            "completion_tokens_details",
        ),
    };
    let detail = |details: &str, name: &str| counter(usage.get(details)?.get(name));
    let tokens = TokenCounts {
        input: counter(usage.get(input)),
        output: counter(usage.get(output)),
        cache_read: detail(input_details, "cached_tokens"),
        cache_write: detail(input_details, "cache_write_tokens"),
        reasoning: detail(output_details, "reasoning_tokens"),
    };
    let reported_cost = usage
        .get("cost_usd")
        .and_then(Value::as_f64)
        .filter(|amount| amount.is_finite() && *amount >= 0.0)
        .map(|amount| Money {
            amount,
            currency: "USD".into(),
        });
    // The service's own total is the size of the context where it reports
    // one. Otherwise the size is the input and the output, which both
    // formats define the total as.
    // Where cached tokens are counted beside the input, a size without
    // them would be too small, so it is absent when one is not reported.
    let context_tokens = counter(usage.get("total_tokens")).or_else(|| {
        let beside = match pricing.cache_counters {
            CacheCounters::WithinInput => 0,
            CacheCounters::BesideInput => tokens.cache_read?.checked_add(tokens.cache_write?)?,
        };
        tokens
            .input?
            .checked_add(tokens.output?)?
            .checked_add(beside)
    });
    let written = |value: Option<&Value>| value.is_some_and(|value| !value.is_null());
    let cached = |name: &str| {
        usage
            .get(input_details)
            .and_then(|details| details.get(name))
    };
    let unusable = [
        (usage.get(input), tokens.input),
        (usage.get(output), tokens.output),
        (cached("cached_tokens"), tokens.cache_read),
        (cached("cache_write_tokens"), tokens.cache_write),
    ]
    .into_iter()
    .any(|(value, counted)| written(value) && counted.is_none());
    let estimated = pricing
        .table
        .map(|table| estimate(table, pricing.cache_counters, model, &tokens, unusable));
    let (estimated_cost, estimate_gap) = match estimated {
        Some(Ok(estimate)) => (Some(estimate), None),
        Some(Err(gap)) => (None, Some(gap)),
        // With no price table there is nothing to estimate with, and no
        // gap to explain.
        None => (None, None),
    };
    Some(Reported {
        usage: Usage {
            model: model.to_owned(),
            observed_model: observed.map(str::to_owned),
            tokens,
            reported_cost,
            estimated_cost,
            estimate_gap,
        },
        context_tokens,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn table() -> PriceTable {
        serde_json::from_value(json!({
            "name": "example-list",
            "version": "2026-01",
            "currency": "USD",
            "models": { "example-large": {
                "input": 2.0, "output": 10.0, "cache_read": 0.2, "cache_write": 2.5,
                "long_context": {
                    "above_input_tokens": 1000, "input_multiplier": 2.0, "output_multiplier": 1.5,
                },
            } },
        }))
        .unwrap()
    }

    const NONE: Pricing<'static> = Pricing {
        table: None,
        cache_counters: CacheCounters::WithinInput,
    };

    #[test]
    fn each_counter_of_the_responses_format_is_read_into_its_own_field() {
        let reported = read(
            WireFormat::Responses,
            Some(&json!({
                "input_tokens": 100, "output_tokens": 20, "total_tokens": 120,
                "input_tokens_details": { "cached_tokens": 60, "cache_write_tokens": 10 },
                "output_tokens_details": { "reasoning_tokens": 7 },
            })),
            "example-large",
            None,
            NONE,
        )
        .unwrap();
        assert_eq!(
            reported.usage.tokens,
            TokenCounts {
                input: Some(100),
                output: Some(20),
                cache_read: Some(60),
                cache_write: Some(10),
                reasoning: Some(7),
            }
        );
        assert_eq!(reported.usage.model, "example-large");
        assert_eq!(reported.context_tokens, Some(120));
    }

    #[test]
    fn each_counter_of_the_chat_format_is_read_into_its_own_field() {
        let reported = read(
            WireFormat::ChatCompletions,
            Some(&json!({
                "prompt_tokens": 100, "completion_tokens": 20,
                "prompt_tokens_details": { "cached_tokens": 60 },
                "completion_tokens_details": { "reasoning_tokens": 7 },
            })),
            "example-large",
            None,
            NONE,
        )
        .unwrap();
        assert_eq!(
            reported.usage.tokens,
            TokenCounts {
                input: Some(100),
                output: Some(20),
                cache_read: Some(60),
                cache_write: None,
                reasoning: Some(7),
            }
        );
        assert_eq!(reported.context_tokens, Some(120));
    }

    #[test]
    fn a_counter_that_is_not_reported_stays_absent() {
        for name in ["input_tokens", "output_tokens"] {
            let mut usage = json!({ "input_tokens": 5, "output_tokens": 3 });
            usage.as_object_mut().unwrap().remove(name);
            let reported = read(WireFormat::Responses, Some(&usage), "m", None, NONE).unwrap();
            let tokens = &reported.usage.tokens;
            assert_eq!(tokens.input.is_none(), name == "input_tokens");
            assert_eq!(tokens.output.is_none(), name == "output_tokens");
            assert_eq!(tokens.cache_read, None);
            assert_eq!(tokens.cache_write, None);
            assert_eq!(tokens.reasoning, None);
            assert_eq!(reported.context_tokens, None);
            let written = serde_json::to_value(&reported.usage).unwrap();
            assert_eq!(written["tokens"].as_object().unwrap().len(), 1, "{written}");
        }
    }

    #[test]
    fn a_counter_that_is_not_a_whole_number_of_zero_or_more_is_absent() {
        let reported = read(
            WireFormat::Responses,
            Some(&json!({
                "input_tokens": -4, "output_tokens": 2.5,
                "input_tokens_details": { "cached_tokens": "9" },
                "output_tokens_details": { "reasoning_tokens": 3.0 },
            })),
            "m",
            None,
            NONE,
        )
        .unwrap();
        assert_eq!(
            reported.usage.tokens,
            TokenCounts {
                reasoning: Some(3),
                ..TokenCounts::default()
            }
        );
    }

    #[test]
    fn a_count_that_no_counter_can_hold_is_absent() {
        // 2 to the power of 64, as a service could write it.
        let usage: Value =
            serde_json::from_str("{\"input_tokens\":18446744073709551616,\"output_tokens\":4.0}")
                .unwrap();
        let tokens = read(WireFormat::Responses, Some(&usage), "m", None, NONE)
            .unwrap()
            .usage
            .tokens;
        assert_eq!((tokens.input, tokens.output), (None, Some(4)));
    }

    #[test]
    fn a_size_beside_the_input_is_absent_without_each_count_it_needs() {
        let size = |details: Value| {
            let pricing = Pricing {
                table: None,
                cache_counters: CacheCounters::BesideInput,
            };
            let usage = json!({ "input_tokens": 30, "output_tokens": 20,
                "input_tokens_details": details });
            read(WireFormat::Responses, Some(&usage), "m", None, pricing)
                .unwrap()
                .context_tokens
        };
        assert_eq!(
            size(json!({ "cached_tokens": 5, "cache_write_tokens": 1 })),
            Some(56)
        );
        assert_eq!(size(json!({ "cached_tokens": 5 })), None);
        assert_eq!(size(json!({ "cache_write_tokens": 1 })), None);
        assert_eq!(
            size(json!({ "cached_tokens": u64::MAX, "cache_write_tokens": 1 })),
            None
        );
    }

    #[test]
    fn a_response_with_no_usage_object_reports_nothing() {
        assert_eq!(read(WireFormat::Responses, None, "m", None, NONE), None);
        assert_eq!(
            read(WireFormat::Responses, Some(&json!(null)), "m", None, NONE),
            None
        );
        assert_eq!(
            read(WireFormat::Responses, Some(&json!(12)), "m", None, NONE),
            None
        );
    }

    #[test]
    fn cached_tokens_are_neither_added_to_nor_taken_from_the_input_tokens() {
        let reported = read(
            WireFormat::Responses,
            Some(&json!({
                "input_tokens": 100, "output_tokens": 0,
                "input_tokens_details": { "cached_tokens": 60, "cache_write_tokens": 10 },
            })),
            "m",
            None,
            NONE,
        )
        .unwrap();
        assert_eq!(reported.usage.tokens.input, Some(100));
        assert_eq!(reported.usage.tokens.cache_read, Some(60));
        assert_eq!(reported.usage.tokens.cache_write, Some(10));
    }

    #[test]
    fn a_reported_cost_is_kept_apart_from_an_estimate() {
        let table = table();
        let reported = read(
            WireFormat::Responses,
            Some(&json!({
                "input_tokens": 100, "output_tokens": 20, "cost_usd": 0.5,
                "input_tokens_details": { "cached_tokens": 60, "cache_write_tokens": 10 },
            })),
            "example-large",
            None,
            Pricing {
                table: Some(&table),
                cache_counters: CacheCounters::WithinInput,
            },
        )
        .unwrap();
        assert_eq!(
            reported.usage.reported_cost,
            Some(Money {
                amount: 0.5,
                currency: "USD".into()
            })
        );
        let estimate = reported.usage.estimated_cost.unwrap();
        // 30 uncached at 2, 60 read at 0.2, 10 written at 2.5, 20 output
        // at 10, each for a million.
        let expected = (30.0 * 2.0 + 60.0 * 0.2 + 10.0 * 2.5 + 20.0 * 10.0) / 1_000_000.0;
        assert!((estimate.amount - expected).abs() < 1e-12, "{estimate:?}");
        assert_eq!(estimate.price_table, "example-list");
        assert_eq!(estimate.price_table_version, "2026-01");
        assert_eq!(estimate.currency, "USD");
    }

    #[test]
    fn a_missing_estimate_states_why() {
        let table = table();
        let pricing = Pricing {
            table: Some(&table),
            cache_counters: CacheCounters::WithinInput,
        };
        let whole = json!({
            "input_tokens": 100, "output_tokens": 20,
            "input_tokens_details": { "cached_tokens": 60, "cache_write_tokens": 10 },
        });
        let gap = |usage: &Value, model: &str| {
            let usage = read(WireFormat::Responses, Some(usage), model, None, pricing)
                .unwrap()
                .usage;
            assert_eq!(usage.estimated_cost.is_none(), usage.estimate_gap.is_some());
            usage.estimate_gap
        };
        assert_eq!(gap(&whole, "example-large"), None);
        assert_eq!(
            gap(&whole, "example-small"),
            Some(CostGap::UnsupportedPricing)
        );
        for pointer in [
            "/input_tokens",
            "/output_tokens",
            "/input_tokens_details/cached_tokens",
            "/input_tokens_details/cache_write_tokens",
        ] {
            let mut usage = whole.clone();
            *usage.pointer_mut(pointer).unwrap() = Value::Null;
            assert_eq!(
                gap(&usage, "example-large"),
                Some(CostGap::MissingDetail),
                "{pointer}"
            );
            *usage.pointer_mut(pointer).unwrap() = json!(-1);
            assert_eq!(
                gap(&usage, "example-large"),
                Some(CostGap::InvalidCounters),
                "{pointer}"
            );
        }
        let mut contradictory = whole.clone();
        contradictory["input_tokens_details"]["cached_tokens"] = json!(95);
        assert_eq!(
            gap(&contradictory, "example-large"),
            Some(CostGap::InvalidCounters)
        );
        // With no price table there is nothing to estimate with.
        let usage = read(WireFormat::Responses, Some(&whole), "m", None, NONE)
            .unwrap()
            .usage;
        assert_eq!((usage.estimated_cost, usage.estimate_gap), (None, None));
    }

    #[test]
    fn the_selected_and_the_observed_model_are_both_kept() {
        let usage = read(
            WireFormat::Responses,
            Some(&json!({ "input_tokens": 1 })),
            "example-large",
            Some("example-large-2026-11-20"),
            NONE,
        )
        .unwrap()
        .usage;
        assert_eq!(usage.model, "example-large");
        assert_eq!(
            usage.observed_model.as_deref(),
            Some("example-large-2026-11-20")
        );
    }

    #[test]
    fn a_long_context_is_priced_by_its_multipliers() {
        let table = table();
        let reported = read(
            WireFormat::Responses,
            Some(&json!({
                "input_tokens": 2000, "output_tokens": 100,
                "input_tokens_details": { "cached_tokens": 0, "cache_write_tokens": 0 },
            })),
            "example-large",
            None,
            Pricing {
                table: Some(&table),
                cache_counters: CacheCounters::WithinInput,
            },
        )
        .unwrap();
        let expected = (2.0 * 2000.0 * 2.0 + 1.5 * 100.0 * 10.0) / 1_000_000.0;
        let amount = reported.usage.estimated_cost.unwrap().amount;
        assert!((amount - expected).abs() < 1e-12, "{amount}");
    }

    #[test]
    fn counters_beside_the_input_are_priced_without_subtraction() {
        let table = table();
        let reported = read(
            WireFormat::Responses,
            Some(&json!({
                "input_tokens": 30, "output_tokens": 20,
                "input_tokens_details": { "cached_tokens": 60, "cache_write_tokens": 10 },
            })),
            "example-large",
            None,
            Pricing {
                table: Some(&table),
                cache_counters: CacheCounters::BesideInput,
            },
        )
        .unwrap();
        let expected = (30.0 * 2.0 + 60.0 * 0.2 + 10.0 * 2.5 + 20.0 * 10.0) / 1_000_000.0;
        let amount = reported.usage.estimated_cost.unwrap().amount;
        assert!((amount - expected).abs() < 1e-12, "{amount}");
        assert_eq!(reported.context_tokens, Some(120));
    }
}
