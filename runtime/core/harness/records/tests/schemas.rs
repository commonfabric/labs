//! The committed schemas and examples of the records crate (T-RUN-8), and
//! the records crate's parts of T-RUN-7 and T-RUN-14.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::PathBuf,
};

use commonfabric_core_kernel as kernel;
use harness_records::{
    BUNDLE_FILE, CALLER_RECORD_MAX_BYTES, CallError, Event, INDEX_FILE, Label, METHODS, Message,
    Profile, PromptEvidence, PromptRole, RECORDS, Request, SentEvent, ShownEvent, Snapshot,
    WithheldEvent, bundle, index, label::KERNEL_FORMS, reencode,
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
             `{WRITE}=1 cargo test -p harness-records --test schemas` from `runtime/core` \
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
    let mut methods = BTreeMap::new();
    let mut results = 0;
    for (schema, file, text) in examples() {
        if schema != "Message" {
            continue;
        }
        match serde_json::from_str::<Message>(&text).unwrap() {
            Message::Request(request) => {
                methods.insert(request.id.clone(), request.method.clone());
            }
            Message::Response(response) => {
                let Ok(result) = &response.result else {
                    continue;
                };
                let method = methods
                    .get(&response.id)
                    .unwrap_or_else(|| panic!("{file} is the response to no request before it"));
                let method = METHODS.iter().find(|known| known.name == method).unwrap();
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
                results += 1;
            }
            _ => {}
        }
    }
    assert_eq!(
        results,
        METHODS.len(),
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
        Atom::SpaceReader { .. } => "space_reader",
        Atom::CustodySeal => "custody_seal",
        Atom::Runtime { .. } => "runtime",
        Atom::Redacted { .. } => "redacted",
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
        IntegrityAtom::PromptSlotInfluence(Box::new(influence())),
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
        IntegrityAtom::PromptSlotInfluence(_) => "prompt_slot_influence",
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
            "space_reader",
            "custody_seal",
            "runtime",
            "redacted",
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
            "prompt_slot_influence",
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
        confidentiality: vec![atoms.clone(), vec![kernel::Atom::CustodySeal]],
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
        "/providers/1/destination",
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
    request.map_or(Ok(()), |request| {
        request.call().map(drop).map_err(|error| error.to_string())
    })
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
    snapshot["schema"] = json!({ "name": "Snapshot", "revision": 7 });
    let later: Snapshot = serde_json::from_str(&snapshot.to_string()).unwrap();
    assert_eq!(later.schema.revision, 7);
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
        // labels, each raw record, how a resource is found, the operator's
        // detail of a failure, and the stamps of the event and of a report
        // in it.
        let mut expected = document.clone();
        without_members(&mut expected, &["raw", "labels", "locator", "detail"]);
        expected.as_object_mut().unwrap().remove("schema");
        if let Some(report) = expected.pointer_mut("/body/report") {
            report.as_object_mut().unwrap().remove("schema");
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
        17,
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
    "TranscriptEntry",
    "UsageLedger",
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
        "Mount",
        "ToolEndpoint",
        "EndpointAddress",
        "Secret",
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
fn t_run_6_a_sent_report_cannot_say_how_a_resource_is_found() {
    let bundle = committed(BUNDLE_FILE);
    let reached = reachable(&bundle, &["SentEvent", "SentReport", "SessionResult"]);
    assert!(reached.contains("SentResource"));
    assert!(!reached.contains("Resource") && !reached.contains("CallResource"));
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
}
