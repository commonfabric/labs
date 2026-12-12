//! Generates Rust tables from the reference's pinned Unicode data.

#![forbid(unsafe_code)]
use serde_json::Value;
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    const UCD: &str = "../../../base/pattern-language/src/unicode-data.json";
    const TOKENIZER: &str = "../../../base/pattern-language/src/tokenizer.ts";
    println!("cargo:rerun-if-changed={UCD}");
    println!("cargo:rerun-if-changed={TOKENIZER}");
    #[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
    {
        println!("cargo:rerun-if-changed=build/compact.rs");
        compact::generate();
    }

    let data: Value = serde_json::from_str(&fs::read_to_string(UCD).unwrap()).unwrap();
    let tokenizer = fs::read_to_string(TOKENIZER).unwrap();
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
    for (source, name) in [
        ("lettersWithRemovableMarks", "STRIP_MARKS"),
        ("numbersInSingleCharacterScripts", "SINGLE_SCRIPT_NUMBERS"),
    ] {
        writeln!(output, "const {name}: &[(u32,u32)] = &[").unwrap();
        for [start, end] in reference_ranges(&tokenizer, source) {
            writeln!(output, "({start},{end}),").unwrap();
        }
        output.push_str("];\n");
    }
    output.push_str("const COMBINING_CLASSES: &[(u32,u32,u8)] = &[\n");
    for [start, end, class] in reference_ranges(&tokenizer, "combiningClasses") {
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

/// Reads the named TS array literal as sorted inclusive ranges, with an
/// optional third column for canonical combining class.
fn reference_ranges<const N: usize>(source: &str, name: &str) -> Vec<[u32; N]> {
    let (_, declaration) = source.split_once(&format!("const {name}")).unwrap();
    let (_, array) = declaration.split_once("= [").unwrap();
    let (array, _) = array.split_once("\n];").unwrap();
    let values = array.split([',', '[', ']']).filter_map(|literal| {
        let literal = literal.trim();
        if literal.is_empty() {
            None
        } else if let Some(hex) = literal.strip_prefix("0x") {
            Some(u32::from_str_radix(hex, 16).unwrap())
        } else {
            Some(literal.parse().unwrap())
        }
    });
    let values = values.collect::<Vec<_>>();
    let (ranges, remainder) = values.as_chunks::<N>();
    assert!(!ranges.is_empty() && remainder.is_empty(), "{name}");
    assert!(ranges.iter().all(|range| range[0] <= range[1]), "{name}");
    assert!(
        ranges.windows(2).all(|pair| pair[0][1] < pair[1][0]),
        "{name}"
    );
    ranges.to_vec()
}

#[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
#[path = "build/compact.rs"]
mod compact;
