//! Generates Rust tables from the reference's pinned Unicode data.

#![forbid(unsafe_code)]
use serde_json::Value;
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    const UCD: &str = "../../../base/pattern-language/src/unicode-data.json";
    println!("cargo:rerun-if-changed={UCD}");
    let data: Value = serde_json::from_str(&fs::read_to_string(UCD).unwrap()).unwrap();
    assert_eq!(data["version"], "17.0.0");
    let mut output = String::new();
    for (source, name) in [
        ("marks", "MARKS"),
        ("lettersAndNumbers", "WORDS"),
        ("singleCharacterScripts", "SINGLES"),
    ] {
        let bounds = data[source].as_array().unwrap();
        writeln!(output, "const {name}: &[(u32,u32)] = &[").unwrap();
        assert!(bounds.len().is_multiple_of(2));
        for pair in bounds.chunks_exact(2) {
            writeln!(output, "({},{}),", pair[0], pair[1]).unwrap();
        }
        output.push_str("];\n");
    }
    for (source, name) in [("decompositions", "NFD"), ("caseFold", "CASE_FOLD")] {
        let mut mapping = data[source]
            .as_object()
            .unwrap()
            .iter()
            .map(|(point, text)| (point.parse::<u32>().unwrap(), text.as_str().unwrap()))
            .collect::<Vec<_>>();
        mapping.sort_unstable_by_key(|(point, _)| *point);
        writeln!(output, "const {name}: &[(u32,&str)] = &[").unwrap();
        for (point, text) in mapping {
            writeln!(output, "({point},{text:?}),").unwrap();
        }
        output.push_str("];\n");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("tokenizer_data.rs");
    fs::write(out, output).unwrap();
}
