//! The committed schemas and examples of the records crate (T-RUN-8), and
//! the records crate's parts of T-RUN-7 and T-RUN-14.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::PathBuf,
};

use commonfabric_core_address as address;
use commonfabric_core_kernel as kernel;
use harness_records::{
    Attachment, BUNDLE_FILE, CALLER_RECORD_MAX_BYTES, CallError, CapturedCommand, Class,
    Confidentiality, ConnectParams, ConnectionSecret, ContextReplacement, Cut,
    DescribedContextReplacement, DescribedLimits, DescribedNetwork, Digest, Disposition,
    EffectClass, Ending, Event, INDEX_FILE, Label, Limits, LoopClass, LoopTool, METHODS, Message,
    ModelView, NetworkPosture, Owed, PartContent, Profile, ProfileOwed, PromptEvidence, PromptPart,
    PromptRole, RECORDS, REPEATABLE_PROFILE_FIELDS, ReportedSource, ReportedSources, Request,
    ResultSchema, RunOutcome, SchemaPlace, SecretDigest, SentEvent, SentReport, SentRunOutcome,
    ShownEvent, ShownOutcome, ShownView, Snapshot, SourceRead, TerminalReport, ToolCallOutcome,
    ToolEffect, ToolOutcome, WithheldEvent, WorkerResult, bundle, index, label::KERNEL_FORMS,
    reencode, schema_revisions,
};
use serde_json::{Value, json};
use support::{Marks, Validator};

/// The variable that makes the schema test write the generated schemas.
const WRITE: &str = "HARNESS_RECORDS_WRITE_SCHEMAS";

fn crate_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn committed(file: &str) -> Value {
    let path = crate_directory().join("schemas").join(file);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// The text a schema file is committed as.
fn rendered(schema: &Value) -> String {
    serde_json::to_string_pretty(schema).unwrap() + "\n"
}

/// Every committed example: the schema its file is named for, the file's
/// name with the line for a file of lines, and the document's text.
fn examples() -> Vec<(String, String, String)> {
    let directory = crate_directory().join("examples");
    let mut names: Vec<String> = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let mut examples = Vec::new();
    for name in names {
        let text = fs::read_to_string(directory.join(&name)).unwrap();
        let schema = name.split('.').next().unwrap().to_string();
        if name.ends_with(".jsonl") {
            for (number, line) in text.lines().enumerate() {
                examples.push((
                    schema.clone(),
                    format!("{name}:{}", number + 1),
                    line.into(),
                ));
            }
        } else {
            assert!(name.ends_with(".json"), "{name} is not a JSON example");
            examples.push((schema, name, text));
        }
    }
    examples
}

#[test]
fn t_run_8_generated_schemas_equal_the_committed_ones() {
    let generated = [(BUNDLE_FILE, bundle()), (INDEX_FILE, index())];
    if std::env::var_os(WRITE).is_some() {
        for (file, schema) in &generated {
            fs::write(
                crate_directory().join("schemas").join(file),
                rendered(schema),
            )
            .unwrap();
        }
        return;
    }
    for (file, schema) in &generated {
        let path = crate_directory().join("schemas").join(file);
        let text = fs::read_to_string(&path).unwrap_or_default();
        assert!(
            text == rendered(schema),
            "`schemas/{file}` is not what the types generate. If the change to the types is \
             meant, give each changed record its next revision in `src/lib.rs`, then run \
             `{WRITE}=1 cargo test --workspace --test schemas` from `runtime/core` \
             and commit the files it writes.",
        );
    }
}

#[test]
fn t_run_8_the_index_lists_every_top_level_schema_of_the_bundle() {
    let bundle = committed(BUNDLE_FILE);
    let index = committed(INDEX_FILE);
    for record in index["records"].as_array().unwrap() {
        let name = record["name"].as_str().unwrap();
        assert!(
            bundle["$defs"].get(name).is_some(),
            "{name} is not in the bundle"
        );
        assert!(record["revision"].as_u64().unwrap() >= 1);
    }
    assert_eq!(index["records"].as_array().unwrap().len(), RECORDS.len());
}

#[test]
fn t_run_8_every_top_level_schema_has_an_example() {
    let examples = examples();
    for (name, _) in RECORDS {
        assert!(
            examples.iter().any(|(schema, _, _)| schema == name),
            "`examples/` holds no `{name}.*.json` or `{name}.*.jsonl`",
        );
    }
}

#[test]
fn t_run_8_every_example_validates_decodes_and_encodes_back_equal() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    for (schema, file, text) in examples() {
        let document: Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{file} is not JSON: {error}"));
        validator
            .check(&schema, &document)
            .unwrap_or_else(|refusal| panic!("{file} does not satisfy `{schema}`: {refusal}"));
        let encoded = reencode(&schema, &text)
            .unwrap_or_else(|error| panic!("{file} read as `{schema}`: {error}"));
        let encoded: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(encoded, document, "{file} does not encode back to itself");
    }
}

#[test]
fn t_run_8_each_result_of_an_example_connection_is_its_methods_result() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    // A request identifier is one connection's, so the pairs are a file's.
    let mut methods = BTreeMap::new();
    let mut answered = BTreeSet::new();
    for (schema, file, text) in examples() {
        if schema != "Message" {
            continue;
        }
        let connection = file.split(':').next().unwrap().to_string();
        match serde_json::from_str::<Message>(&text).unwrap() {
            Message::Request(request) => {
                let known =
                    methods.insert((connection, request.id.clone()), request.method.clone());
                assert!(known.is_none(), "{file} repeats a request identifier");
            }
            Message::Response(response) => {
                let method = methods
                    .get(&(connection, response.id.clone()))
                    .unwrap_or_else(|| panic!("{file} is the response to no request before it"));
                let Ok(result) = &response.result else {
                    continue;
                };
                let method = METHODS
                    .iter()
                    .find(|known| known.name == method)
                    .unwrap_or_else(|| panic!("{file} is a result of the unlisted `{method}`"));
                let document: Value = serde_json::from_str(result.text()).unwrap();
                validator
                    .check(method.result, &document)
                    .unwrap_or_else(|refusal| {
                        panic!("{file} is no result of `{}`: {refusal}", method.name)
                    });
                let encoded = reencode(method.result, result.text())
                    .unwrap_or_else(|error| panic!("{file} read as `{}`: {error}", method.result));
                let encoded: Value = serde_json::from_str(&encoded).unwrap();
                assert_eq!(encoded, document, "{file}");
                answered.insert(method.name);
            }
            _ => {}
        }
    }
    let listed: BTreeSet<&str> = METHODS.iter().map(|method| method.name).collect();
    assert_eq!(
        answered, listed,
        "the examples hold a result of every method"
    );
}

#[test]
fn t_run_8_the_examples_exercise_every_field_and_every_alternative() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let mut exercised = Marks::new();
    for (schema, _, text) in examples() {
        let document: Value = serde_json::from_str(&text).unwrap();
        exercised.extend(validator.check(&schema, &document).unwrap());
    }
    let missed: Vec<String> = validator
        .positions(KERNEL_FORMS)
        .difference(&exercised)
        .cloned()
        .collect();
    assert!(
        missed.is_empty(),
        "no example exercises these positions of the schemas:\n{}",
        missed.join("\n"),
    );
}

//
// Labels
//

fn atoms() -> Vec<kernel::Atom> {
    use kernel::{Atom, RuntimeEnvironment};
    let policy = kernel::PolicyRef {
        module: [1; 32],
        symbol: "release".into(),
        digest: [2; 32],
        space: [3; 32],
    };
    vec![
        Atom::User("did:key:ada".into()),
        Atom::Service("billing".into()),
        Atom::DisplayableToUser("did:key:ada".into()),
        Atom::Expires(1_800_000_000),
        Atom::Ttl(3_600),
        Atom::ModulePolicy(Box::new(policy)),
        Atom::Space([4; 32]),
        Atom::SpaceReader {
            space: [4; 32],
            principal: "did:key:bea".into(),
        },
        Atom::CustodySeal,
        Atom::Runtime {
            environment: RuntimeEnvironment::Local {
                device_id: "laptop".into(),
                platform: Some("macos".into()),
                app_id: Some("console".into()),
                attestation: Some("quote".into()),
            },
        },
        Atom::Runtime {
            environment: RuntimeEnvironment::Confidential {
                tee: "sev".into(),
                provider: "cloud".into(),
                image_hash: "abc".into(),
                attestation: "quote".into(),
            },
        },
        Atom::Runtime {
            environment: RuntimeEnvironment::Server {
                operator: "ops".into(),
                image_hash: Some("abc".into()),
                attestation: Some("quote".into()),
            },
        },
        Atom::Redacted { digest: [5; 32] },
        Atom::Caveat {
            kind: kernel::PROMPT_RISK.into(),
            source: [42; 32],
        },
        Atom::Unknown(Box::new(
            kernel::UnknownAtom::new("later".into(), vec![1, 255]).unwrap(),
        )),
    ]
}

/// The name of an atom's variant. The match has no wildcard, so an atom the
/// kernel adds stops this file from compiling until `atoms()` holds a sample
/// of it.
fn atom_variant(atom: &kernel::Atom) -> &'static str {
    use kernel::Atom;
    match atom {
        Atom::User(_) => "user",
        Atom::Service(_) => "service",
        Atom::DisplayableToUser(_) => "displayable_to_user",
        Atom::Expires(_) => "expires",
        Atom::Ttl(_) => "ttl",
        Atom::ModulePolicy(_) => "module_policy",
        Atom::Space(_) => "space",
        Atom::SpaceReader { .. } => "space_reader",
        Atom::CustodySeal => "custody_seal",
        Atom::Runtime { .. } => "runtime",
        Atom::Redacted { .. } => "redacted",
        Atom::Caveat { .. } => "caveat",
        Atom::Unknown(_) => "unknown",
    }
}

fn influence() -> kernel::PromptSlotInfluence {
    kernel::PromptSlotInfluence {
        role: kernel::PromptSlotRole::DirectCommand,
        kernel_name: "harness".into(),
        surface: "console".into(),
        subject: "did:key:ada".into(),
        event_id: Some("event-1".into()),
        slot_digest: [6; 32],
        value_digest: [7; 32],
        snapshot_digest: Some([8; 32]),
        target_path: Some("prompt".into()),
    }
}

fn integrity_atoms() -> Vec<kernel::IntegrityAtom> {
    use kernel::{ExternalIngest, IntegrityAtom};
    let received_at = || "2026-12-14T09:00:00Z".to_string();
    // A chain is built by the kernel alone, so the sample is decoded from the
    // form the kernel writes.
    let transformed = serde_json::from_value(json!({ "transformed_by": { "chain": [
        { "verified": { "code_hash": vec![9; 32], "operation": "summarize" } },
        "custody_seal",
    ] } }))
    .unwrap();
    vec![
        transformed,
        IntegrityAtom::PolicyCertified {
            policy_id: "safety".into(),
            enforcer: Some(kernel::Atom::Service("gate".into())),
        },
        IntegrityAtom::PolicyCertified {
            policy_id: "safety".into(),
            enforcer: None,
        },
        IntegrityAtom::AuthoredBy {
            sender: "did:key:ada".into(),
            message_id: Some("m1".into()),
        },
        IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
            channel: "mail".into(),
            audience: "did:key:ada".into(),
            received_at: received_at(),
            value_digest: "aa".into(),
        }),
        IntegrityAtom::ExternalIngest(ExternalIngest::Fetch {
            kind: kernel::IngestKind::Fetch,
            pinned_source: kernel::PinnedSource {
                url: "https://example.com/repo".into(),
                commit_sha: "0123abcd".into(),
            },
            received_at: received_at(),
            value_digest: "bb".into(),
        }),
        IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {
            url: "https://example.com/a".into(),
            final_url: "https://example.com/b".into(),
            received_at: received_at(),
            value_digest: "cc".into(),
        }),
        IntegrityAtom::ExternalIngest(ExternalIngest::Tool {
            skill: "search".into(),
            endpoint: "https://example.com/tool".into(),
            audience: "did:key:ada".into(),
            received_at: received_at(),
            value_digest: "dd".into(),
        }),
        IntegrityAtom::RuntimeImage {
            image_hash: "abc".into(),
        },
        IntegrityAtom::RepresentsPrincipal {
            subject: "did:key:ada".into(),
        },
        IntegrityAtom::AuthoredFor {
            principal: "did:key:ada".into(),
            delegate: "did:key:agent".into(),
        },
        IntegrityAtom::PromptSlotInfluence(Box::new(influence())),
        IntegrityAtom::PromptSlotBound(Box::new(kernel::CommandCapture {
            kernel_name: "commonfabric-server".into(),
            subject: "did:key:ada".into(),
            surface: "bakery".into(),
            event_id: "e1".into(),
            value_digest: [3; 32],
        })),
    ]
}

