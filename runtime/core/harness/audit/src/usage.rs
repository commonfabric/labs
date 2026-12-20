//! Recompute counters and costs from the log. A provider's counters are
//! meaningful only within that provider, and missing numbers stay missing.

use harness_records::*;

use crate::{Result, require};

fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a?.checked_add(b?)
}

fn prices<K: PartialEq>(
    items: impl Iterator<Item = std::result::Result<(K, f64), CostGap>>,
) -> std::result::Result<(K, f64), CostGap> {
    items
        .reduce(|left, right| {
            let (key, amount) = left?;
            let (other, more) = right?;
            if key != other {
                return Err(CostGap::Incompatible);
            }
            let total = amount + more;
            if !total.is_finite() || amount < 0.0 || more < 0.0 {
                return Err(CostGap::InvalidCounters);
            }
            Ok((key, total))
        })
        .unwrap_or(Err(CostGap::NoRecords))
}

fn single(record: &UsageRecord) -> UsageTotal {
    let source = match &record.source {
        UsageSource::Attempt { adapter, .. } => CounterSource::Adapter(adapter.clone()),
        UsageSource::Call { provider, .. } => CounterSource::Provider(provider.clone()),
    };
    let u = &record.usage;
    let tokens = (u.tokens != TokenCounts::default()).then(|| TokenTotal {
        source,
        records: 1,
        tokens: u.tokens.clone(),
    });
    let reported_cost = match &u.reported_cost {
        Some(m) if m.amount >= 0.0 => CostTotal::Total(m.clone()),
        Some(_) => CostTotal::Absent(CostGap::InvalidCounters),
        None => CostTotal::Absent(CostGap::IncompleteCoverage),
    };
    let estimated_cost = match &u.estimated_cost {
        Some(m) if m.amount >= 0.0 => EstimateTotal::Total(m.clone()),
        Some(_) => EstimateTotal::Absent(CostGap::InvalidCounters),
        None => EstimateTotal::Absent(u.estimate_gap.unwrap_or(CostGap::IncompleteCoverage)),
    };
    UsageTotal {
        records: 1,
        tokens: tokens.into_iter().collect(),
        reported_cost,
        estimated_cost,
    }
}

fn check(total: &UsageTotal, parts: &[&UsageTotal]) -> Result<()> {
    let parts: Vec<_> = parts.iter().filter(|p| p.records != 0).collect();
    let mut tokens: Vec<TokenTotal> = Vec::new();
    for item in parts.iter().flat_map(|p| &p.tokens) {
        if let Some(t) = tokens.iter_mut().find(|t| t.source == item.source) {
            t.records = t
                .records
                .checked_add(item.records)
                .ok_or("AH-USAGE-2: counter overflow")?;
            let a = &mut t.tokens;
            let b = &item.tokens;
            a.input = add(a.input, b.input);
            a.output = add(a.output, b.output);
            a.cache_read = add(a.cache_read, b.cache_read);
            a.cache_write = add(a.cache_write, b.cache_write);
            a.reasoning = add(a.reasoning, b.reasoning);
        } else {
            tokens.push(item.clone());
        }
    }
    let reported = |t: &UsageTotal| match &t.reported_cost {
        CostTotal::Total(m) => Ok((m.currency.clone(), m.amount)),
        CostTotal::Absent(gap) => Err(*gap),
    };
    let estimated = |t: &UsageTotal| match &t.estimated_cost {
        EstimateTotal::Total(m) => Ok((
            (
                m.currency.clone(),
                m.price_table.clone(),
                m.price_table_version.clone(),
            ),
            m.amount,
        )),
        EstimateTotal::Absent(gap) => Err(*gap),
    };
    require(
        parts
            .iter()
            .try_fold(0_u64, |n, p| n.checked_add(p.records))
            == Some(total.records)
            && tokens == total.tokens
            && prices(parts.iter().map(|p| reported(p))) == reported(total)
            && prices(parts.iter().map(|p| estimated(p))) == estimated(total),
        "AH-USAGE-2: inconsistent total",
    )
}

pub(super) fn ledger<'a>(
    entry: Option<&'a RunUsageEntry>,
    run: &RunId,
    records: &[&UsageRecord],
    children: impl Iterator<Item = &'a UsageTotal>,
    report: Option<&'a RunUsage>,
) -> Result<()> {
    let entry = entry.ok_or("RUN-18: missing usage")?;
    let totals = &entry.totals;
    require(
        entry.run == *run
            && entry.records.iter().eq(records.iter().copied())
            && report.is_none_or(|r| r == totals),
        "AH-USAGE-2: usage ledger",
    )?;
    let (own, tools): (Vec<_>, Vec<_>) = records
        .iter()
        .copied()
        .partition(|r| matches!(r.source, UsageSource::Attempt { .. }));
    for (total, items) in [(&totals.direct, own), (&totals.tool_calls, tools)] {
        let parts: Vec<_> = items.into_iter().map(single).collect();
        check(total, &parts.iter().collect::<Vec<_>>())?;
    }
    let mut combined = vec![&totals.direct, &totals.tool_calls];
    combined.extend(children);
    check(&totals.with_children, &combined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_total_cannot_invent_a_counter_or_a_price() {
        let example: UsageLedger = serde_json::from_str(include_str!(
            "../../records/examples/UsageLedger.session.json"
        ))
        .unwrap();
        let part = single(&example.runs[0].records[0]);
        check(&part, &[&part]).unwrap();
        let mut changed = part.clone();
        changed.tokens[0].tokens.input = None;
        assert!(check(&changed, &[&part]).is_err());
        let mut changed = part.clone();
        changed.estimated_cost = EstimateTotal::Absent(CostGap::IncompleteCoverage);
        assert!(check(&changed, &[&part]).is_err());
    }
}
