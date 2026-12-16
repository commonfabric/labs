//! The totals of a run's usage (AGENT-23).
//!
//! A total adds a counter only across records of one adapter or one
//! provider, and states a counter or a cost only where every record under
//! it reported one.

use harness_records::{
    Usage, UsageRecord, UsageTotal,
    usage::{
        CostEstimate, CostGap, CostTotal, CounterSource, EstimateTotal, Money, RunUsage,
        TokenCounts, TokenTotal, UsageSource,
    },
};

/// The total over no record.
pub(crate) fn empty() -> UsageTotal {
    UsageTotal {
        records: 0,
        tokens: Vec::new(),
        reported_cost: CostTotal::Absent(CostGap::NoRecords),
        estimated_cost: EstimateTotal::Absent(CostGap::NoRecords),
    }
}

/// The total over one record.
fn of(record: &UsageRecord) -> UsageTotal {
    let source = match &record.source {
        UsageSource::Attempt { adapter, .. } => CounterSource::Adapter(adapter.clone()),
        UsageSource::Call { provider, .. } => CounterSource::Provider(provider.clone()),
    };
    let valid = |amount: f64| amount.is_finite() && amount >= 0.0;
    let counts = &record.usage.tokens;
    let counted = [
        counts.input,
        counts.output,
        counts.cache_read,
        counts.cache_write,
        counts.reasoning,
    ]
    .iter()
    .any(Option::is_some);
    UsageTotal {
        records: 1,
        // A record that states no counter adds no source.
        tokens: if counted {
            vec![TokenTotal {
                source,
                records: 1,
                tokens: counts.clone(),
            }]
        } else {
            Vec::new()
        },
        reported_cost: match &record.usage.reported_cost {
            None => CostTotal::Absent(CostGap::IncompleteCoverage),
            Some(cost) if !valid(cost.amount) => CostTotal::Absent(CostGap::InvalidCounters),
            Some(cost) => CostTotal::Total(cost.clone()),
        },
        estimated_cost: match &record.usage.estimated_cost {
            // The record says why it has no estimate where the adapter had
            // a price table and could not use it (AH-USAGE-4).
            None => EstimateTotal::Absent(
                record
                    .usage
                    .estimate_gap
                    .unwrap_or(CostGap::IncompleteCoverage),
            ),
            Some(cost) if !valid(cost.amount) => EstimateTotal::Absent(CostGap::InvalidCounters),
            Some(cost) => EstimateTotal::Total(cost.clone()),
        },
    }
}

/// A counter of two totals of one source: stated only where both state it.
fn counter(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a?.checked_add(b?)
}

/// The total over the records of `a` and of `b`, where no record is under
/// both.
pub(crate) fn merge(a: UsageTotal, b: UsageTotal) -> UsageTotal {
    if a.records == 0 {
        return b;
    }
    if b.records == 0 {
        return a;
    }
    let mut tokens = a.tokens;
    for added in b.tokens {
        match tokens.iter_mut().find(|total| total.source == added.source) {
            Some(total) => {
                total.records += added.records;
                total.tokens = TokenCounts {
                    input: counter(total.tokens.input, added.tokens.input),
                    output: counter(total.tokens.output, added.tokens.output),
                    cache_read: counter(total.tokens.cache_read, added.tokens.cache_read),
                    cache_write: counter(total.tokens.cache_write, added.tokens.cache_write),
                    reasoning: counter(total.tokens.reasoning, added.tokens.reasoning),
                };
            }
            None => tokens.push(added),
        }
    }
    UsageTotal {
        records: a.records + b.records,
        tokens,
        reported_cost: match (a.reported_cost, b.reported_cost) {
            // Two finite costs can sum past every finite number.
            (CostTotal::Total(a), CostTotal::Total(b)) if a.currency == b.currency => {
                match a.amount + b.amount {
                    amount if amount.is_finite() => CostTotal::Total(Money {
                        amount,
                        currency: a.currency,
                    }),
                    _ => CostTotal::Absent(CostGap::InvalidCounters),
                }
            }
            (CostTotal::Total(_), CostTotal::Total(_)) => CostTotal::Absent(CostGap::Incompatible),
            (CostTotal::Absent(gap), _) | (_, CostTotal::Absent(gap)) => CostTotal::Absent(gap),
        },
        estimated_cost: match (a.estimated_cost, b.estimated_cost) {
            (EstimateTotal::Total(a), EstimateTotal::Total(b))
                if a.currency == b.currency
                    && a.price_table == b.price_table
                    && a.price_table_version == b.price_table_version =>
            {
                match a.amount + b.amount {
                    amount if amount.is_finite() => {
                        EstimateTotal::Total(CostEstimate { amount, ..a })
                    }
                    _ => EstimateTotal::Absent(CostGap::InvalidCounters),
                }
            }
            (EstimateTotal::Total(_), EstimateTotal::Total(_)) => {
                EstimateTotal::Absent(CostGap::Incompatible)
            }
            (EstimateTotal::Absent(gap), _) | (_, EstimateTotal::Absent(gap)) => {
                EstimateTotal::Absent(gap)
            }
        },
    }
}