/// The name of an integrity atom's variant, and of the route of an external
/// ingest. Neither match has a wildcard, for the reason `atom_variant()`
/// gives.
fn integrity_variant(atom: &kernel::IntegrityAtom) -> &'static str {
    use kernel::{ExternalIngest, IntegrityAtom};
    match atom {
        IntegrityAtom::TransformedBy(_) => "transformed_by",
        IntegrityAtom::PolicyCertified { .. } => "policy_certified",
        IntegrityAtom::AuthoredBy { .. } => "authored_by",
        IntegrityAtom::ExternalIngest(ingest) => match ingest {
            ExternalIngest::Channel { .. } => "external_ingest: channel",
            ExternalIngest::Fetch { .. } => "external_ingest: fetch",
            ExternalIngest::UrlFetch { .. } => "external_ingest: url_fetch",
            ExternalIngest::Tool { .. } => "external_ingest: tool",
        },
        IntegrityAtom::RuntimeImage { .. } => "runtime_image",
        IntegrityAtom::RepresentsPrincipal { .. } => "represents_principal",
        IntegrityAtom::AuthoredFor { .. } => "authored_for",
        IntegrityAtom::PromptSlotInfluence(_) => "prompt_slot_influence",
        IntegrityAtom::PromptSlotBound(_) => "prompt_slot_bound",
    }
}

#[test]
fn t_run_8_the_label_schema_admits_every_atom_the_kernel_writes() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let atoms = atoms();
    let integrity = integrity_atoms();

    let mut sampled: Vec<&str> = atoms.iter().map(atom_variant).collect();
    sampled.dedup();
    assert_eq!(
        sampled,
        [
            "user",
            "service",
            "displayable_to_user",
            "expires",
            "ttl",
            "module_policy",
            "space",
            "space_reader",
            "custody_seal",
            "runtime",
            "redacted",
            "caveat",
            "unknown",
        ],
    );
    let mut sampled: Vec<&str> = integrity.iter().map(integrity_variant).collect();
    sampled.dedup();
    assert_eq!(
        sampled,
        [
            "transformed_by",
            "policy_certified",
            "authored_by",
            "external_ingest: channel",
            "external_ingest: fetch",
            "external_ingest: url_fetch",
            "external_ingest: tool",
            "runtime_image",
            "represents_principal",
            "authored_for",
            "prompt_slot_influence",
            "prompt_slot_bound",
        ],
    );

    let mut exercised = Marks::new();
    for atom in &atoms {
        let written = serde_json::to_value(atom).unwrap();
        exercised.extend(validator.check("Atom", &written).unwrap_or_else(|refusal| {
            panic!("the kernel writes {written}, which `Atom` refuses: {refusal}")
        }));
    }
    for atom in &integrity {
        let written = serde_json::to_value(atom).unwrap();
        exercised.extend(
            validator
                .check("IntegrityAtom", &written)
                .unwrap_or_else(|refusal| {
                    panic!("the kernel writes {written}, which `IntegrityAtom` refuses: {refusal}")
                }),
        );
    }

    // One label of every atom satisfies the schema, decodes as this crate's
    // label, and is the kernel's label again.
    let label = kernel::Label {
        confidentiality: atoms.into_iter().map(|atom| vec![atom]).collect(),
        integrity: integrity.clone(),
    };
    let written = serde_json::to_value(&label).unwrap();
    exercised.extend(validator.check("Label", &written).unwrap());
    let decoded: Label = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(decoded.0, label);
    assert_eq!(serde_json::to_value(&decoded).unwrap(), written);

    // The schema states no member and no alternative that the kernel does
    // not write.
    let every_form: Vec<&str> = bundle["$defs"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .filter(|name| !KERNEL_FORMS.contains(name))
        .collect();
    let missed: Vec<String> = validator
        .positions(&every_form)
        .difference(&exercised)
        .cloned()
        .collect();
    assert_eq!(missed, Vec::<String>::new());
}

#[test]
fn a_caveat_cannot_be_an_alternative_to_a_reader_in_a_record() {
    let risk = kernel::Atom::caveat(kernel::PROMPT_RISK, [42; 32]).unwrap();
    let mixed = json!({ "confidentiality": [[risk, {"user": "ada"}]], "integrity": [] });
    assert!(serde_json::from_value::<Label>(mixed).is_err());
}

#[test]
fn t_run_8_the_label_schema_refuses_what_the_kernel_refuses() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    for malformed in [
        json!({ "confidentiality": [], "integrity": [], "extra": 1 }),
        json!({ "confidentiality": [[{ "user": "ada", "service": "x" }]], "integrity": [] }),
        json!({ "confidentiality": [[{ "redacted": { "digest": [1, 2, 3] } }]], "integrity": [] }),
        json!({ "confidentiality": [], "integrity": [{ "authored_by": { "sender": "a", "x": 1 } }] }),
        json!({ "confidentiality": [], "integrity": [{ "unknown_atom": {} }] }),
    ] {
        assert!(serde_json::from_value::<kernel::Label>(malformed.clone()).is_err());
        assert!(validator.check("Label", &malformed).is_err(), "{malformed}");
    }
}

#[test]
fn prompt_roles_and_evidence_are_the_kernels() {
    use kernel::PromptSlotRole;
    for role in [
        PromptSlotRole::DirectCommand,
        PromptSlotRole::Context,
        PromptSlotRole::Quote,
    ] {
        let ours = match role {
            PromptSlotRole::DirectCommand => PromptRole::DirectCommand,
            PromptSlotRole::Context => PromptRole::Context,
            PromptSlotRole::Quote => PromptRole::Quote,
        };
        assert_eq!(
            serde_json::to_value(ours).unwrap(),
            serde_json::to_value(role).unwrap()
        );
    }

    let bound = kernel::PromptSlotBound {
        source: "prompt".into(),
        influence: influence(),
        label: kernel::Label::default(),
    };
    let evidence = PromptEvidence::from(bound.clone());
    let written = serde_json::to_string(&evidence).unwrap();
    let read: PromptEvidence = serde_json::from_str(&written).unwrap();
    assert_eq!(kernel::PromptSlotBound::from(read), bound);
}

//
// Unknown fields, stamps, and the caller's record
//

fn example(file: &str) -> Value {
    let text = fs::read_to_string(crate_directory().join("examples").join(file)).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn t_run_14_a_profile_with_a_field_outside_its_schema_is_refused() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let profile = example("Profile.assistant.json");
    assert!(serde_json::from_value::<Profile>(profile.clone()).is_ok());

    // The field is refused at the top of a profile and inside each part of
    // one that the profile holds.
    let mut places: BTreeMap<&str, Value> = BTreeMap::new();
    for pointer in [
        "",
        "/model",
        "/limits",
        "/limits/cost",
        "/context_replacement",
        "/network",
        "/mounts/0",
        "/providers/0",
        "/providers/0/source/built_in",
        "/providers/1/source/tool_endpoint",
        "/providers/1/source/tool_endpoint/secret",
        "/providers/1/destination",
        "/owes/0/result",
        "/owes/1/receipt",
        "/attachments",
    ] {
        let mut changed = profile.clone();
        let place = changed
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("{pointer}"));
        place
            .as_object_mut()
            .unwrap()
            .insert("surprise".into(), json!(true));
        places.insert(pointer, changed);
    }
    for (pointer, changed) in places {
        let refusal = serde_json::from_value::<Profile>(changed.clone())
            .expect_err(&format!("an unknown field at {pointer:?} decodes"));
        assert!(
            refusal.to_string().contains("surprise"),
            "{pointer:?}: {refusal}"
        );
        assert!(
            validator.check("Profile", &changed).is_err(),
            "{pointer:?} validates"
        );
    }
}

/// Decodes `text` as the top-level type named `schema`, and a request's
/// parameters with it, which a request keeps as text.
fn decodes(schema: &str, text: &str) -> Result<(), String> {
    reencode(schema, text).map_err(|error| error.to_string())?;
    let request = match schema {
        "Request" => Some(serde_json::from_str::<Request>(text).unwrap()),
        "Message" => match serde_json::from_str::<Message>(text).unwrap() {
            Message::Request(request) => Some(request),
            _ => None,
        },
        _ => None,
    };
    // A request of a method the protocol does not list decodes: its reader
    // responds with the class `unsupported` (RUN-6).
    match request.map(|request| request.call()) {
        Some(Err(CallError::Params(error))) => Err(error.to_string()),
        _ => Ok(()),
    }
}

/// The JSON Pointer of every object in `value`.
fn objects(value: &Value, pointer: String, found: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (name, member) in object {
                let name = name.replace('~', "~0").replace('/', "~1");
                objects(member, format!("{pointer}/{name}"), found);
            }
            found.push(pointer);
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                objects(item, format!("{pointer}/{index}"), found);
            }
        }
        _ => {}
    }
}

#[test]
fn t_run_8_a_reader_skips_an_unknown_field_wherever_the_schemas_allow_one() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let (mut allowed, mut refused) = (0, 0);
    for (schema, file, text) in examples() {
        let document: Value = serde_json::from_str(&text).unwrap();
        let mut pointers = Vec::new();
        objects(&document, String::new(), &mut pointers);
        for pointer in pointers {
            let mut changed = document.clone();
            let object = changed
                .pointer_mut(&pointer)
                .unwrap()
                .as_object_mut()
                .unwrap();
            object.insert("x_not_in_any_schema".into(), json!({ "n": 1 }));
            let valid = validator.check(&schema, &changed);
            let decoded = decodes(&schema, &changed.to_string());
            // A bad catalog promise is dropped, while the command remains
            // usable under the ordinary direct-command gate.
            if schema == "ToolList"
                && pointer.split('/').any(|part| part == "sink")
                && valid.is_err()
            {
                let normalized: Value =
                    serde_json::from_str(&reencode(&schema, &changed.to_string()).unwrap())
                        .unwrap();
                let mut expected = document.clone();
                let (row, _) = pointer.split_once("/sink").unwrap();
                expected
                    .pointer_mut(row)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .remove("sink");
                assert_eq!(normalized, expected);
                continue;
            }
            assert_eq!(
                valid.is_ok(),
                decoded.is_ok(),
                "{file}: with an unknown member at {pointer:?}, the schema says {valid:?} and \
                 the decoder says {decoded:?}",
            );
            // A message of the control protocol tolerates one beside its own
            // members (RUN-6).
            if schema == "Message" && pointer.is_empty() {
                assert!(decoded.is_ok(), "{file}: {decoded:?}");
            }
            if decoded.is_ok() {
                allowed += 1
            } else {
                refused += 1
            }
        }
    }
    assert!(
        allowed > 0 && refused > 0,
        "{allowed} allowed and {refused} refused"
    );
}

