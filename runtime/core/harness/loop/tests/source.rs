//! Readings of the loop's manifest and source (T-AGENT-1, T-AGENT-2). They
//! read files and run nothing.

#![cfg(not(target_arch = "wasm32"))]

use std::{fs, path::Path};

/// The source files of a crate, with their text.
fn sources(package: &str) -> Vec<(String, String)> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(package)
        .join("src");
    let mut files: Vec<(String, String)> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .map(|path| {
            (
                path.file_name().unwrap().to_str().unwrap().to_owned(),
                fs::read_to_string(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

/// The part of a source file that is the crate's own code and not its unit
/// tests, which name tools and labels of their own.
fn code(text: &str) -> &str {
    text.split("#[cfg(test)]").next().unwrap()
}

/// The string literals of Rust source, outside comments.
fn literals(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '/' if characters.peek() == Some(&'/') => {
                for skipped in characters.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
            }
            '\'' => {
                // A character literal, which may hold a quotation mark.
                let mut ahead = characters.clone();
                let first = ahead.next();
                let second = ahead.next();
                if first == Some('\\') {
                    characters.next();
                    characters.next();
                    characters.next();
                } else if second == Some('\'') {
                    characters.next();
                    characters.next();
                }
            }
            '"' => {
                let mut literal = String::new();
                while let Some(inside) = characters.next() {
                    match inside {
                        '\\' => {
                            if let Some(escaped) = characters.next() {
                                literal.push(escaped);
                            }
                        }
                        '"' => break,
                        other => literal.push(other),
                    }
                }
                found.push(literal);
            }
            _ => {}
        }
    }
    found
}

#[test]
fn t_agent_1_the_manifest_lists_the_records_the_store_and_the_kernel_and_no_provider() {
    let manifest =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();

    // Every dependency that is a crate of this repository names a path.
    let dependencies = manifest.split("dev-dependencies]").next().unwrap();
    let mut paths: Vec<&str> = dependencies
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split("path = \"").nth(1))
        .map(|rest| rest.split('"').next().unwrap())
        .collect();
    paths.sort();

    assert_eq!(paths, ["../../kernel", "../records", "../store"]);
    let names: Vec<&str> = manifest
        .lines()
        .filter(|line| line.contains(" = ") && !line.trim_start().starts_with(['#', '[']))
        .map(|line| line.split(" = ").next().unwrap().trim())
        .filter(|name| !["name", "version", "edition", "publish", "faults"].contains(name))
        .collect();
    assert_eq!(
        names,
        [
            "commonfabric-core-kernel",
            "harness-records",
            "harness-store",
            "serde",
            "serde_json",
            "tokio",
            "harness-store",
            "tempfile",
            "tokio",
        ]
    );
}

#[test]
fn t_agent_1_the_source_holds_no_tool_name() {
    // Every string of the loop's source that has the form of a tool's name
    // is listed here with what it is. A name of a provider's tool added to
    // the source is in none of these lists, and fails the test. The four
    // tools of the loop are named in the records crate (AGENT-16), so the
    // source holds none of their names either.
    //
    // The member of a `submit_result` input that the profile's schema is
    // put in place of.
    const INPUT_MEMBERS: &[&str] = &["result"];
    // The words of JSON Schema the check of an input reads.
    const SCHEMA_WORDS: &[&str] = &[
        "type",
        "string",
        "object",
        "properties",
        "enum",
        "required",
        "array",
        "items",
        "const",
        "minimum",
        "maximum",
        "not",
        "title",
        "description",
        "default",
        "examples",
        "deprecated",
        "format",
        "definitions",
        "boolean",
        "null",
        "number",
        "integer",
        "additionalProperties",
        "minProperties",
        "maxProperties",
        "minItems",
        "maxItems",
        "minLength",
        "maxLength",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "anyOf",
        "oneOf",
        "allOf",
        "readOnly",
        "writeOnly",
    ];
    // The fields of a profile, of a request to open a session, and of a
    // snapshot that a refusal names (AGENT-39, RUN-14, RUN-25).
    const PROFILE_FIELDS: &[&str] = &[
        "mounts",
        "enforcement",
        "prompt_confidentiality",
        "working_directory",
        "session",
        "profile",
        "ceiling",
        "trust",
        "default_label",
        "owes",
        "credential",
        "model",
        "tools",
        "network",
        "providers",
        "child_profiles",
        "loop_tools",
    ];
    // The members of a value the session holds for a withheld outcome, the
    // target the crate is empty on, the feature of its defects, the fields
    // a command's debug form shows and its name, the words of a caveat's
    // discharge on a request, the scope of the release of the person's
    // words, and the scope of a browsing session's atom.
    const OTHER: &[&str] = &[
        "Command",
        "browsingScope",
        "view",
        "referents",
        "wasm32",
        "faults",
        "words",
        "label",
        "subject",
        "capture",
        "action",
        "stateless",
        "supported",
        "conversation",
    ];
    let lists = [INPUT_MEMBERS, SCHEMA_WORDS, PROFILE_FIELDS, OTHER];

    let mut found: Vec<String> = Vec::new();
    for (_, text) in sources("loop") {
        for literal in literals(code(&text)) {
            if harness_records::ToolName::matches(&literal) && !found.contains(&literal) {
                found.push(literal);
            }
        }
    }

    let listed = |name: &String| lists.iter().any(|list| list.contains(&name.as_str()));
    let unlisted: Vec<&String> = found.iter().filter(|name| !listed(name)).collect();
    assert_eq!(unlisted, Vec::<&String>::new());
    // Every name listed is in the source, so the lists hold nothing stale.
    let stale: Vec<&&str> = lists
        .iter()
        .flat_map(|list| list.iter())
        .filter(|name| !found.iter().any(|found| found == *name))
        .collect();
    assert_eq!(stale, Vec::<&&str>::new());
    for tool in harness_records::LoopTool::ALL {
        assert!(!found.iter().any(|found| found == tool.name()), "{tool:?}");
    }
}

#[test]
fn t_agent_2_no_function_joins_labels_or_tests_a_flow_outside_the_kernel() {
    // The kernel's functions are called from one module of the loop, and no
    // other code of the loop or of the store reads what a label holds.
    const KERNEL_FUNCTIONS: &[&str] = &[
        "join_labels",
        "join_confidentiality",
        "join_integrity",
        "can_write",
        "within_ceiling",
        "can_access",
        "is_more_restrictive_cnf",
        "atom_le",
        "check_flows",
        "verify_prompt_slot_bound",
        "external_ingest_label",
        "valid_fetch_url",
    ];
    const LABEL_PARTS: &[&str] = &[".confidentiality", ".integrity", "Atom::", "IntegrityAtom"];

    let mut calls = 0;
    for package in ["loop", "store"] {
        for (file, text) in sources(package) {
            let text = code(&text);
            let lines = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"));
            for line in lines {
                let named = KERNEL_FUNCTIONS
                    .iter()
                    .chain(LABEL_PARTS)
                    .find(|name| line.contains(*name));
                if let Some(name) = named {
                    assert_eq!(
                        (package, file.as_str()),
                        ("loop", "labels.rs"),
                        "`{name}` in `{line}`"
                    );
                    calls += 1;
                }
            }
        }
    }
    // The module does call the kernel: the search is not empty.
    assert!(calls >= 5, "{calls}");
}
