//! Every label operation of the loop. Each is a call of the kernel, and no
//! other module of the harness reads what a label holds (AGENT-3).

use commonfabric_core_kernel as kernel;
use harness_records::{Digest, Label, PromptEvidence, PromptRole, StatedOrigin};

use crate::config::Capture;
use crate::provider::Fetch;

/// The fetches among `fetches`, each with the digest of the bytes it
/// received, whose bytes the file with digest `file` holds (§18.3.4). Only a
/// fetch whose addresses are of the form a fetch receipt takes is stated.
pub(crate) fn file_fetches(fetches: &[(Digest, Fetch)], file: &Digest) -> Vec<Fetch> {
    fetches
        .iter()
        .filter(|(digest, fetch)| {
            digest == file
                && std::iter::once(&fetch.url)
                    .chain(&fetch.redirects)
                    .chain([&fetch.final_url])
                    .all(|address| kernel::valid_fetch_url(address))
        })
        .map(|(_, fetch)| fetch.clone())
        .collect()
}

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
    clears(&observed(value), bound)
}

/// `value` as a ceiling judges it. A clause all of whose alternatives are a
/// web page's caveats answers to the reader's observation policy, which the
/// caveats its ceiling lists stand for, and any other clause to the ceiling
/// alone (CFC §13.13.19.4). So such a clause is judged without its caveats,
/// and a caveat a ceiling lists admits no clause that holds anything else.
fn observed(value: &Label) -> Label {
    let mut value = value.clone();
    for clause in &mut value.0.confidentiality {
        if !clause.iter().all(page_caveat) {
            clause.retain(|atom| !page_caveat(atom));
        }
    }
    value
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

/// The web-page caveats of `label`'s clauses: prompt-injection risk and
/// prompt influence, sourced by a web page (CFC §5.6.1).
pub(crate) fn web_page_caveats(label: &Label) -> Vec<kernel::Atom> {
    label
        .0
        .confidentiality
        .iter()
        .flatten()
        .filter(|atom| {
            matches!(atom, kernel::Atom::Caveat {
                kind,
                source: kernel::CaveatSource::WebPage(_),
            } if kind == kernel::PROMPT_INJECTION || kind == kernel::PROMPT_INFLUENCE)
        })
        .cloned()
        .collect()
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

/// `ceiling`, with each of `atoms` as a clause of its own: what a mediator
/// lists in a session's ceiling (AGENT-60).
pub(crate) fn listed<'a>(
    ceiling: &Label,
    atoms: impl IntoIterator<Item = &'a kernel::Atom>,
) -> Label {
    let mut listed = ceiling.clone();
    listed
        .0
        .confidentiality
        .extend(atoms.into_iter().map(|atom| vec![atom.clone()]));
    listed
}

/// Whether `atom` is one of a web page's caveats, which answer to an
/// agent's observation policy rather than to its ceiling (CFC §13.13.19.4).
pub(crate) fn page_caveat(atom: &kernel::Atom) -> bool {
    matches!(atom, kernel::Atom::Caveat { kind, .. }
        if kernel::WEB_PAGE_CAVEATS.contains(&kind.as_str()))
}

/// The alternative R-fetch-prompt adds to the person's words in
/// `conversation`, the session (CFC §18.3.4, WF6).
pub(crate) fn fetch_task(subject: &str, conversation: &str) -> kernel::Atom {
    kernel::Atom::Resource {
        class: "web-fetch-task".into(),
        subject: subject.into(),
        scope: [("conversation".to_string(), conversation.to_string())].into(),
    }
}

/// `label` with the `web-fetch-task` alternative of `conversation` beside
/// each clause that admits `User(subject)`, guarded by `FetchPromptCovered`
/// for the text whose digest is `text_digest` on the consent of `intent`:
/// what R-fetch-prompt gives the words of a direct command, which the loop
/// has masked of card numbers (AGENT-61, CFC §18.3.4).
pub(crate) fn with_fetch_task(
    label: &Label,
    subject: &str,
    conversation: &str,
    text_digest: &str,
    intent: &str,
) -> Label {
    let person = kernel::Atom::User(subject.into());
    let task = fetch_task(subject, conversation);
    let mut label = label.clone();
    for clause in &mut label.0.confidentiality {
        if clause.contains(&person) && !clause.contains(&task) {
            clause.push(task.clone());
        }
    }
    label
        .0
        .integrity
        .push(kernel::IntegrityAtom::FetchPromptCovered {
            text_digest: text_digest.to_owned(),
            conversation: conversation.to_owned(),
            intent_id: intent.to_owned(),
        });
    label
}

/// Whether `atom` is an alternative the public web's ceiling admits in
/// `conversation`: the material-risk caveat of a web fetch, whatever its
/// source, or the `web-fetch-task` alternative of `conversation`. It admits
/// no influence caveat, which code discharges on the request first
/// (CFC §18.3.4, WF6).
pub(crate) fn public_web_admits(conversation: &str, atom: &kernel::Atom) -> bool {
    match atom {
        kernel::Atom::Caveat { kind, .. } => kind == kernel::PROMPT_INJECTION,
        kernel::Atom::Resource { class, scope, .. } => {
            class == "web-fetch-task"
                && scope.get("conversation").map(String::as_str) == Some(conversation)
        }
        _ => false,
    }
}

/// The influence caveats of `label`: the clauses that hold nothing else,
/// which code discharges on the request of an anonymous fetch.
pub(crate) fn influence_caveats(label: &Label) -> Vec<kernel::Atom> {
    let influence = |atom: &kernel::Atom| matches!(atom, kernel::Atom::Caveat { kind, .. } if kind == kernel::PROMPT_INFLUENCE);
    let mut caveats: Vec<kernel::Atom> = Vec::new();
    for clause in &label.0.confidentiality {
        if !clause.is_empty() && clause.iter().all(influence) {
            for atom in clause {
                if !caveats.contains(atom) {
                    caveats.push(atom.clone());
                }
            }
        }
    }
    caveats
}

/// The assessments by which code discharges the influence caveats of
/// `label` on the request of an anonymous fetch of `address`, which carries
/// no cookie, credential, client certificate or body (§8.10.5, WF6).
pub(crate) fn request_assessments(
    label: &Label,
    address: &str,
) -> Vec<harness_records::CaveatAssessment> {
    let value_ref = harness_records::Digest::of(address.as_bytes());
    influence_caveats(label)
        .into_iter()
        .filter_map(|atom| match atom {
            kernel::Atom::Caveat {
                kind,
                source: kernel::CaveatSource::WebPage(page),
            } => Some(harness_records::CaveatAssessment {
                kind,
                source: page,
                sink: "web.fetch".into(),
                sink_class: "action".into(),
                value_ref: value_ref.clone(),
                purpose: "stateless".into(),
                result: "supported".into(),
            }),
            _ => None,
        })
        .collect()
}

/// Whether a request of an anonymous fetch may leave a node of
/// `conversation` whose control context is `label`: once its influence
/// caveats are discharged, each clause has an alternative the public web's
/// ceiling admits. The ceiling is fixed: no destination's configured label
/// widens it.
pub(crate) fn request_may_leave(conversation: &str, label: &Label) -> bool {
    let discharged = influence_caveats(label);
    label
        .0
        .confidentiality
        .iter()
        .filter(|clause| !clause.iter().all(|atom| discharged.contains(atom)))
        .all(|clause| {
            clause
                .iter()
                .any(|atom| public_web_admits(conversation, atom))
        })
}

/// `label` with `Resource{class, subject, scope: {browsingScope}}` added as
/// an alternative to each clause that admits `User(subject)`: what R-prompt
/// gives the words of a direct command (CFC §13.13.19.10, AGENT-58).
pub(crate) fn with_task(label: &Label, class: &str, subject: &str, scope: &str) -> Label {
    let person = kernel::Atom::User(subject.into());
    let task = kernel::Atom::Resource {
        class: class.into(),
        subject: subject.into(),
        scope: [("browsingScope".to_string(), scope.to_string())].into(),
    };
    let mut tasked = label.clone();
    for clause in &mut tasked.0.confidentiality {
        if clause.contains(&person) && !clause.contains(&task) {
            clause.push(task.clone());
        }
    }
    tasked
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

/// Whether a part whose sender stated the label `stated` says a delegate
/// wrote it for the person (CFC §4.9.6).
pub(crate) fn delegated(stated: Option<&Label>) -> bool {
    stated.is_some_and(|label| {
        label
            .0
            .integrity
            .iter()
            .any(|atom| matches!(atom, kernel::IntegrityAtom::AuthoredFor { .. }))
    })
}
