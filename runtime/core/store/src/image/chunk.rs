//! Fixed-width scalar cells and packed variable-width cells of one field.

use super::CHUNK_ROWS;
use commonfabric_core_oplib::value::same_json;
use serde_json::Value;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Scalar {
    #[default]
    Absent,
    Null,
    False,
    True,
    Signed,
    Unsigned,
    Float,
}

impl Scalar {
    fn encode(value: Option<&Value>) -> Option<(Self, u64)> {
        Some(match value {
            None => (Self::Absent, 0),
            Some(Value::Null) => (Self::Null, 0),
            Some(Value::Bool(false)) => (Self::False, 0),
            Some(Value::Bool(true)) => (Self::True, 0),
            Some(Value::Number(n)) if n.is_u64() => (Self::Unsigned, n.as_u64()?),
            Some(Value::Number(n)) if n.is_i64() => (Self::Signed, n.as_i64()? as u64),
            Some(Value::Number(n)) => (Self::Float, n.as_f64()?.to_bits()),
            Some(_) => return None,
        })
    }

    fn decode(self, bits: u64) -> Option<Value> {
        Some(match self {
            Self::Absent => return None,
            Self::Null => Value::Null,
            Self::False => false.into(),
            Self::True => true.into(),
            Self::Signed => (bits as i64).into(),
            Self::Unsigned => bits.into(),
            Self::Float => f64::from_bits(bits).into(),
        })
    }
}

/// End offsets let one buffer hold all UTF-8 bytes. Presence distinguishes an
/// empty string from a missing field even though neither contributes bytes.
#[derive(Clone)]
pub(super) struct Strings {
    ends: [usize; CHUNK_ROWS],
    present: [bool; CHUNK_ROWS],
    bytes: Vec<u8>,
}

impl Strings {
    fn new() -> Self {
        Self {
            ends: [0; CHUNK_ROWS],
            present: [false; CHUNK_ROWS],
            bytes: Vec::new(),
        }
    }

    fn range(&self, index: usize) -> std::ops::Range<usize> {
        index.checked_sub(1).map_or(0, |i| self.ends[i])..self.ends[index]
    }

    fn write(&mut self, index: usize, value: Option<&str>) {
        let range = self.range(index);
        let old = range.len();
        let bytes = value.unwrap_or_default().as_bytes();
        self.bytes.splice(range, bytes.iter().copied());
        for end in &mut self.ends[index..] {
            *end = *end - old + bytes.len();
        }
        self.present[index] = value.is_some();
    }

    fn read(&self, index: usize) -> Option<Value> {
        self.present[index].then(|| {
            std::str::from_utf8(&self.bytes[self.range(index)])
                .expect("stored UTF-8")
                .into()
        })
    }
}

#[derive(Clone)]
pub(super) enum Chunk {
    Fixed {
        tags: Box<[Scalar; CHUNK_ROWS]>,
        values: Box<[u64; CHUNK_ROWS]>,
    },
    Strings(Box<Strings>),
    Mixed(Box<[Option<std::sync::Arc<Value>>; CHUNK_ROWS]>),
}

impl Chunk {
    #[cfg(test)]
    pub(super) fn primitive_payload_bytes(&self) -> usize {
        size_of::<Self>()
            + match self {
                Self::Fixed { tags, values } => {
                    size_of_val(tags.as_ref()) + size_of_val(values.as_ref())
                }
                Self::Strings(strings) => size_of_val(strings.as_ref()) + strings.bytes.capacity(),
                Self::Mixed(_) => panic!("The accounting fixture uses primitive columns"),
            }
    }

    pub(super) fn new(value: Option<&Value>) -> Self {
        match value {
            Some(Value::String(_)) => Self::Strings(Box::new(Strings::new())),
            Some(Value::Object(_) | Value::Array(_)) => {
                Self::Mixed(Box::new(std::array::from_fn(|_| None)))
            }
            _ => Self::Fixed {
                tags: Box::new([Scalar::Absent; CHUNK_ROWS]),
                values: Box::new([0; CHUNK_ROWS]),
            },
        }
    }

