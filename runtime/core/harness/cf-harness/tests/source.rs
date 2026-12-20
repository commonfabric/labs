//! Readings of the source of every crate of the harness (T-AGENT-1). They
//! read files and run nothing.

#![cfg(not(target_arch = "wasm32"))]

use std::{fs, path::Path};

/// Names of products that drive the harness or supply it with tools. None
/// of them is in a crate of the harness or in a committed schema: what a
/// product is called travels in the `caller` object and the caller's record.
const PRODUCTS: &[&str] = &["loom", "cfs", "weaver", "weavers", "estuary"];

fn files(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn t_agent_1_no_crate_and_no_schema_of_the_harness_names_a_product() {
    let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for directory in [
        "kit/src",
        "records/src",
        "audit/src",
        "records/schemas",
        "store/src",
        "loop/src",
        "model/src",
        "external-tools/src",
        "reference-endpoint/src",
        "sandbox/src",
        "fabric/src",
        "knowledge/src",
        "web/src",
        "browsing/src",
        "skills/src",
        "cf-harness/src",
    ] {
        files(&harness.join(directory), &mut found);
    }
    assert!(found.len() > 50, "{}", found.len());
    for path in found {
        let text = fs::read_to_string(&path).unwrap().to_lowercase();
        let named = text
            .split(|character: char| !character.is_ascii_alphanumeric())
            .find(|word| PRODUCTS.contains(word));
        assert_eq!(named, None, "{}", path.display());
    }
}

#[test]
fn t_tool_6_no_engine_implementation_in_the_harness_dependency_graph() {
    use std::collections::{BTreeMap, BTreeSet};

    // Walk the locked graph, including dev dependencies. Merge versions
    // of a dependency conservatively, since the ban applies to every one.
    let mut graph = BTreeMap::<_, Vec<_>>::new();
    for package in include_str!("../../../Cargo.lock")
        .split("[[package]]")
        .skip(1)
    {
        let name = package
            .lines()
            .find_map(|l| l.strip_prefix("name = \""))
            .unwrap()
            .trim_end_matches('"');
        let dependencies = package
            .lines()
            .filter_map(|l| l.strip_prefix(" \""))
            .map(|s| s.split(['"', ' ']).next().unwrap());
        graph.entry(name).or_default().extend(dependencies);
    }
    // RUN-19 keeps the reader independent of the harness that wrote the records.
    let linked: Vec<_> = graph["harness-audit"]
        .iter()
        .copied()
        .filter(|name| name.starts_with("harness-"))
        .collect();
    assert_eq!(linked, ["harness-records"]);
    let mut pending: Vec<_> = graph
        .keys()
        .copied()
        .filter(|n| n.starts_with("harness-"))
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if seen.insert(name) {
            pending.extend(&graph[name]);
        }
    }
    assert!(seen.contains("harness-fabric") && seen.contains("commonfabric-core-client"));
    for name in [
        "commonfabric-core-server",
        "commonfabric-core-exec",
        "commonfabric-core-compiler",
    ] {
        assert!(!seen.contains(name), "{name}");
    }
}
