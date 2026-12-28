//! Reports execution sites without formatting application data or host errors.

use super::{InputId, PlanHash, SubscribeMessage, ViewId};
use crate::protocol::{self, call::Limit};
use commonfabric_core_exec::Refusal;
use std::{error::Error, fmt};

#[derive(Debug)]
pub(super) struct Failure {
    phase: Option<&'static str>,
    step: &'static str,
    view: Option<ViewId>,
    variant: Refusal,
    /// The limit that ended the evaluation, and whether the reader may learn
    /// which one it was (READ-20).
    bound: Option<(Limit, u64, bool)>,
}

impl Failure {
    pub fn new(step: &'static str, variant: Refusal) -> Self {
        Self {
            phase: None,
            step,
            view: None,
            variant,
            bound: None,
        }
    }

    pub fn at(self, phase: &'static str, view: ViewId) -> Self {
        Self {
            phase: Some(phase),
            view: Some(view),
            ..self
        }
    }

    pub fn reached(self, bound: Option<(Limit, u64)>, visible: bool) -> Self {
        Self {
            bound: bound.map(|(limit, value)| (limit, value, visible)),
            ..self
        }
    }
}

/// What the reader of a refused view is told.
pub(super) fn refusal(error: &(dyn Error + 'static)) -> protocol::Refusal {
    match error.downcast_ref::<Failure>().and_then(|f| f.bound) {
        Some((limit, value, true)) => protocol::Refusal::Limit { limit, value },
        _ => protocol::Refusal::Refused,
    }
}

/// Whether the reader is told the limit that ended the evaluation.
pub(super) fn names_limit(error: &(dyn Error + 'static)) -> bool {
    matches!(refusal(error), protocol::Refusal::Limit { .. })
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} refused ({:?})", self.step, self.variant)
    }
}

impl Error for Failure {}

