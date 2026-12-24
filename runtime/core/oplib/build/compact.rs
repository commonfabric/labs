//! Generates sparse Unicode mappings from the pinned tables: casing for
//! every build, and normalization for the browser's.

use std::{env, fmt::Write, fs, path::PathBuf};

use serde_json::Value;

/// Each page restarts the delta stream. Adjacent scalars often have
/// identical marks and consecutive base letters in their decompositions.
#[derive(Default)]
struct Mapping {
    pages: Vec<(u16, u16)>,
    bytes: Vec<u8>,
    previous: [i32; 18],
    key: u8,
    single: Option<(u8, i32)>,
    repeats: u8,
}

impl Mapping {
    /// A zero-length row repeats the preceding single-scalar delta.
    /// Its gap holds the repeat count, bounded by the page width.
    fn flush(&mut self) {
        if self.repeats != 0 {
            self.bytes
                .extend([0xe0 | (self.repeats & 31), self.repeats & 0xe0]);
            self.repeats = 0;
        }
    }

    fn add(&mut self, c: char, replacement: impl Iterator<Item = char> + Clone) {
        let page = (c as u32 >> 8) as u16;
        if self.pages.last().is_none_or(|entry| entry.0 != page) {
            self.flush();
            self.single = None;
            self.pages
                .push((page, self.bytes.len().try_into().unwrap()));
            self.previous.fill(0);
            self.key = 0;
        }
        let key = c as u8;
        let gap = key - self.key;
        // Short rows fit in one byte. A second byte extends both the
        // length and the key gap for sparse pages and long expansions.
        let len = replacement.clone().count();
        assert!((1..=self.previous.len()).contains(&len));
        self.key = key;
        if len == 1 && gap != 0 {
            let scalar = replacement.clone().next().unwrap() as i32;
            let delta = scalar - self.previous[0];
            if self.single.replace((gap, delta)) == Some((gap, delta)) {
                self.repeats += 1;
                self.previous[0] = scalar;
                return;
            }
        } else {
            self.single = None;
        }
        self.flush();
        if gap < 32 && len <= 7 {
            self.bytes.push(gap | ((len as u8 - 1) << 5));
        } else {
            self.bytes.push(0xe0 | (gap & 31));
            self.bytes.push((gap & 0xe0) | len as u8);
        }
        for (i, scalar) in replacement.enumerate() {
            let delta = scalar as i32 - self.previous[i];
            self.previous[i] = scalar as i32;
            let mut value = ((delta << 1) ^ (delta >> 31)) as u32;
            while value >= 128 {
                self.bytes.push(value as u8 | 128);
                value >>= 7;
            }
            self.bytes.push(value as u8);
        }
    }

    fn write(mut self, out: &mut String, name: &str) {
        self.flush();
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
#[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
pub(super) fn generate() {
    use unicode_normalization::char::{
        canonical_combining_class, compose, decompose_canonical, decompose_compatible,
    };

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
            canonical.add(c, nfd.chars());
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
                compositions.push((starter, last, c));
            }
        }
        if nfkd != nfd {
            compatibility.add(c, nfkd.chars());
        }
    }
    let mut output = String::new();
    compositions.sort_unstable();
    let mut pairs = Mapping::default();
    for (starter, last, composed) in compositions {
        pairs.add(starter, [last, composed].into_iter());
    }
    pairs.write(&mut output, "COMPOSITIONS");
    canonical.write(&mut output, "CANONICAL");
    compatibility.write(&mut output, "COMPATIBILITY");
    property(&mut output, "CLASSES", classes);
    write(&output, "compact.rs");
}

fn write(output: &str, name: &str) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(name);
    fs::write(out, output).unwrap();
}

/// Stores the first scalar of each constant run with its property byte.
#[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
fn breakpoint(runs: &mut Vec<u32>, c: char, value: u8) {
    if runs.last().is_none_or(|&last| last as u8 != value) {
        runs.push((c as u32) << 8 | u32::from(value));
    }
}

/// Indexes only pages containing a transition. The low byte of the
/// scalar and its property fit together in one word.
fn property(output: &mut String, name: &str, runs: Vec<u32>) {
    let mut pages = Vec::new();
    let mut values = Vec::new();
    for run in runs {
        let page = (run >> 16) as u16;
        if pages.last().is_none_or(|&(key, _)| key != page) {
            pages.push((page, u16::try_from(values.len()).unwrap()));
        }
        values.push(run as u16);
    }
    pages.push((u16::MAX, values.len().try_into().unwrap()));
    writeln!(
        output,
        "const {name}: Runs = Runs {{ pages: &{pages:?}, values: &{values:?} }};"
    )
    .unwrap();
}

/// Encodes the default case mappings and the final sigma contexts of
/// `casing.json`. ASCII scalars are cased inline by the runtime.
pub(super) fn casing(data: &Value) {
    let mut output = String::new();
    for (name, table) in [("upper", "UPPER"), ("lower", "LOWER")] {
        let mut mapping = Mapping::default();
        let mut entries: Vec<(char, &str)> = data[name]
            .as_object()
            .unwrap()
            .iter()
            .map(|(point, text)| {
                (
                    char::from_u32(point.parse().unwrap()).unwrap(),
                    text.as_str().unwrap(),
                )
            })
            .filter(|(c, _)| !c.is_ascii())
            .collect();
        entries.sort_unstable();
        for (c, text) in entries {
            // The runtime bounds the output of a case conversion by this.
            assert!(
                text.chars().count() <= 3,
                "U+{:04X} expands past three scalars",
                c as u32
            );
            mapping.add(c, text.chars());
        }
        mapping.write(&mut output, table);
    }
    let runs = data["contexts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| {
            let point = u32::try_from(run[0].as_u64().unwrap()).unwrap();
            let value = u32::try_from(run[1].as_u64().unwrap()).unwrap();
            point << 8 | value
        })
        .collect();
    property(&mut output, "CONTEXTS", runs);
    write(&output, "casing.rs");
}
