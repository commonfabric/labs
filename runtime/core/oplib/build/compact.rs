//! Generates the browser's sparse Unicode mappings from the pinned tables.

use std::{env, fmt::Write, fs, path::PathBuf};

use unicode_normalization::char::{
    canonical_combining_class, compose, decompose_canonical, decompose_compatible,
};

/// Each occupied page indexes up to 32 length-prefixed UTF-8 replacements.
/// The final offset bounds the last page.
#[derive(Default)]
struct Mapping {
    pages: Vec<(u16, u16)>,
    bytes: Vec<u8>,
}

impl Mapping {
    fn add(&mut self, c: char, replacement: &str) {
        let page = (c as u32 >> 5) as u16;
        if self.pages.last().is_none_or(|entry| entry.0 != page) {
            self.pages
                .push((page, self.bytes.len().try_into().unwrap()));
        }
        self.bytes.push(c as u8 & 31);
        self.bytes.push(replacement.len().try_into().unwrap());
        self.bytes.extend_from_slice(replacement.as_bytes());
    }

    fn write(mut self, out: &mut String, name: &str) {
        self.pages
            .push((u16::MAX, self.bytes.len().try_into().unwrap()));
        writeln!(
            out,
            "const {name}: Mapping = Mapping {{ pages: &{:?}, bytes: &{:?} }};",
            self.pages, self.bytes
        )
        .unwrap();
    }
}

/// Stores only the compatibility mappings that differ from canonical ones.
/// Hangul syllables use the arithmetic decomposition in the runtime.
pub(super) fn generate() {
    assert_eq!(unicode_normalization::UNICODE_VERSION, (17, 0, 0));
    let mut compositions = Vec::new();
    let mut classes = Vec::new();
    let mut canonical = Mapping::default();
    let mut compatibility = Mapping::default();
    let mut nfd = String::new();
    let mut nfkd = String::new();
    for c in char::MIN..=char::MAX {
        breakpoint(&mut classes, c, canonical_combining_class(c));
        if ('\u{ac00}'..='\u{d7a3}').contains(&c) {
            continue;
        }
        nfd.clear();
        nfkd.clear();
        decompose_canonical(c, |part| nfd.push(part));
        decompose_compatible(c, |part| nfkd.push(part));
        let mut buffer = [0; 4];
        let original: &str = c.encode_utf8(&mut buffer);
        if nfd != original {
            canonical.add(c, &nfd);
            // Only reversible canonical decompositions form NFC pairs.
            // A multi-step composition uses the composed prefix as its starter.
            let mut parts = nfd.chars();
            let last = parts.next_back().unwrap();
            if let Some(starter) = parts
                .next()
                .and_then(|first| parts.try_fold(first, compose))
                && compose(starter, last) == Some(c)
            {
                assert!(!last.is_ascii());
                // Each Unicode scalar fits in 21 bits.
                compositions.push((starter as u64) << 42 | (last as u64) << 21 | c as u64);
            }
        }
        if nfkd != nfd {
            compatibility.add(c, &nfkd);
        }
    }
    let mut output = String::new();
    compositions.sort_unstable();
    writeln!(output, "const COMPOSITIONS: &[u64] = &{compositions:?};").unwrap();
    canonical.write(&mut output, "CANONICAL");
    compatibility.write(&mut output, "COMPATIBILITY");
    writeln!(output, "const CLASSES: &[u32] = &{classes:?};").unwrap();
    casing(&mut output);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("compact.rs");
    fs::write(out, output).unwrap();
}

/// Stores the first scalar of each constant run with its property byte.
fn breakpoint(runs: &mut Vec<u32>, c: char, value: u8) {
    if runs.last().is_none_or(|&last| last as u8 != value) {
        runs.push((c as u32) << 8 | u32::from(value));
    }
}

/// Extracts the three contexts relevant to final sigma from Rust's default
/// lowercase conversion. An ignorable scalar passes the preceding letter's
/// context through, while a cased scalar supplies its own.
fn sigma_context(c: char) -> u8 {
    if format!("{c}Σ").to_lowercase().ends_with('ς') {
        1
    } else if format!("A{c}Σ").to_lowercase().ends_with('ς') {
        2
    } else {
        0
    }
}

/// Single-scalar case conversions often advance in parallel over a whole
/// alphabet, or every second scalar for alternating upper/lower pairs.
#[derive(Default)]
struct Case {
    ranges: Vec<(u32, u32, u32, u32)>,
    expansions: Mapping,
}

impl Case {
    fn add(&mut self, c: char, mut mapped: impl Iterator<Item = char>) {
        let first = mapped.next().unwrap();
        if let Some(second) = mapped.next() {
            let text: String = [first, second].into_iter().chain(mapped).collect();
            self.expansions.add(c, &text);
        } else if first != c {
            let (point, target) = (c as u32, first as u32);
            if let Some((start, end, base, step)) = self.ranges.last_mut()
                && point - *end <= 2
                && (*start == *end || point - *end == *step)
                && target == *base + (point - *start)
            {
                *step = point - *end;
                *end = point;
            } else {
                self.ranges.push((point, point, target, 1));
            }
        }
    }

    fn write(self, output: &mut String, name: &str) {
        self.expansions.write(output, name);
        writeln!(
            output,
            "const {name}_RANGES: &[(u32,u32,u32,u32)] = &{:?};",
            self.ranges
        )
        .unwrap();
    }
}

fn casing(output: &mut String) {
    assert_eq!(char::UNICODE_VERSION, (17, 0, 0));
    let mut upper = Case::default();
    let mut lower = Case::default();
    let mut contexts = Vec::new();
    for c in char::MIN..=char::MAX {
        breakpoint(&mut contexts, c, sigma_context(c));
        if c.is_ascii() {
            continue;
        }
        upper.add(c, c.to_uppercase());
        lower.add(c, c.to_lowercase());
    }
    upper.write(output, "UPPER");
    lower.write(output, "LOWER");
    writeln!(output, "const CONTEXTS: &[u32] = &{contexts:?};").unwrap();
}