    pub(super) fn read(&self, index: usize) -> Option<Value> {
        match self {
            Self::Fixed { tags, values } => tags[index].decode(values[index]),
            Self::Strings(chunk) => chunk.read(index),
            Self::Mixed(cells) => cells[index].as_deref().cloned(),
        }
    }

    pub(super) fn present(&self, index: usize) -> bool {
        match self {
            Self::Fixed { tags, .. } => tags[index] != Scalar::Absent,
            Self::Strings(strings) => strings.present[index],
            Self::Mixed(cells) => cells[index].is_some(),
        }
    }

    pub(super) fn matches(&self, index: usize, value: &Value) -> bool {
        match self {
            Self::Fixed { tags, values } => {
                Scalar::encode(Some(value)) == Some((tags[index], values[index]))
            }
            Self::Strings(strings) => {
                strings.present[index]
                    && value
                        .as_str()
                        .is_some_and(|text| strings.bytes[strings.range(index)] == *text.as_bytes())
            }
            Self::Mixed(cells) => cells[index]
                .as_deref()
                .is_some_and(|held| same_json(held, value)),
        }
    }

    pub(super) fn write(&mut self, index: usize, value: Option<&Value>) {
        match self {
            Self::Fixed { tags, values } => {
                if let Some((tag, bits)) = Scalar::encode(value) {
                    tags[index] = tag;
                    values[index] = bits;
                    return;
                }
            }
            Self::Strings(chunk) if value.is_none_or(Value::is_string) => {
                chunk.write(index, value.and_then(Value::as_str));
                return;
            }
            Self::Mixed(cells) => {
                cells[index] = value.cloned().map(std::sync::Arc::new);
                return;
            }
            Self::Strings(_) => {}
        }
        // Prototype schemas can mix scalar types and structured values in a field.
        // Promotion is per chunk, so other chunks keep their physical layout.
        let mut cells = std::array::from_fn(|i| self.read(i).map(std::sync::Arc::new));
        cells[index] = value.cloned().map(std::sync::Arc::new);
        *self = Self::Mixed(Box::new(cells));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fixed_and_mixed_cells_preserve_bounds_nulls_and_missing_values() {
        let values = [
            json!(null),
            json!(false),
            json!(true),
            json!(i64::MIN),
            json!(u64::MAX),
            json!(-0.0),
            json!(8.75),
        ];
        let mut chunk = Chunk::new(None);
        for (i, v) in values.iter().enumerate() {
            chunk.write(i + 1, Some(v));
        }
        assert!(matches!(&chunk, Chunk::Fixed { .. }));
        let held = chunk.clone();
        for v in [json!("🪴"), json!({"nested":[null, false]}), json!("")] {
            chunk.write(0, Some(&v));
            assert_eq!(chunk.read(0), Some(v));
            for (i, want) in values.iter().enumerate() {
                assert_eq!(chunk.read(i + 1).unwrap().to_string(), want.to_string());
            }
        }
        chunk.write(0, None);
        chunk.write(4, None);
        assert_eq!(chunk.read(0), None);
        assert_eq!(chunk.read(4), None);
        assert_eq!(chunk.read(5), Some(json!(u64::MAX)));
        assert_eq!(held.read(4), Some(json!(i64::MIN)));
        assert_eq!(held.read(0), None);
    }
    #[test]
    fn utf8_bytes_share_a_buffer_and_survive_edits_and_promotion() {
        let mut strings = Chunk::new(Some(&json!("")));
        strings.write(5, Some(&json!("")));
        strings.write(14, Some(&json!("café")));
        strings.write(7, Some(&json!("🪴")));
        strings.write(7, None);
        strings.write(2, Some(&json!("early")));
        assert!(matches!(&strings, Chunk::Strings(s) if s.bytes == "earlycafé".as_bytes()));
        let before = strings.clone();
        strings.write(4, Some(&json!(null)));
        assert_eq!(strings.read(4), Some(Value::Null));
        assert_eq!(strings.read(5), Some(json!("")));
        assert_eq!(strings.read(7), None);
        assert_eq!(strings.read(14), Some(json!("café")));
        assert_eq!(before.read(4), None);
    }
}