fn diagnostic(
    plan: Option<PlanHash>,
    view: Option<ViewId>,
    phase: &'static str,
    step: &'static str,
    error: &(dyn Error + 'static),
) -> String {
    let failure = error.downcast_ref::<Failure>();
    let phase = failure.and_then(|f| f.phase).unwrap_or(phase);
    let step = failure.map_or(step, |f| f.step);
    let variant = failure.map_or_else(|| "HostError".into(), |f| format!("{:?}", f.variant));
    let view = failure
        .and_then(|f| f.view)
        .or(view)
        .map_or_else(|| "none".into(), |v| v.0.to_string());
    let hash = plan.map_or_else(|| "unknown".into(), |hash| crate::auth::hex(&hash.0[..6]));
    let bound = failure
        .and_then(|f| f.bound)
        .map_or_else(String::new, |(limit, value, _)| {
            format!(" limit={} value={value}", limit.name())
        });
    format!(
        "Execution refused phase={phase} step={step} plan={hash} view={view} error={variant}{bound}"
    )
}

/// XSPACE-48. A parameterized method can require a scan even if the
/// final result is a single record. Report only verified plan metadata.
pub(crate) fn query_cost(provider: &commonfabric_core_exec::VerifiedPlan<'_>, view: ViewId) {
    use commonfabric_core_ir::plan::Operator;
    let id = provider.views[&view].query;
    let query = &provider.queries[&id];
    if !query
        .nodes
        .iter()
        .any(|n| matches!(n.operator, Operator::Scan { .. }))
    {
        return;
    }
    let cost = if commonfabric_core_verify::member_lookup(provider, id).is_some() {
        "eligible snapshots build a reader index on first use, otherwise expect a scan"
    } else {
        "no matching provider index, expect a scan"
    };
    let hash = crate::auth::hex(&provider.hash().0[..6]);
    eprintln!(
        "Instance query binding plan={hash} view={} cost={cost}",
        view.0
    );
}

pub(super) fn report(
    plan: Option<PlanHash>,
    view: Option<ViewId>,
    phase: &'static str,
    step: &'static str,
    error: &(dyn Error + 'static),
) {
    eprintln!(
        "{}",
        crate::auth::scrub_log_text(&diagnostic(plan, view, phase, step, error))
    );
}

pub(crate) fn subscription(
    request: &SubscribeMessage,
    step: &'static str,
    error: &(dyn Error + 'static),
) {
    report(None, Some(ViewId(request.view)), "delivery", step, error);
}

/// Records why a provider is unavailable. Its reader sees only the refusal.
pub(crate) fn provider(error: &(dyn Error + 'static)) {
    report(None, None, "composition", "provider", error);
}

/// Reports an instance that lacks what its reader requires (VIEW-80). The page
/// shows only a gap.
pub(crate) fn unfit(error: &super::composition::Unfit) {
    eprintln!("{}", unfit_line(error.reader, error.provider));
}

fn unfit_line(reader: PlanHash, provider: PlanHash) -> String {
    let short = |plan: PlanHash| crate::auth::hex(&plan.0[..6]);
    format!(
        "Instance unavailable plan={} provider={} reason=shape",
        short(reader),
        short(provider)
    )
}

/// Reports that a read reached the most instances that it may compose, so that
/// the references beyond them are unavailable. The page shows only gaps.
pub(crate) fn left_out(instance: &[u8; 32], limit: usize) {
    eprintln!(
        "Instances left out instance={} limit={limit}",
        crate::auth::redacted_space(instance)
    );
}

/// Reports a wish for another type than the one on offer (VIEW-79). The page
/// shows only a gap. The line has the numbers of the input and of a field whose
/// required integrity nothing checks, and not their names, because not everyone
/// who reads the log may read the pattern's source.
pub(super) fn misfit(plan: PlanHash, input: InputId, unchecked: Option<u32>) {
    eprintln!("{}", misfit_line(plan, input, unchecked));
}

fn misfit_line(plan: PlanHash, input: InputId, unchecked: Option<u32>) -> String {
    let hash = crate::auth::hex(&plan.0[..6]);
    let reason = unchecked.map_or("reason=shape".into(), |field| {
        format!("field={field} reason=integrity")
    });
    format!("Wish unavailable plan={hash} input={} {reason}", input.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_use_only_plan_metadata_and_fixed_variants() {
        let describe = |error: &(dyn Error + 'static)| {
            diagnostic(
                Some(PlanHash([0xab; 32])),
                Some(ViewId(99)),
                "delivery",
                "subscribe",
                error,
            )
        };
        let failure = Failure::new("pack", Refusal::Refused).at("projection", ViewId(1));
        assert_eq!(
            describe(&failure),
            "Execution refused phase=projection step=pack plan=abababababab view=1 error=Refused"
        );
        let limited = |visible| {
            Failure::new("read_view", Refusal::Limit)
                .at("projection", ViewId(1))
                .reached(Some((Limit::Rows, 65_536)), visible)
        };
        assert_eq!(
            describe(&limited(false)),
            "Execution refused phase=projection step=read_view plan=abababababab view=1 error=Limit limit=rows value=65536"
        );
        let named = protocol::Refusal::Limit {
            limit: Limit::Rows,
            value: 65_536,
        };
        assert_eq!(refusal(&limited(true)), named);
        assert!(names_limit(&limited(true)) && !names_limit(&limited(false)));
        assert_eq!(refusal(&limited(false)), protocol::Refusal::Refused);
        assert_eq!(refusal(&failure), protocol::Refusal::Refused);
        assert_eq!(
            unfit_line(PlanHash([0xab; 32]), PlanHash([0xcd; 32])),
            "Instance unavailable plan=abababababab provider=cdcdcdcdcdcd reason=shape"
        );
        assert_eq!(
            misfit_line(PlanHash([0xab; 32]), InputId(3), None),
            "Wish unavailable plan=abababababab input=3 reason=shape"
        );
        assert_eq!(
            misfit_line(PlanHash([0xab; 32]), InputId(3), Some(7)),
            "Wish unavailable plan=abababababab input=3 field=7 reason=integrity"
        );
        let private = std::io::Error::other("private row value");
        assert_eq!(
            describe(&private),
            "Execution refused phase=delivery step=subscribe plan=abababababab view=99 error=HostError"
        );
    }
}