#[test]
fn t_run_8_a_request_of_an_unknown_method_decodes_to_its_identifier() {
    let request: Request =
        serde_json::from_str(r#"{"id":"r-9","method":"session.fork","params":{}}"#).unwrap();
    assert_eq!(request.id.as_str(), "r-9");
    assert!(
        matches!(request.call(), Err(CallError::UnknownMethod(method)) if method == "session.fork")
    );

    // The schema admits the request too, as a request and as a message, so
    // a reader that checks against it can respond with `unsupported`.
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let unlisted = example("Request.unknown-method.json");
    assert!(
        !METHODS
            .iter()
            .any(|method| unlisted["method"] == method.name)
    );
    for schema in ["Request", "Message"] {
        validator.check(schema, &unlisted).unwrap();
        // The parameters of a method the protocol lists are that method's
        // all the same, and a method is a string.
        for (method, params) in [
            (json!("turn.start"), json!({})),
            (json!("events.stop"), json!({ "session": "ses_7f3a" })),
            (json!(7), json!({})),
            (json!("session.fork"), json!("ses_7f3a")),
        ] {
            let request = json!({ "id": "r-9", "method": method, "params": params });
            assert!(
                validator.check(schema, &request).is_err(),
                "a `{schema}` admits {request}"
            );
        }
    }
}

#[test]
fn t_run_8_a_record_that_names_another_schema_is_refused() {
    let mut snapshot = example("Snapshot.session.json");
    assert!(serde_json::from_str::<Snapshot>(&snapshot.to_string()).is_ok());
    snapshot["schema"]["name"] = "TerminalReport".into();
    let refusal = serde_json::from_str::<Snapshot>(&snapshot.to_string()).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("names the schema `TerminalReport`"),
        "{refusal}"
    );

    // A later revision is kept as its writer stated it.
    snapshot["schema"] = json!({ "name": "Snapshot", "revision": 11 });
    let later: Snapshot = serde_json::from_str(&snapshot.to_string()).unwrap();
    assert_eq!(later.schema.revision, 11);
}

#[test]
fn t_run_7_a_callers_record_keeps_its_bytes_and_its_bound() {
    // The spacing, the order of the members, and the escapes are the
    // caller's, and none of them is what an encoder would write.
    let record = r#"{ "zeta" : 1,"alpha":"é",  "session" : "not-the-session" }"#;
    let text =
        fs::read_to_string(crate_directory().join("examples/Snapshot.session.json")).unwrap();
    let mut snapshot: Value = serde_json::from_str(&text).unwrap();
    snapshot.as_object_mut().unwrap().remove("caller");
    let mut text = snapshot.to_string();
    text.pop();
    text.push_str(&format!(r#","caller":{record}}}"#));

    let decoded: Snapshot = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded.caller.as_ref().unwrap().text(), record);
    assert!(serde_json::to_string(&decoded).unwrap().contains(record));
    // A member of the record with the name of a field of the snapshot is not
    // read as that field.
    assert_eq!(
        decoded.session.as_str(),
        snapshot["session"].as_str().unwrap()
    );

    let oversized = format!(r#"{{"pad":"{}"}}"#, "x".repeat(CALLER_RECORD_MAX_BYTES));
    let refused = text.replace(record, &oversized);
    let refusal = serde_json::from_str::<Snapshot>(&refused).unwrap_err();
    assert!(refusal.to_string().contains("over the bound"), "{refusal}");

    let refused = text.replace(record, "[1, 2]");
    assert!(serde_json::from_str::<Snapshot>(&refused).is_err());
}

//
// What a caller is sent (RUN-10, T-RUN-6)
//

/// The stored events of the examples.
fn stored_events() -> Vec<(String, Value)> {
    examples()
        .into_iter()
        .filter(|(schema, _, _)| schema == "Event")
        .map(|(_, file, text)| (file, serde_json::from_str(&text).unwrap()))
        .collect()
}

/// Removes every member named in `names` from `value` and from everything
/// inside it.
fn without_members(value: &mut Value, names: &[&str]) {
    match value {
        Value::Object(object) => {
            object.retain(|name, _| !names.contains(&name.as_str()));
            object
                .values_mut()
                .for_each(|member| without_members(member, names));
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| without_members(item, names)),
        _ => {}
    }
}

#[test]
fn t_run_6_a_sent_event_is_the_stored_event_without_what_a_caller_is_never_sent() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let mut kinds = HashSet::new();
    for (file, document) in stored_events() {
        let event: Event = serde_json::from_value(document.clone()).unwrap();
        kinds.insert(event.body.kind());

        // The members the stored record has and the sent one lacks: the
        // labels, each raw record, how a resource is found, what a run read,
        // the operator's detail of a failure, and the stamps of the event and
        // of a report in it.
        let mut expected = document.clone();
        without_members(&mut expected, &["raw", "labels", "locator", "detail"]);
        expected.as_object_mut().unwrap().remove("schema");
        if let Some(report) = expected.pointer_mut("/body/report") {
            report.as_object_mut().unwrap().remove("schema");
            report.as_object_mut().unwrap().remove("sources");
        }
        let sent = serde_json::to_value(SentEvent::Shown(Box::new(ShownEvent::from(&event))));
        let sent = sent.unwrap();
        assert_eq!(sent, expected, "{file}");
        validator
            .check("SentEvent", &sent)
            .unwrap_or_else(|refusal| panic!("{file} as a sent event: {refusal}"));

        // A sent event read from the stored one's text drops the same
        // members, because its type has nowhere to keep them.
        let read: SentEvent = serde_json::from_value(document.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), expected, "{file}");

        let withheld = serde_json::to_value(SentEvent::Withheld(WithheldEvent::from(&event)));
        let withheld = withheld.unwrap();
        validator.check("WithheldEvent", &withheld).unwrap();
        let members: BTreeSet<&str> = withheld
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let allowed = BTreeSet::from([
            "id", "session", "position", "time", "turn", "run", "kind", "withheld",
        ]);
        assert!(members.is_subset(&allowed), "{file}: {members:?}");
        assert_eq!(withheld["kind"], document["kind"], "{file}");
    }
    assert_eq!(
        kinds.len(),
        18,
        "the examples hold a stored event of every kind"
    );
}

