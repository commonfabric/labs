//! The field encoding of the browser protocol: a message is a kind byte and
//! fields, each a tag byte, a little-endian `u32` length and that many bytes
//! (agent browsing, "The browser protocol"). It holds no count and no
//! version: a reader skips a tag it does not know.

/// The largest message a channel carries, the row protocol's largest frame
/// less room for the relay's own fields.
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;

/// A message or a record that does not have the encoding its kind requires.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Malformed;

/// Fields being written, in the order they are added.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Fields(Vec<u8>);

impl Fields {
    /// Constructs an instance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a field of raw bytes.
    pub fn bytes(&mut self, tag: u8, value: &[u8]) -> &mut Self {
        let length = u32::try_from(value.len()).expect("a field fits in a message");
        self.0.push(tag);
        self.0.extend(length.to_le_bytes());
        self.0.extend(value);
        self
    }

    /// Adds a field of UTF-8 text, or of a word.
    pub fn text(&mut self, tag: u8, value: &str) -> &mut Self {
        self.bytes(tag, value.as_bytes())
    }

    /// Adds a 4-byte number.
    pub fn u32(&mut self, tag: u8, value: u32) -> &mut Self {
        self.bytes(tag, &value.to_le_bytes())
    }

    /// Adds an 8-byte number.
    pub fn u64(&mut self, tag: u8, value: u64) -> &mut Self {
        self.bytes(tag, &value.to_le_bytes())
    }

    /// Adds an empty field where `value` is true, and nothing otherwise.
    pub fn flag(&mut self, tag: u8, value: bool) -> &mut Self {
        if value {
            self.bytes(tag, &[]);
        }
        self
    }

    /// Adds a field whose bytes are `record`'s fields.
    pub fn record(&mut self, tag: u8, record: &Fields) -> &mut Self {
        self.bytes(tag, &record.0)
    }

    /// Returns the fields' bytes.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// Returns a message of `kind` holding these fields.
    pub fn message(self, kind: u8) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(1 + self.0.len());
        bytes.push(kind);
        bytes.extend(self.0);
        bytes
    }
}

/// The fields of a message or a record, as read.
#[derive(Clone, Debug)]
pub struct Read<'a>(Vec<(u8, &'a [u8])>);

impl<'a> Read<'a> {
    /// Reads every field of `bytes`, which must end at a field's end.
    pub fn fields(mut bytes: &'a [u8]) -> Result<Self, Malformed> {
        if bytes.len() > MAX_MESSAGE {
            return Err(Malformed);
        }
        let mut fields = Vec::new();
        while let [tag, rest @ ..] = bytes {
            let (length, rest) = rest.split_first_chunk::<4>().ok_or(Malformed)?;
            let length = u32::from_le_bytes(*length) as usize;
            let (value, rest) = rest.split_at_checked(length).ok_or(Malformed)?;
            fields.push((*tag, value));
            bytes = rest;
        }
        Ok(Self(fields))
    }

    /// Reads a message's kind and its fields.
    pub fn message(bytes: &'a [u8]) -> Result<(u8, Self), Malformed> {
        let (kind, rest) = bytes.split_first().ok_or(Malformed)?;
        Ok((*kind, Self::fields(rest)?))
    }

