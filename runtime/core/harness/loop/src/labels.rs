//! Every label operation of the loop. Each is a call of the kernel, and no
//! other module of the harness reads what a label holds (AGENT-3).

use commonfabric_core_kernel as kernel;
use harness_records::{Label, PromptEvidence, PromptRole, StatedOrigin};

use crate::config::Capture;

/// A declaration keeps its clause and alternative multiplicities across
/// retries. An absent declaration differs from a public one.
pub fn same_prompt(
    a: &Option<harness_records::Confidentiality>,
    b: &Option<harness_records::Confidentiality>,
) -> bool {
    let ordered = |label: &harness_records::Confidentiality| {
        let mut clauses = label.0.clone();
        for clause in &mut clauses {
            clause.sort_unstable();
        }
        clauses.sort_unstable();
        clauses
    };
    a.as_ref().map(ordered) == b.as_ref().map(ordered)
}

/// The clearance test: whether a reader whose bound is `bound` may hold
/// something with the label `value`. Every test of a label against a
/// ceiling or a destination in the harness is a call of this function, and
/// it is the kernel's `within_ceiling`.
fn clears(value: &Label, bound: &Label) -> bool {
    kernel::within_ceiling(&value.0, &bound.0)
}

/// Whether something with the label `value` may be shown to a reader whose
/// bound is `bound`: a model under its session's ceiling (AGENT-27), or a
/// child under its parent's (AGENT-39).
pub(crate) fn within(value: &Label, bound: &Label) -> bool {
    clears(value, bound)
}

/// Whether content with the label `value` may be sent to a destination with
/// the label `destination` (AGENT-56).
pub(crate) fn flows(value: &Label, destination: &Label) -> bool {
    clears(value, destination)
}

/// The join of two labels (AGENT-28).
///
/// The kernel's join holds every clause of both labels, so a clause that
/// both hold is there twice. A clause stated twice requires what it requires
/// once, and only the first is kept. A conversation that reads one thing a
/// thousand times then has the label of having read it once, and the label
/// each of its events records does not grow with their number (AGENT-45).
pub(crate) fn join(a: &Label, b: &Label) -> Label {
    let mut joined = kernel::join_labels(&a.0, &b.0);
    // A clause is a choice among its atoms, so their order says nothing.
    let same = |one: &Vec<kernel::Atom>, other: &Vec<kernel::Atom>| {
        one.iter().all(|atom| other.contains(atom)) && other.iter().all(|atom| one.contains(atom))
    };
    let mut held: Vec<Vec<kernel::Atom>> = Vec::with_capacity(joined.confidentiality.len());
    for clause in joined.confidentiality.drain(..) {
        if !held.iter().any(|known| same(known, &clause)) {
            held.push(clause);
        }
    }
    joined.confidentiality = held;
    Label(joined)
}

/// Includes the confidentiality of inputs retained by a service without
/// letting those inputs vouch for its output.
pub fn include_inputs(label: &mut Label, inputs: &Label) {
    label.0.confidentiality = join(label, inputs).0.confidentiality;
}

pub(crate) fn include_prompt(label: &mut Label, prompt: &harness_records::Confidentiality) {
    include_inputs(
        label,
        &Label(kernel::Label {
            confidentiality: prompt.0.clone(),
            integrity: Vec::new(),
        }),
    );
}

/// The label the kernel gives an external ingest of the origin a provider
/// states, on top of the confidentiality the configuration gives the
/// provider. RULING-PENDING(LABEL-102) covers the kernel's function. `None`
/// where the kernel accepts no such ingest (TOOL-8).
pub(crate) fn ingest(stated: &StatedOrigin, default: Option<&Label>) -> Option<Label> {
    let stamp = kernel::IngestStamp {
        authenticated_origin: stated.authenticated.clone().map(Into::into),
        received_at: stated.received_at.clone(),
        value_digest: stated.value_digest.to_bytes(),
        confidentiality: default
            .map(|label| label.0.confidentiality.clone())
            .unwrap_or_default(),
    };
    kernel::external_ingest_label(&stated.origin.clone().into(), &stamp).map(Label)
}