/// The names of the definitions `roots` reach through references.
fn reachable(bundle: &Value, roots: &[&str]) -> BTreeSet<String> {
    fn references(schema: &Value, found: &mut Vec<String>) {
        match schema {
            Value::Object(object) => {
                for (keyword, value) in object {
                    match value.as_str() {
                        Some(reference) if keyword == "$ref" => {
                            found.push(reference.strip_prefix("#/$defs/").unwrap().to_string());
                        }
                        _ => references(value, found),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| references(item, found)),
            _ => {}
        }
    }

    let mut reached = BTreeSet::new();
    let mut pending: Vec<String> = roots.iter().map(|root| root.to_string()).collect();
    while let Some(name) = pending.pop() {
        let definition = bundle["$defs"]
            .get(&name)
            .unwrap_or_else(|| panic!("the bundle has no definition {name}"));
        if reached.insert(name) {
            references(definition, &mut pending);
        }
    }
    reached
}

/// Every place in the definitions `names` that holds a label, as
/// `Definition.member`, and every name of a member of those definitions.
fn label_positions(bundle: &Value, names: &BTreeSet<String>) -> (Vec<String>, BTreeSet<String>) {
    fn walk(schema: &Value, place: &str, labels: &mut Vec<String>, members: &mut BTreeSet<String>) {
        match schema {
            Value::Object(object) => {
                if object
                    .get("$ref")
                    .is_some_and(|reference| reference == "#/$defs/Label")
                {
                    labels.push(place.to_string());
                }
                for (keyword, value) in object {
                    if keyword == "properties" {
                        for (name, member) in value.as_object().unwrap() {
                            members.insert(name.clone());
                            walk(member, &format!("{place}.{name}"), labels, members);
                        }
                    } else {
                        walk(value, place, labels, members);
                    }
                }
            }
            Value::Array(items) => {
                items
                    .iter()
                    .for_each(|item| walk(item, place, labels, members));
            }
            _ => {}
        }
    }

    let (mut labels, mut members) = (Vec::new(), BTreeSet::new());
    for name in names {
        // A label's own parts are not places that hold a label.
        if !KERNEL_FORMS.contains(&name.as_str()) && name != "Label" {
            walk(&bundle["$defs"][name], name, &mut labels, &mut members);
        }
    }
    labels.sort();
    labels.dedup();
    (labels, members)
}

/// The definitions of records that only the store and an export hold.
const STORED_ONLY: &[&str] = &[
    "HandleTable",
    "HandleEntry",
    "HeldValue",
    "Referent",
    "Content",
    "Event",
    "EventLabels",
    "RecordedPart",
    "RecordedPartRaw",
    "ModelMessage",
    "ModelMessageRaw",
    "ToolCallOutcome",
    "ToolCallRecord",
    "ToolCallRaw",
    "ToolOutcome",
    "Decision",
    "DecisionBasis",
    "ComparedLabel",
    "TerminalReport",
    "CallResource",
    "Resource",
    "Snapshot",
    "SnapshotProfile",
    "SnapshotProviderEntry",
    "SnapshotProviderSource",
    "SnapshotToolEndpoint",
    "TranscriptEntry",
    "UsageLedger",
    "ContextReplaced",
    "ContextReplacedRaw",
    "TurnMessage",
    "DescribedTool",
    "StatedOrigin",
    "IngestSource",
];

#[test]
fn t_run_6_no_message_of_the_control_protocol_can_hold_what_an_export_alone_holds() {
    let bundle = committed(BUNDLE_FILE);
    let index = committed(INDEX_FILE);
    let methods = index["methods"].as_array().unwrap();

    // What the harness sends: the result of every method apart from
    // `export`, an event, a notice, and an error.
    let mut sent = vec!["EventFrame", "NoticeFrame", "ProtocolError"];
    sent.extend(
        methods
            .iter()
            .filter(|method| method["name"] != "export")
            .map(|method| method["result"].as_str().unwrap()),
    );
    let sent = reachable(&bundle, &sent);
    // What a caller sends: the parameters of every method.
    let params: Vec<&str> = methods
        .iter()
        .map(|method| method["params"].as_str().unwrap())
        .collect();
    let asked = reachable(&bundle, &params);

    for name in STORED_ONLY {
        assert!(
            bundle["$defs"].get(name).is_some(),
            "{name} is not a definition"
        );
        assert!(
            !sent.contains(*name),
            "a message the harness sends can hold a `{name}`"
        );
        assert!(!asked.contains(*name), "a request can hold a `{name}`");
    }
    // Nothing the harness sends can hold a profile, and so none can hold a
    // mount, how a tool endpoint is reached, or a secret. None can hold a
    // stored failure, which has the operator's detail (AGENT-14).
    for name in [
        "Profile",
        "ProviderEntry",
        "ProviderSource",
        "Mount",
        "ToolEndpoint",
        "EndpointAddress",
        "PromptEvidence",
        "Failure",
        "RunOutcome",
    ] {
        assert!(
            !sent.contains(name),
            "a message the harness sends can hold a `{name}`"
        );
    }

    let (sent_labels, sent_members) = label_positions(&bundle, &sent);
    let (asked_labels, asked_members) = label_positions(&bundle, &asked);
    for member in ["raw", "labels", "locator", "identity", "held", "entries"] {
        assert!(
            !sent_members.contains(member),
            "a message the harness sends has `{member}`"
        );
        assert!(!asked_members.contains(member), "a request has `{member}`");
    }
    assert!(
        !sent_members.contains("detail"),
        "a message the harness sends has `detail`"
    );

    // The one label the harness sends is the session's ceiling (RUN-10).
    assert_eq!(sent_labels, ["SessionState.ceiling"]);
    // The labels a caller sends are its own: those of its prompt parts, the
    // ceiling it follows or reads with, and those of a profile it sends
    // whole, which states the session's ceiling.
    assert_eq!(
        asked_labels,
        [
            "EventsFollowParams.ceiling",
            "EventsReadParams.ceiling",
            "Mount.label",
            "Profile.ceiling",
            "PromptEvidence.label",
            "PromptPart.label",
            "ProviderEntry.default_label",
        ],
    );
}

#[test]
fn t_run_6_a_sent_report_cannot_say_how_a_resource_is_found_or_what_a_run_read() {
    let bundle = committed(BUNDLE_FILE);
    let reached = reachable(&bundle, &["SentEvent", "SentReport", "SessionResult"]);
    assert!(reached.contains("SentResource"));
    assert!(!reached.contains("Resource") && !reached.contains("CallResource"));
    assert!(!reached.contains("ReportedSources") && !reached.contains("SourceRead"));
    let (_, members) = label_positions(&bundle, &reached);
    assert!(!members.contains("locator"));

    // The stored report of the examples names a locator, and the same report
    // as a caller is sent it does not.
    let (_, stored) = stored_events()
        .into_iter()
        .find(|(_, event)| {
            event
                .pointer("/body/report/resources/0/resource/locator")
                .is_some()
        })
        .expect("an example report names a resource");
    let event: Event = serde_json::from_value(stored).unwrap();
    let sent = serde_json::to_value(ShownEvent::from(&event)).unwrap();
    let resource = &sent["body"]["report"]["resources"][0]["resource"];
    let members: Vec<&str> = resource
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(members, ["kind", "removal", "retention"]);
    // It does not say what the run read.
    assert!(event_with("/body/report/sources/listed/0")["body"]["report"].is_object());
    assert_eq!(sent.pointer("/body/report/sources"), None);
}

//
// Presence, bounds, and the two forms of a secret
//

/// The documents of the examples of `schema`, each with its file.
fn documents(schema: &str) -> Vec<(String, Value)> {
    examples()
        .into_iter()
        .filter(|(name, _, _)| name == schema)
        .map(|(_, file, text)| (file, serde_json::from_str(&text).unwrap()))
        .collect()
}

/// The first stored event of the examples that has a member at `pointer`.
fn event_with(pointer: &str) -> Value {
    stored_events()
        .into_iter()
        .map(|(_, event)| event)
        .find(|event| event.pointer(pointer).is_some())
        .unwrap_or_else(|| panic!("no example event has {pointer}"))
}

/// `document` with the member at `pointer` replaced by `value`.
fn replaced(document: &Value, pointer: &str, value: Value) -> Value {
    let mut changed = document.clone();
    *changed
        .pointer_mut(pointer)
        .unwrap_or_else(|| panic!("nothing is at {pointer}")) = value;
    changed
}

/// Whether the schema and the decoder of `schema` both admit `document`.
/// They agree on every document a test hands this.
fn admitted(validator: &Validator, schema: &str, document: &Value) -> bool {
    let valid = validator.check(schema, document).is_ok();
    let decoded = decodes(schema, &document.to_string());
    assert_eq!(
        valid,
        decoded.is_ok(),
        "the schema and the decoder of `{schema}` disagree on {document}: {decoded:?}"
    );
    valid
}

#[test]
fn t_run_8_a_result_of_null_is_kept_apart_from_no_result() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let completed = event_with("/body/report/outcome/result");
    let event: Event = serde_json::from_value(completed.clone()).unwrap();
    let sent = serde_json::to_value(ShownEvent::from(&event)).unwrap();

    // Every optional member that holds any JSON value.
    let members = [
        (
            "TerminalReport",
            example("TerminalReport.completed.json"),
            "/outcome/result",
        ),
        ("Event", completed, "/body/report/outcome/result"),
        ("SentEvent", sent, "/body/report/outcome/result"),
        (
            "WorkerResult",
            example("WorkerResult.request.json"),
            "/result",
        ),
        (
            "Event",
            event_with("/body/raw/continuation"),
            "/body/raw/continuation",
        ),
        (
            "Event",
            event_with("/body/record/outcome/view/fields"),
            "/body/record/outcome/view/fields",
        ),
        (
            "ToolOutcome",
            example("ToolOutcome.ok.json"),
            "/view/fields",
        ),
        (
            "CapabilityDescription",
            example("CapabilityDescription.profile.json"),
            "/profile/child_profiles/0/return_schema",
        ),
    ];
    for (schema, document, pointer) in members {
        let null = replaced(&document, pointer, Value::Null);
        let (holder, member) = pointer.rsplit_once('/').unwrap();
        let mut absent = document.clone();
        let object = absent.pointer_mut(holder).unwrap().as_object_mut().unwrap();
        object.remove(member).unwrap();
        for changed in [null, absent] {
            validator
                .check(schema, &changed)
                .unwrap_or_else(|refusal| panic!("{schema} {pointer}: {refusal}"));
            let encoded = reencode(schema, &changed.to_string()).unwrap();
            let encoded: Value = serde_json::from_str(&encoded).unwrap();
            assert_eq!(encoded, changed, "{schema} {pointer}");
        }
    }

    let report = replaced(
        &example("TerminalReport.completed.json"),
        "/outcome/result",
        Value::Null,
    );
    let report: TerminalReport = serde_json::from_value(report).unwrap();
    assert!(matches!(
        report.outcome,
        RunOutcome::Completed {
            result: Some(Value::Null),
            ..
        }
    ));
    assert!(matches!(
        SentReport::from(&report).outcome,
        SentRunOutcome::Completed {
            result: Some(Value::Null),
            ..
        }
    ));
    let null: WorkerResult =
        serde_json::from_value(example("WorkerResult.null-result.json")).unwrap();
    assert_eq!(null.result, Some(Value::Null));
    let none: WorkerResult =
        serde_json::from_value(example("WorkerResult.superseded.json")).unwrap();
    assert_eq!(none.result, None);
}

/// Calls `visit` with `value` and with every value inside it.
fn each_value(value: &Value, visit: &mut dyn FnMut(&Value)) {
    visit(value);
    match value {
        Value::Object(object) => object.values().for_each(|member| each_value(member, visit)),
        Value::Array(items) => items.iter().for_each(|item| each_value(item, visit)),
        _ => {}
    }
}

#[test]
fn t_run_14_a_snapshot_holds_the_digest_of_a_secret_and_never_the_secret() {
    const SECRET: &str = "/providers/1/source/tool_endpoint/secret";
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let snapshot = example("Snapshot.session.json");
    let profile = example("Profile.assistant.json");
    let in_snapshot = format!("/profile{SECRET}");
    let digest = snapshot.pointer(&in_snapshot).unwrap()["digest"].clone();
    assert!(admitted(&validator, "Snapshot", &snapshot));
    assert!(admitted(&validator, "Profile", &profile));

    // A snapshot refuses the secret, alone and beside its digest.
    for secret in [
        json!({ "value": "example-secret" }),
        json!({ "digest": digest, "value": "example-secret" }),
        json!("example-secret"),
    ] {
        let changed = replaced(&snapshot, &in_snapshot, secret);
        assert!(!admitted(&validator, "Snapshot", &changed), "{changed}");
    }
    // A profile states the secret, and a digest is not one.
    assert!(profile.pointer(SECRET).unwrap()["value"].is_string());
    let changed = replaced(&profile, SECRET, json!({ "digest": digest }));
    assert!(!admitted(&validator, "Profile", &changed));

    // The profile of the snapshot is the profile with each secret digested.
    let digest: SecretDigest = serde_json::from_value(json!({ "digest": digest })).unwrap();
    let opened: Profile = serde_json::from_value(profile).unwrap();
    let stored = opened.map_secrets(|_| digest.clone());
    assert_eq!(serde_json::to_value(stored).unwrap(), snapshot["profile"]);

    // Nothing that is stored, exported, or sent by the harness reaches a
    // definition that holds a secret, and each `secret` member any of them
    // reaches admits a digest and nothing else.
    let index = committed(INDEX_FILE);
    let mut roots = vec![
        "SessionRemoval",
        "WorkerClaim",
        "WorkerResult",
        "EventFrame",
        "NoticeFrame",
        "ProtocolError",
    ];
    let files = index["export_files"].as_array().unwrap();
    roots.extend(files.iter().filter_map(|file| file["schema"].as_str()));
    let methods = index["methods"].as_array().unwrap();
    roots.extend(
        methods
            .iter()
            .map(|method| method["result"].as_str().unwrap()),
    );
    let reached = reachable(&bundle, &roots);
    for name in [
        "Profile",
        "ProfileSet",
        "ProviderEntry",
        "ProviderSource",
        "ToolEndpoint",
        "ConnectParams",
        "ConnectionSecret",
        "SessionOpenParams",
    ] {
        assert!(
            bundle["$defs"].get(name).is_some(),
            "{name} is not a definition"
        );
        assert!(
            !reached.contains(name),
            "a stored or sent record can hold a `{name}`"
        );
    }
    let mut secrets = 0;
    for name in &reached {
        each_value(&bundle["$defs"][name], &mut |schema| {
            let Some(secret) = schema.pointer("/properties/secret") else {
                return;
            };
            assert_eq!(secret["properties"].as_object().unwrap().len(), 1, "{name}");
            assert!(secret["properties"]["digest"].is_object(), "{name}");
            assert_eq!(secret["required"], json!(["digest"]), "{name}");
            assert_eq!(secret["additionalProperties"], json!(false), "{name}");
            secrets += 1;
        });
    }
    assert_eq!(
        secrets, 1,
        "the snapshot's tool endpoint holds the one digest"
    );
}

#[test]
fn t_run_8_a_number_outside_its_documented_bound_is_refused() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };

    // A share is greater than 0 and at most 1.
    let profile = example("Profile.assistant.json");
    let share = "/context_replacement/share";
    assert!(profile.pointer(share).is_some());
    for (value, within) in [
        (json!(0.8), true),
        (json!(1), true),
        (json!(1.0), true),
        (json!(0.000001), true),
        (json!(0), false),
        (json!(0.0), false),
        (json!(-0.5), false),
        (json!(1.000001), false),
        (json!(80), false),
    ] {
        let changed = replaced(&profile, share, value.clone());
        assert_eq!(admitted(&validator, "Profile", &changed), within, "{value}");
    }

    // A step and an attempt's number are counted from 1.
    let attempt = event_with("/body/step");
    for pointer in ["/body/step", "/body/number"] {
        for (value, within) in [(json!(1), true), (json!(7), true), (json!(0), false)] {
            let changed = replaced(&attempt, pointer, value.clone());
            assert_eq!(
                admitted(&validator, "Event", &changed),
                within,
                "{pointer} {value}"
            );
        }
    }
}

