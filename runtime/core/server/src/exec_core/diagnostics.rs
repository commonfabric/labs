//! Reports execution sites without formatting application data or host errors.

use super::{InputId, PlanHash, SubscribeMessage, ViewId};
use crate::protocol::{self, call::Limit};
use commonfabric_core_exec::{
    Refusal,
    cfc::{ComponentProperty, withheld_properties},
    eval::member::Member,
};
use std::{
    collections::BTreeSet,
    error::Error,
    fmt,
    sync::{Mutex, PoisonError},
};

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
    fn name(&self) -> &'static str {
        match self.variant {
            Refusal::Denied(_) => "Denied",
            Refusal::Observed(_) => "Observed",
            Refusal::Fault(_) => "Fault",
            Refusal::InvalidInput => "InvalidInput",
            Refusal::Limit => "Limit",
            Refusal::Missing => "Missing",
            Refusal::Evidence => "Evidence",
            Refusal::Unsupported => "Unsupported",
            Refusal::Unavailable => "Unavailable",
            Refusal::Handler => "Handler",
        }
    }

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
        write!(f, "{} refused ({})", self.step, self.name())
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
    let variant = failure.map_or("HostError", Failure::name);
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

/// Reports a field that an instance does not give as its reader asks for it. The
/// reader's page shows only a gap. Each update of a page finds the same gaps for
/// each instance and reader, so the server writes the line once.
pub(crate) fn ungiven(reader: PlanHash, provider: PlanHash, member: Member) {
    static WRITTEN: Mutex<BTreeSet<Gap>> = Mutex::new(BTreeSet::new());
    let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
    if first(&mut written, (reader, provider, member)) {
        eprintln!("{}", ungiven_line(reader, provider, member));
    }
}

/// The reader, the provider and the field or query that the provider does not give.
type Gap = (PlanHash, PlanHash, Member);

/// How many gaps the server remembers. After that it starts over.
const GAPS: usize = 4096;

/// Whether `written` does not have the gap yet. Adds it.
fn first(written: &mut BTreeSet<Gap>, gap: Gap) -> bool {
    if written.contains(&gap) {
        return false;
    }
    if written.len() >= GAPS {
        written.clear();
    }
    written.insert(gap)
}

fn ungiven_line(reader: PlanHash, provider: PlanHash, member: Member) -> String {
    let [reader, provider] = [reader, provider].map(|plan| crate::auth::hex(&plan.0[..6]));
    let (kind, id) = match member {
        Member::Window(field) => ("export", field.0),
        Member::Method(query) => ("query", query.0),
    };
    format!("Export unavailable plan={provider} reader={reader} {kind}={id} reason=shape")
}

fn misfit_line(plan: PlanHash, input: InputId, unchecked: Option<u32>) -> String {
    let hash = crate::auth::hex(&plan.0[..6]);
    let reason = unchecked.map_or("reason=shape".into(), |field| {
        format!("field={field} reason=integrity")
    });
    format!("Wish unavailable plan={hash} input={} {reason}", input.0)
}

/// One delivery can check several plans and visit a property more than once.
/// Name each withheld property once per plan without logging its value (CLIENT-62).
pub(super) fn report_withheld<T>(deliver: impl FnOnce() -> T) -> T {
    let (result, properties) = withheld_properties(deliver);
    for (page, property) in properties {
        eprintln!(
            "{}",
            crate::auth::scrub_log_text(&withheld_line(page, &property))
        );
    }
    result
}

fn withheld_line(page: PlanHash, (component, property): &ComponentProperty) -> String {
    let hash = crate::auth::hex(&page.0[..6]);
    format!("Property withheld plan={hash} place={component} {property} reason=public-data-only")
}

#[cfg(test)]
mod tests {
    use super::{super::ExportFieldId, *};

    fn field(id: u32) -> Member {
        Member::Window(ExportFieldId(id))
    }

    #[test]
    fn a_missing_field_is_reported_once_for_its_reader_and_provider() {
        let plan = |n: u8| PlanHash([n; 32]);
        let mut written = BTreeSet::new();
        assert!(first(&mut written, (plan(1), plan(2), field(3))));
        assert!(!first(&mut written, (plan(1), plan(2), field(3))));
        assert!(first(&mut written, (plan(1), plan(2), field(4))));
        assert!(first(&mut written, (plan(2), plan(1), field(3))));
        for id in 0..=GAPS as u32 {
            first(&mut written, (plan(5), plan(6), field(id)));
            assert!(written.len() <= GAPS);
        }
    }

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
        let failure = Failure::new("pack", Refusal::Unavailable).at("projection", ViewId(1));
        assert_eq!(
            describe(&failure),
            "Execution refused phase=projection step=pack plan=abababababab view=1 error=Unavailable"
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
            misfit_line(PlanHash([0xab; 32]), InputId(3), None),
            "Wish unavailable plan=abababababab input=3 reason=shape"
        );
        assert_eq!(
            misfit_line(PlanHash([0xab; 32]), InputId(3), Some(7)),
            "Wish unavailable plan=abababababab input=3 field=7 reason=integrity"
        );
        assert_eq!(
            ungiven_line(PlanHash([0xab; 32]), PlanHash([0xcd; 32]), field(4)),
            "Export unavailable plan=cdcdcdcdcdcd reader=abababababab export=4 reason=shape"
        );
        assert_eq!(
            withheld_line(
                PlanHash([0xab; 32]),
                &("cf-copy-button".into(), "text".into())
            ),
            "Property withheld plan=abababababab place=cf-copy-button text reason=public-data-only"
        );
        let private = std::io::Error::other("private row value");
        assert_eq!(
            describe(&private),
            "Execution refused phase=delivery step=subscribe plan=abababababab view=99 error=HostError"
        );
    }
}
