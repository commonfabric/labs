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

/// Whether something with the label `value` may be shown to a reader whose
/// bound is `bound`: a model under its session's ceiling (AGENT-27), or a
/// child under its parent's (AGENT-39).
pub(crate) fn within(value: &Label, bound: &Label) -> bool {
    kernel::within_ceiling(&value.0, &bound.0)
}

/// The leaf model receives labeled data under the observation policy (§18.3).
pub(crate) fn observable(value: &Label, ceiling: &Label) -> bool {
    value.0.within_observation(&ceiling.0)
}

/// A capture can only attest the role of the effective input.
pub(crate) fn accepts_role(value: &Label, role: PromptRole) -> bool {
    !value.0.has_caveat() || role == PromptRole::Quote
}

/// Checks the recipient before a tool call or model request is sent.
pub(crate) fn may_send(value: &Label, to: harness_records::Recipient) -> bool {
    kernel::Recipient::from(to).may_send(&value.0)
}

pub(crate) fn join(a: &Label, b: &Label) -> Label {
    a.join(b)
}

/// Includes the confidentiality of inputs retained by a service without
/// letting those inputs vouch for its output.
pub fn include_inputs(label: &mut Label, inputs: &Label) {
    label.0.confidentiality = join(label, inputs).0.confidentiality;
}

/// A presented capture can add source constraints even when it cannot
/// authorize this turn.
pub(crate) fn include_caveats(label: &mut Label, captured: &Label) {
    if captured.0.has_caveat() {
        include_inputs(label, captured);
    }
}

/// The label the kernel gives an external ingest of the origin a provider
/// states, on top of the confidentiality the configuration gives the
/// provider. RULING-PENDING(LABEL-102) covers the kernel's function. `None`
/// where the kernel accepts no such ingest (TOOL-8).
pub fn ingest(stated: &StatedOrigin, default: Option<&Label>) -> Option<Label> {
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
/// holds accepted evidence. The effective label includes the host's inputs
/// and the prompt declaration (AGENT-50).
pub(crate) fn role(label: &Label, stated: PromptRole, accepted: bool) -> PromptRole {
    if !accepts_role(label, stated) {
        return PromptRole::Quote;
    }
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
        include_inputs(&mut label, &prompt.label());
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
        fits &= within(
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
    fn caveated_inputs_are_quotes_and_stay_on_writes() {
        let mut label = Label::default();
        let mut source = Label::default();
        source.0.confidentiality.push(vec![kernel::Atom::Caveat {
            kind: kernel::PROMPT_RISK.into(),
            source: [42; 32],
        }]);
        include_inputs(&mut label, &source);
        for requested in [
            PromptRole::Context,
            PromptRole::DirectCommand,
            PromptRole::Quote,
        ] {
            assert_eq!(role(&label, requested, true), PromptRole::Quote);
            assert_eq!(role(&label, requested, false), PromptRole::Quote);
        }
        assert!(observable(&label, &Label::default()));
        assert!(!within(&label, &Label::default()));
        assert!(within(&label, &source));
        assert_eq!(write_label(&label, None, false, &[]).label, source);
    }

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