#[test]
fn t_run_8_what_a_profile_also_holds_tolerates_a_new_member_outside_one() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    for (schema, file, pointer) in [
        (
            "ToolDescriptor",
            "ToolDescriptor.confirm-order.json",
            "/owes/0/receipt",
        ),
        ("Failure", "Failure.limit.json", "/owed/0/result"),
        ("Failure", "Failure.limit.json", "/owed/1/receipt"),
        (
            "Snapshot",
            "Snapshot.session.json",
            "/providers/1/tools/1/owes/0/receipt",
        ),
        (
            "CapabilityDescription",
            "CapabilityDescription.profile.json",
            "/profile/context_replacement",
        ),
        (
            "CapabilityDescription",
            "CapabilityDescription.profile.json",
            "/profile/child_profiles/0/network",
        ),
        (
            "CapabilityDescription",
            "CapabilityDescription.profile.json",
            "/profile/child_profiles/0/limits",
        ),
        (
            "CapabilityDescription",
            "CapabilityDescription.profile.json",
            "/profile/child_profiles/0/limits/cost",
        ),
    ] {
        let mut changed = example(file);
        let owed = changed
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("{file} has nothing at {pointer}"));
        owed.as_object_mut()
            .unwrap()
            .insert("x_not_in_any_schema".into(), json!(true));
        assert!(admitted(&validator, schema, &changed), "{file} {pointer}");
    }

    // Outside a profile and a label, the one object a schema closes is that
    // of an externally tagged variant, which has the variant's name as its
    // one member.
    let index = committed(INDEX_FILE);
    let mut pending: Vec<String> = index["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| text(&record["name"]).to_string())
        .filter(|name| name != "Profile" && name != "ProfileSet")
        .collect();
    let mut visited = BTreeSet::new();
    while let Some(name) = pending.pop() {
        let inside = ["Profile", "SnapshotProfile", "Sink"].contains(&name.as_str())
            || KERNEL_FORMS.contains(&name.as_str());
        if inside || visited.contains(&name) {
            continue;
        }
        each_value(&bundle["$defs"][&name], &mut |schema| {
            if let Some(reference) = schema.get("$ref") {
                pending.push(text(reference).strip_prefix("#/$defs/").unwrap().into());
            }
            if schema.get("additionalProperties") == Some(&json!(false)) {
                let members = schema["properties"]
                    .as_object()
                    .map_or(0, |members| members.len());
                let required = schema["required"].as_array().map_or(0, Vec::len);
                assert_eq!((members, required), (1, 1), "{name} closes {schema}");
            }
        });
        visited.insert(name);
    }
    assert!(visited.contains("Owed") && visited.contains("DescribedLimits"));
    // The same member inside the profile a snapshot holds is refused, as it
    // is in a profile (RUN-14).
    let mut changed = example("Snapshot.session.json");
    let owed = changed.pointer_mut("/profile/owes/1/receipt").unwrap();
    owed.as_object_mut()
        .unwrap()
        .insert("x_not_in_any_schema".into(), json!(true));
    assert!(!admitted(&validator, "Snapshot", &changed));
}

//
// The examples agree with each other
//

#[test]
fn t_run_8_an_example_capability_description_lists_what_the_crate_defines() {
    let schemas = serde_json::to_value(schema_revisions()).unwrap();
    let methods: Vec<&str> = METHODS.iter().map(|method| method.name).collect();
    let mut descriptions: Vec<(String, Value)> = documents("CapabilityDescription");
    for (file, message) in documents("Message") {
        if message.pointer("/result/schema/name") == Some(&json!("CapabilityDescription")) {
            descriptions.push((file, message["result"].clone()));
        }
    }
    assert!(descriptions.len() >= 3);
    for (file, description) in descriptions {
        assert_eq!(description["schemas"], schemas, "{file}");
        assert_eq!(description["methods"], json!(methods), "{file}");
        assert_eq!(
            description["repeatable_profile_fields"],
            json!(REPEATABLE_PROFILE_FIELDS),
            "{file}"
        );
    }
}

#[test]
fn t_run_8_every_address_of_an_example_is_one_the_address_parser_reads() {
    let (mut addresses, mut spaces) = (0, 0);
    for (_, file, text) in examples() {
        let document: Value = serde_json::from_str(&text).unwrap();
        each_value(&document, &mut |value| {
            let Some(text) = value.as_str() else { return };
            if text.starts_with("cf://") {
                assert!(address::parse_strict(text).is_ok(), "{file}: {text}");
                addresses += 1;
            }
            if text.starts_with("did:peer:") {
                let written = format!("cf://bakery.example/{text}");
                assert!(address::parse_strict(&written).is_ok(), "{file}: {text}");
                spaces += 1;
            }
        });
    }
    assert!(addresses > 0 && spaces > 0);
}

/// The stored events of the examples by session, each session's in the
/// order of its file.
fn sessions() -> BTreeMap<String, Vec<Value>> {
    let mut sessions: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (file, event) in stored_events() {
        // `Event.turn-started.json` repeats an event of a session's file.
        if file.contains(".jsonl:") {
            let session = event["session"].as_str().unwrap().to_string();
            sessions.entry(session).or_default().push(event);
        }
    }
    sessions
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{value} is not a string"))
}

fn number(value: &Value) -> u64 {
    value
        .as_u64()
        .unwrap_or_else(|| panic!("{value} is not a count or a time"))
}

#[test]
fn t_run_8_the_example_events_of_a_session_are_in_order() {
    let sessions = sessions();
    assert!(sessions.len() >= 3);
    let mut reports = Vec::new();
    for (session, events) in &sessions {
        let mut ids = BTreeSet::new();
        let mut turns = BTreeMap::new();
        for (index, event) in events.iter().enumerate() {
            let place = format!("{session} at {index}");
            assert_eq!(number(&event["position"]), index as u64, "{place}");
            assert!(ids.insert(event["id"].as_str().unwrap()), "{place}");
            let time = number(&event["time"]);
            if index > 0 {
                assert!(number(&events[index - 1]["time"]) <= time, "{place}");
            }
            let body = &event["body"];
            // Whatever an event records ended before the event was recorded.
            let spans = match event["kind"].as_str().unwrap() {
                "turn-started" => {
                    turns.insert(text(&body["run"]), time);
                    None
                }
                "model-attempt" => Some(body),
                "tool-call-outcome" => Some(&body["record"]),
                "run-completed" | "run-failed" | "run-cancelled" => {
                    let report = &body["report"];
                    assert_eq!(report["session"], event["session"], "{place}");
                    assert_eq!(report["run"], event["run"], "{place}");
                    assert_eq!(report["turn"], event["turn"], "{place}");
                    let started = turns
                        .get(text(&report["run"]))
                        .unwrap_or_else(|| panic!("{place}: the run has no `turn-started`"));
                    assert_eq!(number(&report["started"]), *started, "{place}");
                    reports.push(report.clone());
                    Some(report)
                }
                _ => None,
            };
            if let Some(span) = spans {
                let (started, ended) = (number(&span["started"]), number(&span["ended"]));
                assert!(started <= ended && ended <= time, "{place}");
            }
        }
    }

    // A report that is an example of its own is the report of an event.
    for (file, report) in documents("TerminalReport") {
        assert!(
            reports.contains(&report),
            "{file} is the report of no event"
        );
    }
    // An entry of a transcript is read from the event at its position.
    let entries = documents("TranscriptEntry");
    assert!(entries.len() >= 4);
    for (file, entry) in entries {
        let session = entry["session"].as_str().unwrap();
        let event = &sessions[session][number(&entry["position"]) as usize];
        assert_eq!(entry["time"], event["time"], "{file}");
        assert_eq!(entry.get("run"), event.get("run"), "{file}");
    }
}

/// Checks that `events` are sent events at the positions from `from` on, and
/// returns the position after the last.
fn contiguous(events: &[Value], from: u64, place: &str) -> u64 {
    let mut next = from;
    for event in events {
        assert_eq!(number(&event["position"]), next, "{place}");
        next += 1;
    }
    next
}

#[test]
fn t_run_8_an_example_page_of_events_ends_where_the_next_begins() {
    let results = documents("EventsReadResult");
    assert!(!results.is_empty());
    for (file, result) in results {
        let events = result["events"].as_array().unwrap();
        let from = number(&events[0]["position"]);
        assert_eq!(
            number(&result["next"]),
            contiguous(events, from, &file),
            "{file}"
        );
    }
}

/// A follow of an example connection: its session and the position its next
/// event has.
struct Follow {
    session: Value,
    next: u64,
}

#[test]
fn t_run_8_an_example_connection_reads_and_follows_in_order() {
    let mut connections: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
    for (file, message) in documents("Message") {
        let connection = file.split(':').next().unwrap().to_string();
        connections
            .entry(connection)
            .or_default()
            .push((file, message));
    }
    assert!(connections.len() >= 2);
    let (mut frames, mut pages, mut states, mut stops) = (0, 0, 0, 0);
    for messages in connections.values() {
        let mut requests: BTreeMap<&str, &Value> = BTreeMap::new();
        let mut follows: BTreeMap<&str, Follow> = BTreeMap::new();
        // What the frames sent so far say of each session: the position
        // after the last, the run's status, and the state of each call's
        // last outcome.
        let mut sent: BTreeMap<&str, u64> = BTreeMap::new();
        let mut statuses: BTreeMap<&str, &Value> = BTreeMap::new();
        let mut outcomes: BTreeMap<&str, &Value> = BTreeMap::new();
        for (file, message) in messages {
            if message.get("method").is_some() {
                requests.insert(message["id"].as_str().unwrap(), message);
                continue;
            }
            if let Some(event) = message.get("event") {
                let follow = follows
                    .get_mut(message["follow"].as_str().unwrap())
                    .unwrap_or_else(|| panic!("{file} is sent for no follow in progress"));
                assert_eq!(event["session"], follow.session, "{file}");
                assert_eq!(number(&event["position"]), follow.next, "{file}");
                follow.next += 1;
                sent.insert(text(&event["session"]), follow.next);
                match event["kind"].as_str().unwrap() {
                    _ if event.get("withheld").is_some() => {}
                    "status-changed" => {
                        statuses.insert(text(&event["session"]), &event["body"]["status"]);
                    }
                    "tool-call-outcome" => {
                        let record = &event["body"]["record"];
                        outcomes.insert(text(&record["call"]), &record["outcome"]["disposition"]);
                    }
                    _ => {}
                }
                frames += 1;
                continue;
            }
            if let Some(notice) = message.get("notice") {
                let follow = follows
                    .get(message["follow"].as_str().unwrap())
                    .unwrap_or_else(|| panic!("{file} is sent for no follow in progress"));
                assert_eq!(notice["session"], follow.session, "{file}");
                continue;
            }
            let id = message["id"].as_str().unwrap();
            let request = requests
                .get(id)
                .unwrap_or_else(|| panic!("{file} is the response to no request before it"));
            let Some(result) = message.get("result") else {
                continue;
            };
            let params = &request["params"];
            match request["method"].as_str().unwrap() {
                "events.follow" => {
                    let follow = Follow {
                        session: params["session"].clone(),
                        next: number(&params["from"]),
                    };
                    follows.insert(id, follow);
                }
                "events.stop" => {
                    let follow = follows
                        .remove(params["follow"].as_str().unwrap())
                        .unwrap_or_else(|| panic!("{file} stops no follow in progress"));
                    assert_eq!(number(&result["next"]), follow.next, "{file}");
                    stops += 1;
                }
                "events.read" => {
                    let events = result["events"].as_array().unwrap();
                    let next = contiguous(events, number(&params["from"]), file);
                    assert_eq!(number(&result["next"]), next, "{file}");
                    if let Some(limit) = params.get("limit") {
                        assert!(events.len() as u64 <= number(limit), "{file}");
                    }
                    for event in events {
                        assert_eq!(event["session"], params["session"], "{file}");
                    }
                    pages += 1;
                }
                "session.open" | "session.get" | "session.close" => {
                    // The state is the session's when the request was
                    // handled, which is no earlier than the last frame.
                    let state = &result["session"];
                    let session = text(&state["session"]);
                    if let Some(next) = sent.get(session) {
                        assert!(number(&state["next_position"]) >= *next, "{file}");
                    }
                    if let Some(status) = statuses.get(session) {
                        assert_eq!(&state["run"]["status"], *status, "{file}");
                    }
                    let calls = state["run"]["calls"].as_array();
                    for call in calls.into_iter().flatten() {
                        // A call in flight has no outcome, or a pending one.
                        if let Some(disposition) = outcomes.get(text(&call["call"])) {
                            assert_eq!(disposition["state"], "pending", "{file}");
                            assert_eq!(call["pending"], disposition["on"], "{file}");
                        }
                    }
                    states += 1;
                }
                _ => {}
            }
        }
        assert!(
            follows.is_empty(),
            "a connection's last message leaves a follow in progress"
        );
    }
    assert!(frames > 40 && pages > 0 && states >= 4 && stops >= 2);
}