/// The total over `records`.
pub(crate) fn total<'a>(records: impl IntoIterator<Item = &'a UsageRecord>) -> UsageTotal {
    records
        .into_iter()
        .fold(empty(), |total, record| merge(total, of(record)))
}

/// The three totals of a run: its own attempts, the model calls its
/// providers reported, and both with its children's, where `children` holds
/// each child's total with its own children.
pub fn run(records: &[UsageRecord], children: Vec<UsageTotal>) -> RunUsage {
    let attempt = |record: &&UsageRecord| matches!(record.source, UsageSource::Attempt { .. });
    let direct = total(records.iter().filter(attempt));
    let tool_calls = total(records.iter().filter(|record| !attempt(record)));
    let with_children = children
        .into_iter()
        .fold(merge(direct.clone(), tool_calls.clone()), merge);
    RunUsage {
        direct,
        tool_calls,
        with_children,
    }
}

/// What `records` are known to have cost in `currency`: for each, the cost
/// the service reported and otherwise the estimate. `None` where none has
/// either in that currency. A profile's limit on cost is tested against this
/// figure for the run with its children (AGENT-10). It leaves out what a
/// record does not state, where a total over that record states no cost at
/// all, so one attempt with no usage does not lift the limit.
pub(crate) fn spent<'a>(
    records: impl IntoIterator<Item = &'a UsageRecord>,
    currency: &str,
) -> Option<f64> {
    let valid = |amount: f64| amount.is_finite() && amount >= 0.0;
    records
        .into_iter()
        .filter_map(|record| {
            let usage = &record.usage;
            let reported = usage
                .reported_cost
                .as_ref()
                .filter(|cost| cost.currency == currency)
                .map(|cost| cost.amount);
            let estimated = usage
                .estimated_cost
                .as_ref()
                .filter(|cost| cost.currency == currency)
                .map(|cost| cost.amount);
            reported.or(estimated).filter(|amount| valid(*amount))
        })
        .reduce(|sum, amount| sum + amount)
}

