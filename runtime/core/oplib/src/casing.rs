//! Default Unicode casing from the pinned tables that the build generates
//! from `casing.json`, and the sparse table format they share with the
//! browser's normalization tables.

pub(crate) struct Mapping {
    pub(crate) pages: &'static [(u16, u16)],
    pub(crate) bytes: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/casing.rs"));

impl Mapping {
    /// Looks up a scalar or a composition pair. The generated pages restart
    /// each output column at zero and use zigzag-encoded signed differences.
    pub(crate) fn get<'a>(
        &self,
        c: char,
        second: Option<char>,
        buffer: &'a mut [u32; 18],
    ) -> Option<&'a [u32]> {
        let page = (c as u32 >> 8) as u16;
        let index = self
            .pages
            .binary_search_by_key(&page, |entry| entry.0)
            .ok()?;
        let mut data =
            self.bytes[self.pages[index].1 as usize..self.pages[index + 1].1 as usize].iter();
        buffer.fill(0);
        let mut key = 0;
        let target = c as u8;
        let mut previous = (0, 0u32);
        while let Some(&header) = data.next() {
            let (gap, len) = match header >> 5 {
                7 => {
                    let extra = *data.next()?;
                    ((header & 31) | (extra & 0xe0), extra & 31)
                }
                n => (header & 31, n + 1),
            };
            // Repeated one-scalar rows have the same key stride and
            // output delta. Skip the run in one step for distant keys.
            if len == 0 {
                let (step, delta) = previous;
                let distance = target - key;
                if distance <= step * gap {
                    if !distance.is_multiple_of(step) {
                        break;
                    }
                    buffer[0] =
                        buffer[0].wrapping_add(delta.wrapping_mul(u32::from(distance / step)));
                    return Some(&buffer[..1]);
                }
                key += step * gap;
                buffer[0] = buffer[0].wrapping_add(delta.wrapping_mul(u32::from(gap)));
                continue;
            }
            key += gap;
            if key > target {
                break;
            }
            let row = &mut buffer[..len as usize];
            for scalar in row.iter_mut() {
                let mut delta = 0u32;
                let mut shift = 0;
                loop {
                    let byte = *data.next()?;
                    delta |= u32::from(byte & 127) << shift;
                    if byte < 128 {
                        break;
                    }
                    shift += 7;
                }
                let delta = (delta >> 1) ^ (delta & 1).wrapping_neg();
                previous = (gap, delta);
                *scalar = scalar.wrapping_add(delta);
            }
            if key == target && second.is_none_or(|b| row[0] == b as u32) {
                return Some(&buffer[..len as usize]);
            }
        }
        None
    }
}

pub(crate) fn scalar(point: &u32) -> char {
    char::from_u32(*point).unwrap()
}

pub(crate) struct Runs {
    pub(crate) pages: &'static [(u16, u16)],
    pub(crate) values: &'static [u16],
}

/// The first run starts at zero. Before the first transition of a page,
/// the last value of the preceding populated page still applies.
pub(crate) fn property(runs: &Runs, c: char) -> u8 {
    let page = (c as u32 >> 8) as u16;
    let next = runs.pages.partition_point(|&(key, _)| key <= page);
    let (key, start) = runs.pages[next - 1];
    let end = runs.pages[next].1 as usize;
    let mut index = end;
    if key == page {
        let start = start as usize;
        index =
            start + runs.values[start..end].partition_point(|&entry| (entry >> 8) as u8 <= c as u8);
    }
    runs.values[index - 1] as u8
}

/// Returns whether the nearest non-ignorable scalar is cased.
fn cased(mut chars: impl Iterator<Item = char>) -> bool {
    chars
        .find_map(|c| match property(&CONTEXTS, c) {
            2 => None,
            context => Some(context == 1),
        })
        .unwrap_or(false)
}

/// Appends default Unicode casing within one valid UTF-8 segment.
pub(crate) fn case(segment: &str, upper: bool, bytes: &mut Vec<u8>) {
    let table = if upper { &UPPER } else { &LOWER };
    let mut buffer = [0; 18];
    let mut chars = segment.char_indices();
    while let Some((offset, c)) = chars.next() {
        if c.is_ascii() {
            bytes.push(if upper {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            } as u8);
        } else if !upper
            && c == 'Σ'
            && cased(
                segment
                    .get(..offset)
                    .expect("scalar boundary")
                    .chars()
                    .rev(),
            )
            && !cased(chars.as_str().chars())
        {
            bytes.extend_from_slice("ς".as_bytes());
        } else if let Some(replacement) = table.get(c, None, &mut buffer) {
            for part in replacement {
                bytes.extend_from_slice(scalar(part).encode_utf8(&mut [0; 4]).as_bytes());
            }
        } else {
            bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }
}

/// The default Unicode uppercase of `text`.
pub fn uppercase(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    case(text, true, &mut bytes);
    String::from_utf8(bytes).expect("casing keeps UTF-8 valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cased_as(text: &str, upper: bool) -> String {
        let mut bytes = Vec::new();
        case(text, upper, &mut bytes);
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn every_scalar_maps_as_the_pinned_data_says() {
        let data: serde_json::Value = serde_json::from_str(include_str!("../casing.json")).unwrap();
        let contexts = data["contexts"].as_array().unwrap();
        for c in char::MIN..=char::MAX {
            let point = (c as u32).to_string();
            for (name, upper) in [("upper", true), ("lower", false)] {
                let expected = data[name][&point].as_str().map(str::to_owned);
                assert_eq!(
                    cased_as(&c.to_string(), upper),
                    expected.unwrap_or(c.into())
                );
            }
            let run = contexts.partition_point(|run| run[0].as_u64().unwrap() <= c as u64) - 1;
            assert_eq!(
                u64::from(property(&CONTEXTS, c)),
                contexts[run][1].as_u64().unwrap()
            );
        }
    }

    #[test]
    fn final_sigma_follows_cased_and_ignorable_context() {
        let text = "AΣ\u{345}A A\u{345}Σ Σ\u{345}Σ AΣ\u{200d}A";
        assert_eq!(cased_as(text, true), "AΣΙA AΙΣ ΣΙΣ AΣ\u{200d}A");
        assert_eq!(
            cased_as(text, false),
            "aσ\u{345}a a\u{345}ς σ\u{345}ς aσ\u{200d}a"
        );
        let text = "ΑΣ\u{301}Β Α\u{301}Σ\u{301} ΣΣΣ ᾈΣ İßﬃ";
        assert_eq!(
            cased_as(text, true),
            "ΑΣ\u{301}Β Α\u{301}Σ\u{301} ΣΣΣ ἈΙΣ İSSFFI"
        );
        assert_eq!(
            cased_as(text, false),
            "ασ\u{301}β α\u{301}ς\u{301} σσς ᾀς i\u{307}ßﬃ"
        );
    }

    #[test]
    fn casing_has_the_unicode_18_changes() {
        // Unicode 18 gives U+0277 the uppercase form U+A7DD and makes U+1ADE
        // case-ignorable.
        assert_eq!(uppercase("ɷ"), "\u{a7dd}");
        assert_eq!(cased_as("A\u{1ade}Σ", false), "a\u{1ade}ς");
    }
}