/// Every tool outcome of the examples as a provider returns it.
fn tool_outcomes() -> Vec<(String, Value)> {
    let mut outcomes = documents("ToolOutcome");
    for (file, event) in stored_events() {
        if let Some(outcome) = event.pointer("/body/raw/outcome") {
            outcomes.push((file, outcome.clone()));
        }
    }
    outcomes
}

#[test]
fn t_run_8_an_example_outcome_names_every_referent_it_lists() {
    let mut listed = 0;
    for (file, outcome) in tool_outcomes() {
        let count = outcome["referents"].as_array().map_or(0, Vec::len) as u64;
        let view = &outcome["view"];
        let mut named = BTreeSet::new();
        for span in view["text"].as_array().into_iter().flatten() {
            if let Some(referent) = span.get("referent") {
                named.insert(number(referent));
            }
        }
        for field in view["field_referents"].as_array().into_iter().flatten() {
            let pointer = field["pointer"].as_str().unwrap();
            assert!(
                view["fields"].pointer(pointer).is_some(),
                "{file}: {pointer}"
            );
            named.insert(number(&field["referent"]));
        }
        let all: BTreeSet<u64> = (0..count).collect();
        assert_eq!(named, all, "{file}");
        listed += count;
    }
    assert!(listed >= 4);
}

#[test]
fn t_run_14_an_example_snapshot_describes_every_tool_it_offers() {
    let snapshots = documents("Snapshot");
    assert!(snapshots.len() >= 2);
    for (file, snapshot) in snapshots {
        let profile = &snapshot["profile"];
        let entries = profile["providers"].as_array().unwrap();
        let mut offered = BTreeSet::new();
        for provider in snapshot["providers"].as_array().unwrap() {
            let entry = entries
                .iter()
                .find(|entry| entry["name"] == provider["name"])
                .unwrap_or_else(|| panic!("{file}: the profile has no {}", provider["name"]));
            if provider["state"]["state"] != "opened" {
                // Only a provider that is not required may be left out.
                assert_eq!(entry["required"], false, "{file}");
                assert!(provider.get("tools").is_none(), "{file}");
                continue;
            }
            // Every tool the profile allows of an opened provider has a
            // descriptor (RUN-14).
            let described: BTreeSet<&str> = provider["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|descriptor| text(&descriptor["name"]))
                .collect();
            for tool in entry["tools"].as_array().unwrap().iter().map(text) {
                assert!(described.contains(tool), "{file}: no descriptor of {tool}");
                if provider["not_offered"].get(tool).is_none() {
                    offered.insert(tool);
                }
            }
        }
        assert_eq!(
            snapshot["providers"].as_array().unwrap().len(),
            entries.len(),
            "{file}"
        );
        // The tools of the session are those and the profile's loop tools.
        let loop_tools = profile["loop_tools"].as_array();
        offered.extend(loop_tools.into_iter().flatten().map(text));
        let tools: BTreeSet<&str> = snapshot["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        assert_eq!(tools, offered, "{file}");
        assert_eq!(
            tools.len(),
            snapshot["tools"].as_array().unwrap().len(),
            "{file}"
        );
    }
}

/// The total over usage records (AGENT-23): counters summed for each source
/// apart, and a cost only where every record has one that can be added.
fn usage_total(records: &[&Value]) -> Value {
    let mut sources: Vec<(Value, u64, BTreeMap<String, u64>)> = Vec::new();
    for record in records {
        // A record that states no counter adds no source.
        if record["usage"]["tokens"]
            .as_object()
            .is_none_or(|tokens| tokens.is_empty())
        {
            continue;
        }
        let source = &record["source"];
        let key = match source["kind"].as_str().unwrap() {
            "attempt" => json!({ "adapter": source["adapter"] }),
            "call" => json!({ "provider": source["provider"] }),
            kind => panic!("{kind} is no kind of usage source"),
        };
        let index = sources
            .iter()
            .position(|(known, _, _)| *known == key)
            .unwrap_or_else(|| {
                sources.push((key, 0, BTreeMap::new()));
                sources.len() - 1
            });
        sources[index].1 += 1;
        for (counter, value) in record["usage"]["tokens"].as_object().unwrap() {
            *sources[index].2.entry(counter.clone()).or_default() += number(value);
        }
    }
    let cost = |member: &str, same: &[&str]| {
        let costs: Vec<&Value> = records
            .iter()
            .map(|record| &record["usage"][member])
            .collect();
        let Some(first) = costs.first() else {
            return json!({ "absent": "no-records" });
        };
        // The first record with no cost says why, where it states why it
        // has no estimate (AH-USAGE-4).
        if let Some(index) = costs.iter().position(|cost| cost.is_null()) {
            let gap = &records[index]["usage"]["estimate_gap"];
            if member == "estimated_cost" && gap.is_string() {
                return json!({ "absent": gap });
            }
            return json!({ "absent": "incomplete-coverage" });
        }
        if costs
            .iter()
            .any(|cost| same.iter().any(|name| cost[name] != first[name]))
        {
            return json!({ "absent": "incompatible" });
        }
        let mut total = (*first).clone();
        let amount: f64 = costs
            .iter()
            .map(|cost| cost["amount"].as_f64().unwrap())
            .sum();
        total["amount"] = json!(amount);
        json!({ "total": total })
    };
    let mut total = json!({
        "records": records.len(),
        "reported_cost": cost("reported_cost", &["currency"]),
        "estimated_cost":
            cost("estimated_cost", &["currency", "price_table", "price_table_version"]),
    });
    if !sources.is_empty() {
        total["tokens"] = sources
            .into_iter()
            .map(|(source, records, tokens)| {
                json!({ "source": source, "records": records, "tokens": tokens })
            })
            .collect();
    }
    total
}

/// Whether two documents are equal, with amounts compared as the sums of
/// decimal fractions they are.
fn same_amounts(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            (left.as_f64().unwrap() - right.as_f64().unwrap()).abs() < 1e-9
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same_amounts(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(name, member)| {
                    right
                        .get(name)
                        .is_some_and(|other| same_amounts(member, other))
                })
        }
        _ => left == right,
    }
}

#[test]
fn t_run_8_the_totals_of_an_example_ledger_are_those_of_its_records() {
    let sessions = sessions();
    // The run of each ledger, by its session and its identifier.
    let key = |session: &Value, run: &Value| (text(session).to_string(), text(run).to_string());
    let mut runs: BTreeMap<(String, String), Value> = BTreeMap::new();
    for (_, ledger) in documents("UsageLedger") {
        for run in ledger["runs"].as_array().unwrap() {
            runs.insert(key(&ledger["session"], &run["run"]), run.clone());
        }
    }
    assert!(runs.len() >= 4);
    let mut with_children = 0;
    for ((session, run), entry) in &runs {
        let place = format!("{session} {run}");
        let events = &sessions[session];
        let of_run = |kind: &str| -> Vec<&Value> {
            events
                .iter()
                .filter(|event| event["kind"] == kind && event["run"] == **run)
                .collect()
        };
        // The ledger holds the usage the run's events recorded, in order.
        let recorded: Vec<&Value> = of_run("usage").iter().map(|event| &event["body"]).collect();
        let records: Vec<&Value> = entry["records"].as_array().unwrap().iter().collect();
        assert_eq!(records, recorded, "{place}");

        let kind = |kind: &str| -> Vec<&Value> {
            let of_kind = records
                .iter()
                .filter(|record| record["source"]["kind"] == kind);
            of_kind.copied().collect()
        };
        let totals = &entry["totals"];
        let direct = usage_total(&kind("attempt"));
        assert!(
            same_amounts(&totals["direct"], &direct),
            "{place}: {direct}"
        );
        let tool_calls = usage_total(&kind("call"));
        assert!(
            same_amounts(&totals["tool_calls"], &tool_calls),
            "{place}: {tool_calls}"
        );

        // The report holds the same totals (AH-USAGE-6), and names the
        // children whose records the total with children counts once.
        let ended: Vec<&Value> = ["run-completed", "run-failed", "run-cancelled"]
            .iter()
            .flat_map(|kind| of_run(kind))
            .collect();
        let [ended] = ended[..] else {
            panic!("{place}: the run has not one terminal event");
        };
        let report = &ended["body"]["report"];
        assert_eq!(&report["usage"], totals, "{place}");
        let mut all = records.clone();
        for child in report["children"].as_array().into_iter().flatten() {
            // The child of the examples has no child of its own, so its own
            // records are all it adds.
            let child = &runs[&key(&child["session"], &child["run"])];
            let records = child["records"].as_array().unwrap();
            let counted = number(&child["totals"]["with_children"]["records"]);
            assert_eq!(counted, records.len() as u64, "{place}");
            all.extend(records);
            with_children += 1;
        }
        let whole = usage_total(&all);
        assert!(
            same_amounts(&totals["with_children"], &whole),
            "{place}: {whole}"
        );
    }
    assert!(with_children >= 1);
}

#[test]
fn t_run_8_a_message_with_a_member_that_names_another_message_is_read_as_its_own() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let request = example("Request.turn-start.json");
    let response = example("Response.result.json");
    let refusal = example("Response.error.json");
    let frame = example("EventFrame.outcome.json");
    let notice = example("NoticeFrame.progress.json");
    let with = |message: &Value, member: &str, value: Value| {
        let mut changed = message.clone();
        changed
            .as_object_mut()
            .unwrap()
            .insert(member.into(), value);
        changed
    };

    // A member that tells one message apart is an unknown member of another.
    let cases = [
        (with(&request, "result", json!({ "n": 1 })), "request"),
        (with(&request, "event", json!(1)), "request"),
        (with(&response, "event", json!(1)), "response"),
        (with(&response, "notice", json!("n")), "response"),
        (with(&response, "follow", json!("req_3")), "response"),
        (with(&refusal, "result", Value::Null), "response"),
        (with(&frame, "result", json!({ "n": 1 })), "event"),
        (with(&frame, "error", json!("e")), "event"),
        (with(&notice, "result", json!({ "n": 1 })), "notice"),
    ];
    for (message, expected) in cases {
        assert!(admitted(&validator, "Message", &message), "{message}");
        let read = match serde_json::from_value::<Message>(message.clone()).unwrap() {
            Message::Request(_) => "request",
            Message::Response(_) => "response",
            Message::Event(_) => "event",
            Message::Notice(_) => "notice",
        };
        assert_eq!(read, expected, "{message}");
    }

    // A response holds a result or an error and never both, and a message
    // with none of the telling members is no message.
    let both = with(&refusal, "result", json!({}));
    assert!(!admitted(&validator, "Message", &both));
    // A request's parameters and a response's result are objects.
    for (message, member) in [(&request, "params"), (&response, "result")] {
        for value in [json!([]), json!("text"), json!(7), Value::Null] {
            let changed = with(message, member, value);
            assert!(!admitted(&validator, "Message", &changed), "{changed}");
        }
    }
    assert!(!admitted(&validator, "Message", &json!({ "id": "req_1" })));
}