/// Whether the kernel accepts `evidence` as the binding of a prompt part
/// whose bytes have the digest `digest`, against the capture the host made
/// on the surface, for a session whose ceiling is `ceiling`.
/// RULING-PENDING(LABEL-101) covers the kernel's function (AGENT-50).
pub(crate) fn accepts(
    evidence: &PromptEvidence,
    role: PromptRole,
    capture: &Capture,
    digest: [u8; 32],
    ceiling: &Label,
) -> bool {
    let presented: kernel::PromptSlotBound = evidence.clone().into();
    presented.influence.value_digest == digest
        && kernel::verify_prompt_slot_bound(
            &presented,
            Some(&capture.bound),
            role.into(),
            &ceiling.0,
            &capture.floor,
        )
}

/// The role of a part whose sender stated `stated`, given whether the part
/// holds accepted evidence. A direct command with none is context, and no
/// other role changes (AGENT-50).
pub(crate) fn role(stated: PromptRole, accepted: bool) -> PromptRole {
    match stated {
        PromptRole::DirectCommand if !accepted => PromptRole::Context,
        other => other,
    }
}

/// Every verified prompt slot contributes provenance to a complete write.
/// Command authority is checked separately.
pub(crate) fn write_label(
    conversation: &Label,
    prompt: Option<&harness_records::Confidentiality>,
    assumed: bool,
    bindings: &[PromptEvidence],
) -> harness_records::WriteLabel {
    let mut label = Label::default();
    include_inputs(&mut label, conversation);
    if let Some(prompt) = prompt {
        include_prompt(&mut label, prompt);
    }
    let known = prompt.is_some() && !assumed;
    if known {
        label.0.integrity = bindings
            .iter()
            .map(|p| kernel::IntegrityAtom::PromptSlotInfluence(Box::new(p.influence.0.clone())))
            .collect();
    }
    harness_records::WriteLabel {
        label,
        complete: (!known).then_some(false),
    }
}

#[derive(PartialEq, Eq)]
pub(crate) enum SinkVerdict {
    Fits,
    Exceeds,
    Unknown,
    None,
}

/// Clearance under every writing ceiling is clearance under their meet.
/// A missing sink or integrity floor takes precedence over a partial result.
pub(crate) fn batch<'a>(
    input: &harness_records::WriteLabel,
    rows: impl Iterator<
        Item = Option<(
            &'a harness_records::ToolDescriptor,
            Option<&'a harness_records::Sink>,
        )>,
    >,
) -> SinkVerdict {
    use harness_records::ToolEffect;
    let mut fits = true;
    let mut writes = false;
    for row in rows {
        let Some((tool, sink)) = row else {
            return SinkVerdict::None;
        };
        if tool.effect == ToolEffect::Read {
            continue;
        }
        let Some(sink) =
            sink.filter(|s| tool.effect == ToolEffect::Change && s.integrity.is_empty())
        else {
            return SinkVerdict::None;
        };
        writes = true;
        fits &= flows(
            &input.label,
            &Label(kernel::Label {
                confidentiality: sink.confidentiality.0.clone(),
                integrity: Vec::new(),
            }),
        );
    }
    if !writes {
        SinkVerdict::None
    } else if input.complete == Some(false) {
        SinkVerdict::Unknown
    } else if fits {
        SinkVerdict::Fits
    } else {
        SinkVerdict::Exceeds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_45_a_choice_among_the_same_readers_is_held_once_in_any_order() {
        let label = |users: &[&str]| -> Label {
            let clause: Vec<serde_json::Value> = users
                .iter()
                .map(|user| serde_json::json!({ "user": user }))
                .collect();
            serde_json::from_value(
                serde_json::json!({ "confidentiality": [clause], "integrity": [] }),
            )
            .unwrap()
        };
        let one = label(&["ada", "bea"]);
        assert_eq!(join(&one, &label(&["bea", "ada"])), one);
        for other in [label(&["ada"]), label(&["ada", "carol"])] {
            assert_eq!(join(&one, &other).0.confidentiality.len(), 2);
        }
    }
}
