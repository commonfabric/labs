//! Every label operation of the loop. Each is a call of the kernel, and no
//! other module of the harness reads what a label holds (AGENT-3).

use commonfabric_core_kernel as kernel;
use harness_records::{Label, PromptEvidence, PromptRole, StatedOrigin};

use crate::config::Capture;

/// The clearance test: whether a reader whose bound is `bound` may hold
/// something with the label `value`. Every test of a label against a
/// ceiling or a destination in the harness is a call of this function.
///
/// It is the kernel's `can_write(value, bound)`. The kernel is to gain a
/// function `within_ceiling(label, ceiling)` beside `can_write`, and this
/// body becomes a call of it when it does.
fn clears(value: &Label, bound: &Label) -> bool {
    kernel::can_write(&value.0, &bound.0)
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
pub(crate) fn join(a: &Label, b: &Label) -> Label {
    Label(kernel::join_labels(&a.0, &b.0))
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

/// Whether the kernel accepts `evidence` as the binding of a direct command
/// whose bytes have the digest `digest`, against the capture the host made
/// on the surface, for a session whose ceiling is `ceiling`.
/// RULING-PENDING(LABEL-101) covers the kernel's function (AGENT-50).
pub(crate) fn accepts(
    evidence: &PromptEvidence,
    capture: &Capture,
    digest: [u8; 32],
    ceiling: &Label,
) -> bool {
    let presented: kernel::PromptSlotBound = evidence.clone().into();
    presented.influence.value_digest == digest
        && kernel::verify_prompt_slot_bound(
            &presented,
            Some(&capture.bound),
            kernel::PromptSlotRole::DirectCommand,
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