#[test]
fn t_run_8_an_example_call_request_holds_its_endpoints_caller() {
    // The caller's object of a tool endpoint is sent with every call to it
    // (TOOL-46).
    let profile = example("Profile.assistant.json");
    let requests = documents("CallRequest");
    assert!(requests.len() >= 2);
    for (file, request) in requests {
        let endpoint = profile["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| {
                entry["tools"]
                    .as_array()
                    .unwrap()
                    .contains(&request["tool"])
            })
            .unwrap_or_else(|| panic!("{file}: no provider of the profile has the tool"));
        let caller = &endpoint["source"]["tool_endpoint"]["caller"];
        assert!(caller.is_object(), "{file}");
        assert_eq!(&request["caller"], caller, "{file}");
    }
}

//
// What the loop and its callers share
//

#[test]
fn tool_2_the_effect_classes_are_ordered_read_change_external() {
    assert!(EffectClass::Read < EffectClass::Change);
    assert!(EffectClass::Change < EffectClass::External);
    let mut classes = [
        EffectClass::External,
        EffectClass::Read,
        EffectClass::Change,
    ];
    classes.sort();
    assert_eq!(
        classes,
        [
            EffectClass::Read,
            EffectClass::Change,
            EffectClass::External
        ]
    );
    // A tool whose class depends on the input can be as wide as any call.
    assert_eq!(ToolEffect::Read.widest(), EffectClass::Read);
    assert_eq!(ToolEffect::Change.widest(), EffectClass::Change);
    assert_eq!(ToolEffect::External.widest(), EffectClass::External);
    assert_eq!(ToolEffect::ByInput.widest(), EffectClass::External);
}

#[test]
fn agent_16_a_loop_tools_descriptor_states_the_members_of_its_committed_input() {
    let bundle = committed(BUNDLE_FILE);
    let names = |value: &Value| -> BTreeSet<String> {
        match value {
            Value::Object(members) => members.keys().cloned().collect(),
            Value::Array(names) => names.iter().map(|name| text(name).to_string()).collect(),
            _ => BTreeSet::new(),
        }
    };
    let mut seen = BTreeSet::new();
    for tool in LoopTool::ALL {
        let descriptor = tool.descriptor(&LoopTool::ALL);
        assert_eq!(descriptor.name.as_str(), tool.name());
        assert_eq!(LoopTool::named(tool.name()), Some(tool));
        assert_eq!(serde_json::to_value(tool).unwrap(), json!(tool.name()));
        let committed = &bundle["$defs"][tool.input()];
        assert!(committed.is_object(), "{} has no schema", tool.input());
        assert!(RECORDS.iter().any(|(name, _)| *name == tool.input()));
        let stated = &descriptor.input_schema;
        assert_eq!(
            names(&stated["properties"]),
            names(&committed["properties"]),
            "{}",
            tool.name()
        );
        assert_eq!(
            names(&stated["required"]),
            names(&committed["required"]),
            "{}",
            tool.name()
        );
        // A model's input with a member the tool does not name is refused.
        assert_eq!(stated["additionalProperties"], json!(false));
        seen.insert(tool.name());
    }
    assert_eq!(seen.len(), 4);
    assert_eq!(LoopTool::named("list_flavors"), None);
    // `finish` states the three endings the committed schema has.
    let endings: Vec<Value> = [Ending::Completed, Ending::Question, Ending::GaveUp]
        .iter()
        .map(|ending| serde_json::to_value(ending).unwrap())
        .collect();
    assert_eq!(
        LoopTool::Finish.descriptor(&[]).input_schema["properties"]["how"]["enum"],
        Value::Array(endings)
    );
}

#[test]
fn the_loops_classes_are_the_alternatives_of_their_schema() {
    let bundle = committed(BUNDLE_FILE);
    let written: Vec<&str> = bundle["$defs"]["LoopClass"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|alternative| text(&alternative["const"]))
        .collect();
    let names: Vec<&str> = LoopClass::ALL.iter().map(|class| class.name()).collect();
    assert_eq!(written, names);
    assert_eq!(
        names,
        [
            "limit",
            "owed",
            "empty-response",
            "ended",
            "ceiling",
            "unlabeled",
            "handle",
            "destination",
            "cancelled",
            "not-run",
            "child",
            "busy",
            "store",
            "closed"
        ]
    );
    for class in LoopClass::ALL {
        let as_class = Class::from(*class);
        assert_eq!(as_class.as_str(), class.name());
        assert!(as_class == *class);
        assert_eq!(
            serde_json::to_value(class).unwrap(),
            serde_json::to_value(&as_class).unwrap()
        );
    }
}

#[test]
fn a_tool_refusal_keeps_missing_evidence_distinct_from_a_label_that_prevents_sending() {
    for (class, name) in [(Class::evidence(), "evidence"), (Class::label(), "label")] {
        let refusal = Disposition::Refused { class };
        let record = json!({"state":"refused", "class":name});
        assert_eq!(serde_json::to_value(&refusal).unwrap(), record);
        assert_eq!(
            serde_json::from_value::<Disposition>(record).unwrap(),
            refusal
        );
    }
}

