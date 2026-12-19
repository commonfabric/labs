//! The two private descriptors of a runsc call (TOOL-22, TOOL-23).

use commonfabric_core_kernel::{self as kernel, Atom, IntegrityAtom};
use harness_records::{CallContext, EnforcementMode, Label};
use serde::Deserialize;
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const ANY_OF: &str = "gvisor.dev/gvisor/cfc/anyOf";

/// Runsc accepts opaque JSON atoms. A singleton clause travels as its
/// atom, and a longer clause as the fork's disjunction. Invocation inputs
/// can seed confidentiality alone. The full label stays in the manifest.
fn input_label(label: &Label) -> Value {
    let clauses: Vec<_> = label
        .0
        .confidentiality
        .iter()
        .map(|clause| match clause.as_slice() {
            [atom] => json!(atom),
            _ => json!({"type": ANY_OF, "anyOf": clause}),
        })
        .collect();
    json!({"confidentiality": clauses})
}

/// The trusted envelope on descriptor 3. Only cfcInputLabels seeds the
/// process. The remaining fields record the provenance of those inputs.
pub(super) fn context(
    call: &CallContext,
    tool: &str,
    cwd: &str,
    mode: EnforcementMode,
    sequence: u64,
    input: &Label,
) -> Value {
    let mut envelope = json!({
        "type": "cf-harness.cfc-invocation-context", "version": 1,
        "sequence": sequence, "runId": call.run, "toolId": tool, "toolOutputId": call.call,
        "createdAt": OffsetDateTime::now_utc().format(&Rfc3339).expect("UTC timestamp"),
        "operation": if tool == "bash" { "shell" } else { "command" },
        "cwd": cwd, "cfcEnforcementMode": mode,
        "runManifest": {"session": call.session, "conversation": call.conversation, "evidence": call.evidence, "delegate": call.delegate},
        "inputs": {"cwd": cwd},
    });
    if !input.0.confidentiality.is_empty() {
        let label = input_label(input);
        let mut entries = vec![json!({"path":["argv"],"label":label})];
        if tool != "bash" {
            entries.push(json!({"path":["stdin"],"label":label}));
        }
        envelope["cfcInputLabels"] = json!({"version":1,"entries":entries});
    }
    envelope
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    version: u32,
    container_id: String,
    cfc_taint: Taint,
}

#[derive(Deserialize)]
struct Taint {
    #[serde(rename = "xattrJSON")]
    xattr: Xattr,
    #[serde(default, deserialize_with = "summary")]
    string: Option<String>,
}

fn summary<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Xattr {
    #[serde(default)]
    confidentiality: Vec<Clause>,
    #[serde(default)]
    integrity: Vec<IntegrityAtom>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Clause {
    Single(Atom),
    Alternatives(Alternatives),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Alternatives {
    r#type: String,
    #[serde(rename = "anyOf")]
    atoms: Vec<Atom>,
}

/// Only a sidecar bound to the running container can vouch for its
/// output. Unknown atoms, absent evidence and inconsistent summaries
/// all give the loop an unlabeled outcome.
pub(super) fn result(bytes: &[u8], id: &str) -> Option<Label> {
    let record: Record = serde_json::from_slice(bytes).ok()?;
    if record.version != 1 || record.container_id != id {
        return None;
    }
    let taint = record.cfc_taint;
    let mut confidentiality = Vec::new();
    for clause in taint.xattr.confidentiality {
        confidentiality.push(match clause {
            Clause::Single(atom) => vec![atom],
            Clause::Alternatives(a) if a.r#type == ANY_OF && !a.atoms.is_empty() => a.atoms,
            _ => return None,
        });
    }
    let label = Label(kernel::Label {
        confidentiality,
        integrity: taint.xattr.integrity,
    });
    if let Some(value) = taint.string {
        let text = value.as_str();
        if text.trim().is_empty() || (text == "{conf: ⊤, integ: ∅}") != label.is_public() {
            return None;
        }
    }
    Some(label)
}

pub(super) fn admits(input: &Label, ceiling: &Label, release: Option<&Label>) -> bool {
    kernel::within_ceiling(&input.0, &ceiling.0)
        && release.is_none_or(|target| kernel::within_ceiling(&input.0, &target.0))
}

/// A reusable guest has to attest to public native reads. The host
/// accounts for the inputs sent over the lifetime of that guest separately.
pub(super) fn observation(
    native: Option<Label>,
    inputs: &Label,
    persistent: bool,
) -> Option<Label> {
    let mut label = native?;
    if persistent && !label.is_public() {
        return None;
    }
    harness_loop::include_inputs(&mut label, inputs);
    Some(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_write_seeds_both_the_path_and_contents() {
        let call: CallContext =
            serde_json::from_str(include_str!("../../records/examples/CallContext.read.json"))
                .unwrap();
        let envelope = context(
            &call,
            "write_file",
            "/",
            EnforcementMode::EnforceExplicit,
            1,
            &call.ceiling,
        );
        let entries = &envelope["cfcInputLabels"]["entries"];
        assert_eq!(entries[0]["path"], json!(["argv"]));
        assert_eq!(
            entries[1],
            json!({"path":["stdin"],"label":input_label(&call.ceiling)})
        );
    }

    #[test]
    fn a_reused_guest_keeps_inputs_and_needs_public_native_attestation() {
        let mut inputs = Label::default();
        for user in ["ada", "bea", "ada"] {
            let input =
                serde_json::from_value(json!({"confidentiality":[[{"user":user}]],"integrity":[]}))
                    .unwrap();
            harness_loop::include_inputs(&mut inputs, &input);
        }
        harness_loop::include_inputs(&mut inputs, &Label::default());
        assert_eq!(inputs.0.confidentiality.len(), 2);
        assert_eq!(
            observation(Some(Label::default()), &inputs, true),
            Some(inputs.clone())
        );
        assert_eq!(observation(None, &inputs, true), None);
        assert_eq!(observation(Some(inputs.clone()), &inputs, true), None);
        assert_eq!(
            observation(Some(inputs.clone()), &Label::default(), false),
            Some(inputs)
        );
    }

    #[test]
    fn tool_7_only_a_bound_readable_record_gives_a_label() {
        let parse = |taint| {
            result(
                &serde_json::to_vec(&json!({"version":1,"containerId":"c","cfcTaint":taint}))
                    .unwrap(),
                "c",
            )
        };
        assert_eq!(parse(json!({"xattrJSON": {}})), Some(Label::default()));
        for taint in [
            json!({}),
            json!({"string":"{conf: ⊤, integ: ∅}"}),
            json!({"xattrJSON":{"confidentiality":null}}),
            json!({"xattrJSON":{"integrity":[{}]}}),
            json!({"xattrJSON":{"extra":[]}}),
            json!({"xattrJSON":{},"string":"secret"}),
            json!({"xattrJSON":{},"string":5}),
            json!({"xattrJSON":{},"string":null}),
            json!({"xattrJSON":{"confidentiality":[{"user":"a"}]},"string":"{conf: ⊤, integ: ∅}"}),
        ] {
            assert_eq!(parse(taint), None);
        }
        assert_eq!(result(b"", "c"), None);
        assert_eq!(
            result(
                br#"{"version":1,"containerId":"x","cfcTaint":{"xattrJSON":{}}}"#,
                "c"
            ),
            None
        );
        let label: Label = serde_json::from_value(
            json!({"confidentiality":[[{"user":"a"},{"user":"b"}],[{"user":"c"}]],"integrity":[]}),
        )
        .unwrap();
        assert_eq!(parse(json!({"xattrJSON":input_label(&label)})), Some(label));
    }
}