/// The record of an attempt for which the service sent some part of a
/// response and no usage: every counter and every cost is absent, so a total
/// over it states no cost (AGENT-23).
pub(crate) fn unreported(model: &str) -> Usage {
    Usage {
        model: model.to_owned(),
        observed_model: None,
        tokens: TokenCounts::default(),
        reported_cost: None,
        estimated_cost: None,
        estimate_gap: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        adapter: &str,
        input: Option<u64>,
        cached: Option<u64>,
        cost: Option<f64>,
    ) -> UsageRecord {
        UsageRecord {
            source: UsageSource::Attempt {
                attempt: "attempt".into(),
                adapter: adapter.into(),
            },
            usage: Usage {
                model: "model".into(),
                tokens: TokenCounts {
                    input,
                    output: Some(1),
                    cache_read: cached,
                    cache_write: None,
                    reasoning: None,
                },
                reported_cost: cost.map(|amount| Money {
                    amount,
                    currency: "USD".into(),
                }),
                estimated_cost: None,
                estimate_gap: None,
                observed_model: None,
            },
        }
    }

    #[test]
    fn t_agent_20_a_total_over_an_attempt_with_no_cost_states_no_cost() {
        let records = [
            record("a", Some(10), Some(4), Some(0.5)),
            record("a", Some(5), None, None),
        ];

        let total = total(&records);

        assert_eq!(total.records, 2);
        assert_eq!(
            total.reported_cost,
            CostTotal::Absent(CostGap::IncompleteCoverage)
        );
        assert_eq!(
            total.estimated_cost,
            EstimateTotal::Absent(CostGap::IncompleteCoverage)
        );
        // A counter one record did not report is absent from the total, and
        // is not counted as zero.
        assert_eq!(total.tokens[0].tokens.input, Some(15));
        assert_eq!(total.tokens[0].tokens.cache_read, None);
    }

    #[test]
    fn agent_23_a_total_with_no_estimate_states_the_reason_its_record_gives() {
        let mut unpriced = record("a", Some(10), None, Some(0.5));
        unpriced.usage.estimate_gap = Some(CostGap::UnsupportedPricing);

        // The reason is the record's own, and it is the total's with a
        // record beside it that states none.
        assert_eq!(
            total(std::slice::from_ref(&unpriced)).estimated_cost,
            EstimateTotal::Absent(CostGap::UnsupportedPricing)
        );
        assert_eq!(
            total(&[unpriced, record("a", Some(5), None, None)]).estimated_cost,
            EstimateTotal::Absent(CostGap::UnsupportedPricing)
        );
    }

    #[test]
    fn agent_23_a_total_adds_no_counters_of_two_adapters() {
        let records = [
            record("a", Some(10), None, Some(0.5)),
            record("b", Some(7), None, Some(0.25)),
        ];

        let total = total(&records);

        let counts: Vec<(u64, Option<u64>)> = total
            .tokens
            .iter()
            .map(|total| (total.records, total.tokens.input))
            .collect();
        assert_eq!(counts, [(1, Some(10)), (1, Some(7))]);
        assert_eq!(
            total.reported_cost,
            CostTotal::Total(Money {
                amount: 0.75,
                currency: "USD".into()
            })
        );
    }

    #[test]
    fn agent_23_a_total_over_no_record_says_so() {
        let usage = run(&[], Vec::new());

        assert_eq!(
            usage.direct.reported_cost,
            CostTotal::Absent(CostGap::NoRecords)
        );
        assert_eq!(usage.with_children, empty());
    }

    #[test]
    fn agent_43_a_childs_usage_is_counted_once_and_only_with_children() {
        let own = [record("a", Some(10), None, Some(0.5))];
        let child = total(&[record("a", Some(3), None, Some(0.25))]);

        let usage = run(&own, vec![child]);

        assert_eq!(usage.direct.records, 1);
        assert_eq!(usage.with_children.records, 2);
        assert_eq!(usage.with_children.tokens[0].tokens.input, Some(13));
    }

    #[test]
    fn agent_10_what_is_known_to_be_spent_counts_where_a_total_states_no_cost() {
        let unstated = UsageRecord {
            usage: unreported("model"),
            ..record("a", None, None, None)
        };
        let records = [record("a", Some(10), None, Some(0.5)), unstated];

        let usage = run(&records, Vec::new());

        assert_eq!(
            usage.direct.reported_cost,
            CostTotal::Absent(CostGap::IncompleteCoverage)
        );
        assert_eq!(spent(&records, "USD"), Some(0.5));
        assert_eq!(spent(&records, "EUR"), None);
        assert_eq!(spent(&records[1..], "USD"), None);
    }

    #[test]
    fn agent_23_two_finite_costs_whose_sum_is_not_finite_state_no_cost() {
        let records = [
            record("a", Some(1), None, Some(f64::MAX)),
            record("a", Some(1), None, Some(f64::MAX)),
        ];

        let total = total(&records);

        assert_eq!(
            total.reported_cost,
            CostTotal::Absent(CostGap::InvalidCounters)
        );
        let estimate = |amount: f64| {
            let mut record = record("a", Some(1), None, None);
            record.usage.estimated_cost = Some(CostEstimate {
                amount,
                currency: "USD".into(),
                price_table: "table".into(),
                price_table_version: "1".into(),
            });
            record
        };
        let total = super::total(&[estimate(f64::MAX), estimate(f64::MAX)]);
        assert_eq!(
            total.estimated_cost,
            EstimateTotal::Absent(CostGap::InvalidCounters)
        );
    }

    #[test]
    fn agent_23_a_record_with_no_counter_adds_no_source() {
        let mut bare = record("a", None, None, None);
        bare.usage.tokens.output = None;

        let total = total(&[bare.clone()]);
        assert_eq!(total.records, 1);
        assert!(total.tokens.is_empty());

        let total = super::total(&[bare, record("b", Some(3), None, None)]);
        assert_eq!(total.records, 2);
        assert_eq!(total.tokens.len(), 1);
        assert_eq!(total.tokens[0].source, CounterSource::Adapter("b".into()));
    }
}