#[test]
fn a_digest_is_the_sha_256_of_its_bytes_in_hexadecimal() {
    let digest = Digest::of(b"abc");
    assert_eq!(
        digest.as_str(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(Digest::from_bytes(digest.to_bytes()), digest);
    assert_eq!(digest.to_bytes()[0], 0xba);
    assert_eq!(digest.to_bytes()[31], 0xad);
}

#[test]
fn the_public_label_is_the_one_with_no_clause_and_no_atom() {
    assert!(Label::default().is_public());
    let public: Label =
        serde_json::from_value(json!({ "confidentiality": [], "integrity": [] })).unwrap();
    assert!(public.is_public());
    for (_, document) in documents("ToolOutcome") {
        if let Some(label) = document.get("label") {
            let empty = label["confidentiality"] == json!([]) && label["integrity"] == json!([]);
            let label: Label = serde_json::from_value(label.clone()).unwrap();
            assert_eq!(label.is_public(), empty, "{label:?}");
        }
    }
    let vouched = kernel::Label {
        confidentiality: Default::default(),
        integrity: [integrity_atoms().remove(0)].into_iter().collect(),
    };
    assert!(!Label::from(vouched).is_public());
}

#[test]
fn a_confidentiality_declaration_claims_no_integrity() {
    let clauses = json!([[{ "user": "did:key:ada" }]]);
    let declared: Confidentiality = serde_json::from_value(clauses.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(declared.label()).unwrap(),
        json!({ "confidentiality": clauses, "integrity": [] })
    );
}

#[test]
fn a_connection_secret_is_not_shown_when_debugged() {
    let params = ConnectParams {
        secret: Some(ConnectionSecret("open-sesame".into())),
        ..Default::default()
    };
    let shown = format!("{params:?}");
    assert!(!shown.contains("open-sesame"), "{shown}");
    assert!(shown.contains("ConnectionSecret(..)"), "{shown}");
}

/// Decodes a profile's member, describes it, and checks that a caller is
/// told what the profile says.
#[track_caller]
fn described<P, D>(stated: Value)
where
    P: serde::de::DeserializeOwned,
    D: for<'a> From<&'a P> + serde::Serialize,
{
    let profile: P = serde_json::from_value(stated.clone()).unwrap();
    assert_eq!(serde_json::to_value(D::from(&profile)).unwrap(), stated);
}

#[test]
fn run_2_a_description_states_the_limits_of_its_profile() {
    let mut limits = json!({
        "model_requests": 1,
        "tool_calls": 2,
        "elapsed_ms": 3,
        "output_bytes": 4,
        "model_attempts": 5,
    });
    described::<Limits, DescribedLimits>(limits.clone());
    limits["context_tokens"] = json!(6);
    limits["cost"] = json!({ "amount": 7.5, "currency": "USD" });
    described::<Limits, DescribedLimits>(limits);

    for network in [
        json!({ "posture": "none" }),
        json!({ "posture": "constrained", "destinations": ["bakery.example"] }),
        json!({ "posture": "general" }),
    ] {
        described::<NetworkPosture, DescribedNetwork>(network);
    }
    for replacement in [
        json!({ "when": "never" }),
        json!({ "when": "at-share", "share": 0.5 }),
    ] {
        described::<ContextReplacement, DescribedContextReplacement>(replacement);
    }
}

#[test]
fn agent_50_a_prompt_part_is_text_or_an_image_and_not_both() {
    let image = json!({ "digest": "e".repeat(64), "media_type": "image/png", "bytes": 20480 });
    let text: PromptPart =
        serde_json::from_value(json!({ "role": "context", "text": "a" })).unwrap();
    let pictured: PromptPart =
        serde_json::from_value(json!({ "role": "context", "image": image })).unwrap();

    assert_eq!(text.content, PartContent::Text("a".into()));
    assert_eq!(text.content.digest(), Digest::of(b"a"));
    // An image's bytes are its file's, which its digest names.
    assert_eq!(pictured.content.as_text(), None);
    assert_eq!(
        serde_json::to_value(pictured.content.digest()).unwrap(),
        image["digest"]
    );
    assert_eq!(
        serde_json::to_value(&pictured).unwrap(),
        json!({ "role": "context", "image": image })
    );
    // A part with neither, and a part with both, is refused by the schema
    // and by the decoder alike.
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    for refused in [
        json!({ "role": "context" }),
        json!({ "role": "context", "text": "a", "image": image }),
    ] {
        assert!(
            validator.check("PromptPart", &refused).is_err(),
            "{refused}"
        );
        assert!(
            serde_json::from_value::<PromptPart>(refused.clone()).is_err(),
            "{refused}"
        );
    }
}

#[test]
fn agent_50_evidence_made_over_a_parts_bytes_is_what_the_kernel_accepts() {
    let text = "Order two sourdough loaves for Friday.";
    let captured = CapturedCommand {
        source: "prompt".into(),
        kernel_name: "kernel".into(),
        surface: "console".into(),
        subject: "did:key:z6MkAda".into(),
        capture: "capture-1".into(),
        slot_digest: [7; 32],
        label: Label::default(),
    };
    let evidence = PromptEvidence::direct_command(captured.clone(), text);
    assert_eq!(evidence.capture(), Some("capture-1"));
    let bound: kernel::PromptSlotBound = evidence.clone().into();
    assert_eq!(
        bound.influence.value_digest,
        Digest::of(text.as_bytes()).to_bytes()
    );
    // The surface's own capture is the same record, so the kernel accepts
    // the one against the other, and refuses evidence over other bytes.
    let capture: kernel::PromptSlotBound = PromptEvidence::direct_command(captured, text).into();
    let accepts = |presented: &kernel::PromptSlotBound| {
        kernel::verify_prompt_slot_bound(
            presented,
            Some(&capture),
            kernel::PromptSlotRole::DirectCommand,
            &kernel::Label::default(),
            &[],
        )
    };
    assert!(accepts(&bound));
    let mut other = bound.clone();
    other.influence.value_digest = Digest::of(b"Order three.").to_bytes();
    assert!(!accepts(&other));
    // Evidence the examples hold names its capture.
    let part = example("TurnStartParams.command.json");
    let stated: PromptEvidence =
        serde_json::from_value(part["parts"][0]["evidence"].clone()).unwrap();
    assert!(stated.capture().is_some());
    let stated: kernel::PromptSlotBound = stated.into();
    let bytes = text_of(&part["parts"][0]["text"]).as_bytes();
    assert_eq!(stated.influence.value_digest, Digest::of(bytes).to_bytes());
}

fn text_of(value: &Value) -> &str {
    value.as_str().expect("a string")
}

#[test]
fn tool_8_an_origin_an_example_states_is_one_the_kernel_labels() {
    let mut kinds = BTreeSet::new();
    for (file, document) in documents("ToolOutcome") {
        let outcome: ToolOutcome = serde_json::from_value(document).unwrap();
        let Some(stated) = outcome.origin else {
            continue;
        };
        kinds.insert(
            serde_json::to_value(&stated.origin).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string(),
        );
        let stamp = kernel::IngestStamp {
            authenticated_origin: stated.authenticated.map(Into::into),
            received_at: stated.received_at,
            value_digest: stated.value_digest.to_bytes(),
            confidentiality: Default::default(),
        };
        let label = kernel::external_ingest_label(&stated.origin.into(), &stamp);
        assert!(label.is_some(), "{file}: the kernel refuses the origin");
    }
    assert_eq!(kinds.len(), 4, "the examples state every kind of origin");
}

#[test]
fn only_writes_can_declare_a_well_formed_sink() {
    let mut row = example("ToolList.notes.json")["tools"][0].clone();
    let parse = |row: &Value| {
        serde_json::from_value::<harness_records::DescribedTool>(row.clone()).unwrap()
    };
    for (effect, admitted) in [
        ("read", false),
        ("external", false),
        ("write", true),
        ("change", true),
    ] {
        row["effect"] = effect.into();
        let tool = parse(&row);
        assert_eq!(tool.sink.is_some(), admitted);
        assert!(
            serde_json::to_value(tool.descriptor)
                .unwrap()
                .get("sink")
                .is_none()
        );
    }
    assert!(serde_json::from_value::<harness_records::Sink>(json!([[]])).is_err());
    assert!(serde_json::from_value::<Label>(json!([[], []])).is_err());
    for invalid in [
        json!([[]]),
        json!(false),
        json!({}),
        json!({"confidentiality":[[]]}),
        json!({"confidentiality":[["nonsense"]]}),
        json!({"confidentiality":[],"integrity":null}),
    ] {
        row["sink"] = invalid;
        assert!(parse(&row).sink.is_none());
    }
}

#[test]
fn a_malformed_prompt_declaration_refuses_the_profile() {
    let bundle = committed(BUNDLE_FILE);
    let validator = Validator { bundle: &bundle };
    let mut p = example("Profile.assistant.json");
    for invalid in [
        Value::Null,
        json!("public"),
        json!([[]]),
        json!([[{"other":"ada"}]]),
    ] {
        p["prompt_confidentiality"] = invalid.clone();
        assert!(validator.check("Profile", &p).is_err(), "{invalid}");
        assert!(serde_json::from_value::<Profile>(p.clone()).is_err());
    }
}

#[test]
fn agent_15_a_result_schema_keeps_the_text_its_author_wrote() {
    let text = r#"{ "type": "object", "required": ["b", "a"], "minProperties": 2.0 }"#;
    let schema: ResultSchema = serde_json::from_str(text).unwrap();

    assert_eq!(schema.text(), text);
    assert_eq!(serde_json::to_string(&schema).unwrap(), text);
    let value: Value = serde_json::from_str(text).unwrap();
    assert_eq!(*schema.value(), value);
    // Two schemas are one where their texts are, and not only their values.
    assert_eq!(schema, schema.clone());
    let encoded = ResultSchema::from(value.clone());
    assert_eq!(encoded.value(), schema.value());
    assert_eq!(encoded.text(), value.to_string());
    assert_ne!(encoded, schema);
    assert!(format!("{schema:?}").contains("minProperties"));
    // A text that JSON admits and a value cannot hold is no schema.
    assert!(serde_json::from_str::<ResultSchema>(r#"{ "maximum": 1e999 }"#).is_err());
}

#[test]
fn agent_15_a_profile_says_where_its_schema_is_shown_or_does_not() {
    for (written, place) in [
        (json!({ "schema": true }), None),
        (
            json!({ "schema": true, "shown": "instructions" }),
            Some(SchemaPlace::Instructions),
        ),
        (
            json!({ "schema": true, "shown": "prompt" }),
            Some(SchemaPlace::Prompt),
        ),
    ] {
        let owed: ProfileOwed =
            serde_json::from_value(json!({ "result": written.clone() })).unwrap();
        let ProfileOwed::Result { schema, shown } = &owed else {
            panic!("{owed:?} is no result");
        };
        assert_eq!((schema.value(), *shown), (&json!(true), place));
        assert_eq!(
            serde_json::to_value(&owed).unwrap(),
            json!({ "result": written })
        );
        // What the run owes is the same wherever the schema is shown.
        assert_eq!(
            Owed::from(owed),
            Owed::Result {
                schema: json!(true)
            }
        );
    }
    let receipt = ProfileOwed::Receipt {
        name: "sent".into(),
    };
    assert_eq!(
        Owed::from(receipt),
        Owed::Receipt {
            name: "sent".into()
        }
    );
    let elsewhere = json!({ "result": { "schema": true, "shown": "tool" } });
    assert!(serde_json::from_value::<ProfileOwed>(elsewhere).is_err());
}

#[test]
fn agent_16_submit_result_says_that_it_ends_the_run_where_nothing_else_does() {
    let ends = "an accepted submission ends the run after this turn";
    let alone = LoopTool::SubmitResult.descriptor(&[LoopTool::SubmitResult]);
    assert!(alone.description.contains(ends));
    let beside = LoopTool::SubmitResult.descriptor(&LoopTool::ALL);
    assert!(!beside.description.contains(ends));
    assert_eq!(alone.input_schema, beside.input_schema);
}

//
// What a run read (TOOL-6, T-TOOL-18)
//

/// The outcome of the call `call`, which read `sources` and showed the model
/// all that it returned.
fn call_that_read(call: &str, label: &Label, sources: Vec<SourceRead>) -> ToolCallOutcome {
    let event = event_with("/body/raw/outcome");
    let mut outcome: ToolCallOutcome = serde_json::from_value(event["body"].clone()).unwrap();
    outcome.record.call = call.into();
    outcome.record.outcome = ShownOutcome {
        disposition: Disposition::Ok,
        view: Some(ShownView {
            text: String::new(),
            fields: None,
            attachments: vec![],
            cut: None,
        }),
    };
    let raw = outcome.raw.as_mut().unwrap();
    raw.label = Some(label.clone());
    raw.outcome = Some(ToolOutcome {
        view: Some(ModelView::default()),
        sources,
        ..ToolOutcome::of(Disposition::Ok)
    });
    outcome
}

/// Compares the list and not `left_out`, which counts the reads after the
/// thousandth source. No example has that many, and one states a count only
/// so that an example uses the member.
#[test]
fn t_tool_18_an_example_report_lists_what_the_outcomes_of_its_run_showed() {
    let mut listed = 0;
    for (session, events) in sessions() {
        let mut runs: BTreeMap<&str, ReportedSources> = BTreeMap::new();
        for event in &events {
            let Some(run) = event["run"].as_str() else {
                continue;
            };
            let read = runs.entry(run).or_default();
            if event["kind"] == "tool-call-outcome" {
                read.add(
                    &serde_json::from_value(event["body"].clone()).unwrap(),
                    None,
                );
            }
            if let Some(report) = event.pointer("/body/report") {
                let report: TerminalReport = serde_json::from_value(report.clone()).unwrap();
                assert_eq!(report.sources.listed, read.listed, "{session} {run}");
                listed += read.listed.len();
            }
        }
    }
    assert!(listed >= 4);
}

#[test]
fn t_tool_18_a_source_is_listed_once_for_each_label_with_the_calls_that_read_it() {
    let hours = SourceRead::page("https://mill.example/hours".into(), Digest::of(b"07:00"));
    let part = SourceRead {
        whole: false,
        ..hours.clone()
    };
    let notes = SourceRead::file("notes.md".into(), b"Twelve loaves of rye.");
    let public = Label::default();
    let private: Label = serde_json::from_value(json!({
        "confidentiality": [[{ "user": "ada" }]], "integrity": []
    }))
    .unwrap();
    let mut sources = ReportedSources::default();
    assert!(sources.is_empty());

    for (call, label, read) in [
        ("first", &public, vec![part.clone()]),
        ("second", &public, vec![hours.clone(), hours.clone()]),
        ("third", &private, vec![part.clone(), notes.clone()]),
    ] {
        sources.add(&call_that_read(call, label, read), None);
    }

    let listed = |read: &SourceRead, label: &Label, calls: &[&str]| ReportedSource {
        read: read.clone(),
        label: Some(label.clone()),
        calls: calls.iter().map(|call| (*call).into()).collect(),
    };
    assert_eq!(
        sources,
        ReportedSources {
            listed: vec![
                listed(&hours, &public, &["first", "second"]),
                listed(&part, &private, &["third"]),
                listed(&notes, &private, &["third"]),
            ],
            left_out: 0,
        }
    );
}

#[test]
fn t_tool_18_a_source_is_whole_only_where_the_model_was_shown_all_that_was_read() {
    type Change = fn(&mut ToolCallOutcome);
    let cases: [(&str, Change, Option<bool>); 7] = [
        ("all of it", |_| {}, Some(true)),
        (
            "a view that was cut",
            |call| {
                let view = call.record.outcome.view.as_mut().unwrap();
                view.cut = Some(Cut {
                    shown_bytes: 6,
                    whole_bytes: 21,
                });
            },
            Some(false),
        ),
        (
            "an attachment that was left out",
            |call| {
                let returned = call.raw.as_mut().unwrap().outcome.as_mut().unwrap();
                returned.view.as_mut().unwrap().attachments = vec![Attachment {
                    digest: Digest::of(b"a photo"),
                    media_type: "image/png".into(),
                    bytes: 7,
                }];
            },
            Some(false),
        ),
        (
            "an outcome that was withheld",
            |call| {
                call.record.outcome.disposition = Disposition::Withheld {
                    class: Class::authority(),
                };
            },
            None,
        ),
        ("no view", |call| call.record.outcome.view = None, None),
        ("no raw record", |call| call.raw = None, None),
        (
            "no provider that was invoked",
            |call| call.raw.as_mut().unwrap().outcome = None,
            None,
        ),
    ];
    for (case, change, whole) in cases {
        let notes = SourceRead::file("notes.md".into(), b"Twelve loaves of rye.");
        let mut call = call_that_read("read", &Label::default(), vec![notes]);
        change(&mut call);
        let mut sources = ReportedSources::default();
        sources.add(&call, None);
        let listed: Vec<_> = sources.listed.iter().map(|s| s.read.whole).collect();
        assert_eq!(listed, Vec::from_iter(whole), "{case}");
    }
}

#[test]
fn t_tool_18_a_report_counts_the_reads_after_its_thousandth_source() {
    let read = (0..1002)
        .map(|n| SourceRead::file(format!("{n}.md"), b"rye"))
        .collect();
    let mut sources = ReportedSources::default();
    sources.add(&call_that_read("read", &Label::default(), read), None);
    assert_eq!((sources.listed.len(), sources.left_out), (1000, 2));
}