    /// Returns the field of `tag`, which may appear at most once.
    pub fn one(&self, tag: u8) -> Result<Option<&'a [u8]>, Malformed> {
        let mut found = self.0.iter().filter(|(t, _)| *t == tag).map(|(_, v)| *v);
        let first = found.next();
        match found.next() {
            Some(_) => Err(Malformed),
            None => Ok(first),
        }
    }

    /// Returns every field of `tag`, in order.
    pub fn many(&self, tag: u8) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.0
            .iter()
            .filter(move |(t, _)| *t == tag)
            .map(|(_, v)| *v)
    }

    /// Like [`Read::one`], except that the field is required.
    pub fn required(&self, tag: u8) -> Result<&'a [u8], Malformed> {
        self.one(tag)?.ok_or(Malformed)
    }

    /// Returns the text of `tag`, which must be UTF-8.
    pub fn text(&self, tag: u8) -> Result<Option<&'a str>, Malformed> {
        self.one(tag)?.map(utf8).transpose()
    }

    /// Returns every text of `tag`, in order.
    pub fn texts(&self, tag: u8) -> Result<Vec<&'a str>, Malformed> {
        self.many(tag).map(utf8).collect()
    }

    /// Returns the 4-byte number of `tag`.
    pub fn u32(&self, tag: u8) -> Result<Option<u32>, Malformed> {
        self.one(tag)?
            .map(|v| v.try_into().map(u32::from_le_bytes).map_err(|_| Malformed))
            .transpose()
    }

    /// Returns the 8-byte number of `tag`.
    pub fn u64(&self, tag: u8) -> Result<Option<u64>, Malformed> {
        self.one(tag)?
            .map(|v| v.try_into().map(u64::from_le_bytes).map_err(|_| Malformed))
            .transpose()
    }

    /// Returns whether the flag of `tag` is present. A flag holds no bytes.
    pub fn flag(&self, tag: u8) -> Result<bool, Malformed> {
        match self.one(tag)? {
            None => Ok(false),
            Some([]) => Ok(true),
            Some(_) => Err(Malformed),
        }
    }

    /// Returns the record of `tag`.
    pub fn record(&self, tag: u8) -> Result<Option<Read<'a>>, Malformed> {
        self.one(tag)?.map(Read::fields).transpose()
    }

    /// Returns every record of `tag`, in order.
    pub fn records(&self, tag: u8) -> Result<Vec<Read<'a>>, Malformed> {
        self.many(tag).map(Read::fields).collect()
    }

    /// Returns whether the fields hold any tag that is not in `known`.
    pub fn knows_only(&self, known: &[u8]) -> bool {
        self.0.iter().all(|(tag, _)| known.contains(tag))
    }
}

fn utf8(bytes: &[u8]) -> Result<&str, Malformed> {
    std::str::from_utf8(bytes).map_err(|_| Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_each_field_as_a_tag_a_length_and_its_bytes() {
        let mut fields = Fields::new();
        fields.text(2, "ab").u32(3, 7).flag(4, true).flag(5, false);
        assert_eq!(
            fields.message(9),
            [
                9, 2, 2, 0, 0, 0, b'a', b'b', 3, 4, 0, 0, 0, 7, 0, 0, 0, 4, 0, 0, 0, 0
            ]
        );
    }

    #[test]
    fn reads_back_what_it_writes_and_skips_unknown_tags() {
        let mut inner = Fields::new();
        inner.u64(1, 5);
        let mut fields = Fields::new();
        fields
            .text(1, "a")
            .text(1, "b")
            .record(2, &inner)
            .bytes(200, b"later")
            .flag(3, true);
        let bytes = fields.message(4);
        let (kind, read) = Read::message(&bytes).unwrap();
        assert_eq!(kind, 4);
        assert_eq!(read.texts(1).unwrap(), ["a", "b"]);
        assert_eq!(read.record(2).unwrap().unwrap().u64(1).unwrap(), Some(5));
        assert!(read.flag(3).unwrap());
        assert!(!read.flag(5).unwrap());
        assert!(!read.knows_only(&[1, 2, 3]));
        assert_eq!(read.one(1), Err(Malformed));
    }

    #[test]
    fn refuses_a_cut_field_a_wide_number_and_a_flag_with_bytes() {
        assert!(Read::fields(&[1, 5, 0, 0, 0, b'a']).is_err());
        assert!(Read::fields(&[1, 0, 0]).is_err());
        let mut fields = Fields::new();
        fields.bytes(1, &[0; 5]).bytes(2, &[1]);
        let bytes = fields.into_bytes();
        let read = Read::fields(&bytes).unwrap();
        assert_eq!(read.u32(1), Err(Malformed));
        assert_eq!(read.flag(2), Err(Malformed));
        assert_eq!(Read::message(&[]).map(|(kind, _)| kind), Err(Malformed));
    }
}
