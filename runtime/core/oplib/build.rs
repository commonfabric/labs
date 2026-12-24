//! Generates Rust tables from the reference's pinned Unicode data.

#![forbid(unsafe_code)]
use serde_json::Value;
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    const UCD: &str = "../../../base/pattern-language/src/unicode-data.json";
    println!("cargo:rerun-if-changed={UCD}");
    const CASING: &str = "casing.json";
    println!("cargo:rerun-if-changed={CASING}");
    let data: Value = serde_json::from_str(&fs::read_to_string(UCD).unwrap()).unwrap();
    let casing: Value = serde_json::from_str(&fs::read_to_string(CASING).unwrap()).unwrap();
    // Search reads the data, casing reads casing.json, and normalization
    // uses unicode-normalization. All three must be one Unicode version.
    let version = data["version"].as_str().unwrap();
    let (major, minor, update) = unicode_normalization::UNICODE_VERSION;
    let normalization = format!("{major}.{minor}.{update}");
    assert!(
        casing["version"] == version && normalization == version,
        "{UCD} is Unicode {version}, {CASING} is Unicode {}, and \
         unicode-normalization is Unicode {normalization}.",
        casing["version"],
    );
    compact::casing(&casing);
    #[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
    compact::generate();

    let mut output = String::new();
    for (source, name) in [
        ("marks", "MARKS"),
        ("lettersAndNumbers", "WORDS"),
        ("singleCharacterScripts", "SINGLES"),
        ("lettersWithRemovableMarks", "STRIP_MARKS"),
        ("numbersInSingleCharacterScripts", "SINGLE_SCRIPT_NUMBERS"),
    ] {
        writeln!(output, "const {name}: &[(u32,u32)] = &[").unwrap();
        for [start, end] in reference_ranges(&data, source) {
            writeln!(output, "({start},{end}),").unwrap();
        }
        output.push_str("];\n");
    }
    output.push_str("const COMBINING_CLASSES: &[(u32,u32,u8)] = &[\n");
    let classes: Vec<[u32; 3]> = serde_json::from_value(data["combiningClasses"].clone()).unwrap();
    for [start, end, class] in classes {
        let class = u8::try_from(class).unwrap();
        assert_ne!(class, 0);
        writeln!(output, "({start},{end},{class}),").unwrap();
    }
    output.push_str("];\n");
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

/// Reads the named Unicode table as sorted inclusive ranges, with an
/// optional third column for canonical combining class.
fn reference_ranges<const N: usize>(source: &Value, name: &str) -> Vec<[u32; N]> {
    let values: Vec<u32> = serde_json::from_value(source[name].clone()).unwrap();
    let (ranges, remainder) = values.as_chunks::<N>();
    assert!(!ranges.is_empty() && remainder.is_empty(), "{name}");
    assert!(ranges.iter().all(|range| range[0] <= range[1]), "{name}");
    assert!(
        ranges.windows(2).all(|pair| pair[0][1] < pair[1][0]),
        "{name}"
    );
    ranges.to_vec()
}

#[path = "build/compact.rs"]
mod compact;
