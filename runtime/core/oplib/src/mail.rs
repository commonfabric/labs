//! Reads one mail message, however malformed, in time linear in its length.
//!
//! Senders choose every byte. So each function here looks at a byte a fixed
//! number of times: a search that finds nothing is not repeated, and one that
//! finds something continues after it. The tests compare the results with those
//! of `mailparse`, which takes time or memory quadratic in the length of a line
//! for header parameters, addresses and encoded words.
//!
//! Headers stay bytes until a text is taken from them. One byte then gives at
//! most one UTF-16 code unit, so no text is longer than its header.

use std::borrow::Cow;

use encoding_rs::{Encoding, ISO_2022_JP, WINDOWS_1252};

use crate::{
    Fuel,
    collections::{Data, Error, MAX_ELEMENTS as ITEMS},
    text::MAX_STRING_UNITS,
    value::ScalarValue,
};

type Result<T> = std::result::Result<T, Error>;

/// The multiparts inside one another that are followed. Each is read once more
/// for every multipart around it.
const DEPTH: usize = 8;
/// The bytes of one pass over the message, or of the result, that a unit of
/// fuel pays for.
const BYTES_PER_UNIT: usize = 4;
/// The most problems that are listed.
const PROBLEMS: usize = 32;
const LONG_HEADER: &str =
    "A header is longer than 1,048,576 bytes, so the rest of it was left out.";
const LONG_TEXT: &str = "The text or the HTML is longer than 1,048,576 characters and was cut.";
const NO_PARTS: &str = "The parts of the message could not be told apart, so they were read as one \
                        text.";
const DAMAGED_HEADER: &str = "Some characters of a header could not be read.";
const DAMAGED_PARAMETER: &str = "A parameter of a header, such as a file name, is damaged.";

#[derive(Default)]
struct Mail {
    headers: Vec<(String, String)>,
    from: Vec<Address>,
    reply_to: Vec<Address>,
    to: Vec<Address>,
    cc: Vec<Address>,
    bcc: Vec<Address>,
    subject: Option<String>,
    /// Milliseconds since 1970.
    date: Option<i64>,
    message_id: Option<String>,
    in_reply_to: Vec<String>,
    references: Vec<String>,
    text: Option<String>,
    html: Option<String>,
    attachments: Vec<Attachment>,
    problems: Problems,
}

struct Address {
    name: Option<String>,
    address: String,
}

struct Attachment {
    name: Option<String>,
    content_type: String,
    content_id: Option<String>,
    bytes: Vec<u8>,
}

/// What could not be read, in sentences for a person.
#[derive(Default)]
struct Problems(Vec<String>);

impl Problems {
    fn add(&mut self, text: impl Into<String>) {
        let text = text.into();
        if self.0.len() < PROBLEMS && !self.0.contains(&text) {
            self.0.push(text);
        }
    }
}

struct Header<'a> {
    name: Cow<'a, str>,
    /// The value without its line breaks, and not decoded.
    value: Vec<u8>,
}

/// Where a part stands in the message.
#[derive(Clone, Copy)]
struct Place<'a> {
    /// The multiparts around it.
    depth: usize,
    /// The type of a part that names none.
    default: &'a str,
    /// Whether a multipart around it is an attachment.
    attached: bool,
}

/// Reads a message and gives the record that `parseMail` returns.
pub(crate) fn parse(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [Data::Bytes(raw)] = args.as_slice() else {
        return Err(Error::InvalidOperands);
    };
    let mut reader = Reader {
        mail: Mail::default(),
        parts: 0,
        fuel,
    };
    // The first line of a message in an mbox file is not a header.
    let raw = match raw.strip_prefix(b"From ") {
        Some(_) => &raw[line_end(raw)..],
        None => raw,
    };
    let (headers, body) = reader.headers(raw)?;
    reader.envelope(&headers);
    let place = Place {
        depth: 0,
        default: "text/plain",
        attached: false,
    };
    reader.part(&headers, body, place)?;
    let mail = reader.mail.into_data();
    mail.measure(0, &mut |bytes| {
        Ok(fuel.charge(bytes.div_ceil(BYTES_PER_UNIT as u64))?)
    })?;
    Ok(mail)
}

impl Mail {
    /// The fields have the order of their names, which the plan numbers.
    fn into_data(mut self) -> Data {
        let mut body = |text: Option<String>| {
            text.map(|text| {
                let mut units: Vec<_> = text.encode_utf16().take(MAX_STRING_UNITS + 1).collect();
                if units.len() > MAX_STRING_UNITS {
                    units.truncate(MAX_STRING_UNITS);
                    // Half of a pair is not a character.
                    units.pop_if(|unit| matches!(unit, 0xd800..0xdc00));
                    self.problems.add(LONG_TEXT);
                }
                Data::Scalar(ScalarValue::String(units))
            })
        };
        let (html, text) = (body(self.html), body(self.text));
        let addresses = |list: Vec<Address>| {
            let list = list.into_iter().map(|one| {
                record([
                    Some(string(&one.address)),
                    one.name.map(|name| string(&name)),
                ])
            });
            Some(Data::Array(list.collect()))
        };
        let attachments = self.attachments.into_iter().map(|one| {
            record([
                Some(Data::Bytes(one.bytes)),
                one.content_id.map(|id| string(&id)),
                one.name.map(|name| string(&name)),
                Some(string(&one.content_type)),
            ])
        });
        let headers = self.headers.iter();
        let headers = headers.map(|(name, value)| record([name, value].map(|x| Some(string(x)))));
        record([
            Some(Data::Array(attachments.collect())),
            addresses(self.bcc),
            addresses(self.cc),
            self.date.map(|date| Data::number(date as f64)),
            addresses(self.from),
            Some(Data::Array(headers.collect())),
            html,
            Some(strings(&self.in_reply_to)),
            self.message_id.map(|id| string(&id)),
            Some(strings(&self.problems.0)),
            Some(strings(&self.references)),
            addresses(self.reply_to),
            self.subject.map(|subject| string(&subject)),
            text,
            addresses(self.to),
        ])
    }
}

struct Reader<'f> {
    mail: Mail,
    parts: usize,
    fuel: &'f mut Fuel,
}

impl Reader<'_> {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        Ok(self.fuel.charge((bytes / BYTES_PER_UNIT + 1) as u64)?)
    }

    fn problem(&mut self, text: impl Into<String>) {
        self.mail.problems.add(text);
    }

    /// The headers at the start of `raw`, and what follows the empty line.
    fn headers<'a>(&mut self, raw: &'a [u8]) -> Result<(Vec<Header<'a>>, &'a [u8])> {
        let mut headers: Vec<Header> = Vec::new();
        // Whether a line that continues a header belongs to the last one kept.
        let mut open = true;
        let mut rest = raw;
        while !rest.is_empty() {
            let end = line_end(rest);
            let line = trim_break(&rest[..end]);
            self.charge(end)?;
            rest = &rest[end..];
            if line.is_empty() {
                break;
            }
            if matches!(line[0], b' ' | b'\t') {
                match headers.last_mut() {
                    _ if !open => {}
                    Some(header) if header.value.len() + line.len() <= MAX_STRING_UNITS => {
                        header.value.extend(line);
                    }
                    Some(_) => {
                        open = false;
                        self.problem(LONG_HEADER);
                    }
                    None => self.problem("The first line continues a header that is missing."),
                }
                continue;
            }
            open = false;
            match header_line(line) {
                None => self.problem("A line among the headers is not a header."),
                Some(_) if headers.len() == ITEMS => {
                    self.problem(format!("Only the first {ITEMS} headers were read."));
                }
                Some(_) if line.len() > MAX_STRING_UNITS => self.problem(LONG_HEADER),
                Some((name, value)) => {
                    open = true;
                    headers.push(Header {
                        name: String::from_utf8_lossy(name),
                        value: value.to_vec(),
                    });
                }
            }
        }
        Ok((headers, rest))
    }

    /// Reads the headers of the message itself.
    fn envelope(&mut self, headers: &[Header]) {
        let mail = &mut self.mail;
        for header in headers {
            let decoded = decode_words(header.value.trim_ascii(), &mut mail.problems);
            let is = |name: &str| header.name.eq_ignore_ascii_case(name);
            if is("subject") && mail.subject.is_none() {
                mail.subject = Some(decoded.clone());
            } else if is("date") && mail.date.is_none() {
                mail.date = date(&plain(&header.value));
                if mail.date.is_none() {
                    mail.problems.add("The date could not be read.");
                }
            } else if is("message-id") && mail.message_id.is_none() {
                mail.message_id = identifier(&header.value, &mut mail.problems);
            } else if let Some(list) = match () {
                () if is("in-reply-to") => Some(&mut mail.in_reply_to),
                () if is("references") => Some(&mut mail.references),
                () => None,
            } {
                identifiers(&header.value, list, &mut mail.problems);
            } else if let Some(list) = match () {
                () if is("from") => Some(&mut mail.from),
                () if is("reply-to") => Some(&mut mail.reply_to),
                () if is("to") => Some(&mut mail.to),
                () if is("cc") => Some(&mut mail.cc),
                () if is("bcc") => Some(&mut mail.bcc),
                () => None,
            } {
                let complete = addresses(&header.value, list, &mut mail.problems);
                if !complete {
                    let name = &header.name;
                    let problem = format!("Not every address in {name} could be read.");
                    mail.problems.add(problem);
                }
            }
            mail.headers.push((header.name.to_string(), decoded));
        }
    }

    fn part(&mut self, headers: &[Header], body: &[u8], place: Place) -> Result<()> {
        let value = |name: &str| {
            let header = headers
                .iter()
                .find(|header| header.name.eq_ignore_ascii_case(name));
            header.map(|header| header.value.trim_ascii())
        };
        let content = Content::read(value("content-type").unwrap_or(place.default.as_bytes()));
        let mut kind = shown(plain(content.value).to_ascii_lowercase());
        if !kind
            .split_once('/')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        {
            self.problem("A part does not say what it contains, so it was read as text.");
            kind = "text/plain".into();
        }
        let disposition = Content::read(value("content-disposition").unwrap_or(b""));
        let mut attached = place.attached || disposition.value.eq_ignore_ascii_case(b"attachment");
        if let Some(subtype) = kind.strip_prefix("multipart/") {
            match self.parameter(&content, "boundary") {
                Some(_) if place.depth == DEPTH => {
                    self.problem(format!(
                        "Parts nested deeper than {DEPTH} levels were left out."
                    ));
                    return Ok(());
                }
                Some(boundary) => {
                    let place = Place {
                        depth: place.depth + 1,
                        default: match subtype {
                            "digest" => "message/rfc822",
                            _ => "text/plain",
                        },
                        attached,
                    };
                    return self.multipart(body, boundary.as_bytes(), place);
                }
                None => self.problem(NO_PARTS),
            }
        }
        let name = self.parameter(&disposition, "filename");
        let name = name.or_else(|| self.parameter(&content, "name"));
        // Some senders write encoded words here, which no standard allows.
        let name = name.map(|name| decode_words(name.as_bytes(), &mut self.mail.problems));
        attached |= name.is_some();
        self.charge(body.len())?;
        let encoding = Content::read(value("content-transfer-encoding").unwrap_or(b"")).value;
        let bytes = match encoding.to_ascii_lowercase().as_slice() {
            encoding @ (b"base64" | b"quoted-printable") => {
                let (bytes, complete) = match encoding {
                    b"base64" => decode_base64(body),
                    _ => decode_quoted(body),
                };
                if !complete {
                    self.problem("The encoded content of a part is damaged.");
                }
                Cow::Owned(bytes)
            }
            b"" | b"7bit" | b"8bit" | b"binary" => Cow::Borrowed(body),
            _ => {
                self.problem("A part has an unknown transfer encoding and was not decoded.");
                Cow::Borrowed(body)
            }
        };
        let texts = match kind.as_str() {
            "text/html" if !attached => &mut self.mail.html,
            kind if !attached && (kind == "text/plain" || kind.starts_with("multipart/")) => {
                &mut self.mail.text
            }
            _ => {
                let problems = &mut self.mail.problems;
                let content_id = value("content-id").and_then(|value| identifier(value, problems));
                self.mail.attachments.push(Attachment {
                    name,
                    content_type: kind,
                    content_id,
                    bytes: bytes.into_owned(),
                });
                return Ok(());
            }
        };
        let (text, problem) = decode_body(&bytes, content.get("charset").0.as_deref());
        let text = text.replace("\r\n", "\n");
        match texts {
            Some(before) => {
                before.push('\n');
                before.push_str(&text);
            }
            None => *texts = Some(text),
        }
        if let Some(problem) = problem {
            self.problem(problem);
        }
        Ok(())
    }

    /// The text of a parameter. An empty one counts as absent.
    fn parameter(&mut self, content: &Content, name: &str) -> Option<String> {
        let (text, complete) = content.get(name);
        if !complete {
            self.problem(DAMAGED_PARAMETER);
        }
        text.filter(|text| !text.is_empty())
    }

    /// Reads the parts of a multipart. `place` is that of each part.
    fn multipart(&mut self, body: &[u8], boundary: &[u8], place: Place) -> Result<()> {
        self.charge(body.len())?;
        let mut start = None;
        let mut at = 0;
        let mut closed = false;
        while at < body.len() && !closed {
            let end = at + line_end(&body[at..]);
            let line = trim_break(&body[at..end]);
            let after = line
                .strip_prefix(b"--")
                .and_then(|line| line.strip_prefix(boundary));
            let after = after.map(<[u8]>::trim_ascii_end);
            if matches!(after, Some(b"" | b"--")) {
                if let Some(start) = start {
                    // The line break before a boundary belongs to it.
                    self.child(trim_break(&body[start..at.max(start)]), place)?;
                }
                start = Some(end);
                closed = after == Some(b"--");
            }
            at = end;
        }
        match start {
            Some(_) if closed => {}
            Some(start) => {
                self.problem("The message ends before its last part does.");
                self.child(&body[start..], place)?;
            }
            None => {
                self.problem(NO_PARTS);
                let default = "text/plain";
                self.part(&[], body, Place { default, ..place })?;
            }
        }
        Ok(())
    }

    fn child(&mut self, raw: &[u8], place: Place) -> Result<()> {
        if self.parts == ITEMS {
            self.problem(format!("Only the first {ITEMS} parts were read."));
            return Ok(());
        }
        self.parts += 1;
        // A part can have no headers, and some senders leave out the empty line
        // that has to stand in their place.
        let first = trim_break(&raw[..line_end(raw)]);
        let (headers, body) = if first.is_empty() || header_line(first).is_some() {
            self.headers(raw)?
        } else {
            self.problem("A part has no empty line before its text.");
            (Vec::new(), raw)
        };
        self.part(&headers, body, place)
    }
}

fn string(text: &str) -> Data {
    Data::Scalar(ScalarValue::String(text.encode_utf16().collect()))
}

fn strings(list: &[String]) -> Data {
    Data::Array(list.iter().map(|text| string(text)).collect())
}

/// A record whose fields are numbered in order. An absent field is left out.
fn record<const N: usize>(fields: [Option<Data>; N]) -> Data {
    let fields = fields.into_iter().enumerate();
    let fields = fields.filter_map(|(id, value)| {
        value.map(|value| (id.to_string().encode_utf16().collect(), value))
    });
    Data::Record(fields.collect())
}

/// The length of the first line with its line break.
fn line_end(raw: &[u8]) -> usize {
    find(raw, |byte| byte == b'\n').map_or(raw.len(), |at| at + 1)
}

fn find(text: &[u8], wanted: impl Fn(u8) -> bool) -> Option<usize> {
    text.iter().position(|&byte| wanted(byte))
}

/// What stands before and after the first `mark`.
fn split_once(text: &[u8], mark: u8) -> Option<(&[u8], &[u8])> {
    let at = find(text, |byte| byte == mark)?;
    Some((&text[..at], &text[at + 1..]))
}

/// The name of a header and what follows its colon.
fn header_line(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let (name, value) = split_once(line, b':')?;
    let name = name.trim_ascii_end();
    let valid = !name.is_empty() && name.iter().all(u8::is_ascii_graphic);
    valid.then_some((name, value))
}

fn trim_break(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Bytes with no declared character set: UTF-8, and otherwise Windows-1252.
fn plain(bytes: &[u8]) -> Cow<'_, str> {
    match str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => WINDOWS_1252.decode_without_bom_handling(bytes).0,
    }
}

/// The text of a header as one line. An encoded word can hold a line break,
/// with which a name could imitate a second line.
fn shown(text: String) -> String {
    if text.contains(char::is_control) {
        text.replace(char::is_control, " ")
    } else {
        text
    }
}

/// The text of a body, and what was wrong with it.
fn decode_body<'a>(bytes: &'a [u8], charset: Option<&str>) -> (Cow<'a, str>, Option<&'static str>) {
    let label = charset.and_then(|charset| charset.split_whitespace().next());
    // Text in UTF-8 often says that it is ASCII.
    let encoding = match label.filter(|label| !label.eq_ignore_ascii_case("us-ascii")) {
        None => Encoding::for_bom(bytes).map(|(encoding, _)| encoding),
        Some(label) => match Encoding::for_label_no_replacement(label.as_bytes()) {
            None => return (plain(bytes), Some("A part has an unknown character set.")),
            known => known,
        },
    };
    let Some(encoding) = encoding else {
        return (plain(bytes), None);
    };
    let (text, _, damaged) = encoding.decode(bytes);
    let problem = "Some characters of a part are not in its character set.";
    (text, damaged.then_some(problem))
}

/// A header such as `Content-Type` with its parameters (RFC 2045).
struct Content<'a> {
    value: &'a [u8],
    parameters: Vec<(&'a [u8], Cow<'a, [u8]>)>,
}

impl<'a> Content<'a> {
    fn read(header: &'a [u8]) -> Self {
        let separates = |byte: u8| byte == b';' || byte.is_ascii_whitespace();
        let end = find(header, |byte| separates(byte) || byte == b'(');
        let (value, mut rest) = header.split_at(end.unwrap_or(header.len()));
        let mut parameters = Vec::new();
        loop {
            rest = &rest[find(rest, |byte| !separates(byte)).unwrap_or(rest.len())..];
            let Some(end) = find(rest, |byte| matches!(byte, b'=' | b';')) else {
                break;
            };
            let name = rest[..end].trim_ascii_end();
            let Some(after) = rest[end..].strip_prefix(b"=") else {
                rest = &rest[end..];
                continue;
            };
            let after = after.trim_ascii_start();
            let text;
            (text, rest) = match after.strip_prefix(b"\"") {
                // Some senders write a path here and do not escape its
                // backslashes.
                Some(from) => {
                    let (text, after) = quoted(from).unwrap_or((from, b""));
                    (unescaped(text, |byte| matches!(byte, b'"' | b'\\')), after)
                }
                None => {
                    let end = find(after, |byte| byte == b';').unwrap_or(after.len());
                    let (text, after) = after.split_at(end);
                    (text.trim_ascii_end().into(), after)
                }
            };
            parameters.push((name, text));
        }
        Self { value, parameters }
    }

    /// The text of a parameter, and whether all of it could be read. RFC 2231
    /// splits a long one into `name*0`, `name*1` and so on, and marks one with
    /// encoded characters by a further `*`. That form counts more than a plain
    /// one beside it.
    fn get(&self, wanted: &str) -> (Option<String>, bool) {
        let mut plain_text = None;
        let mut pieces = Vec::new();
        let mut complete = true;
        for (name, text) in &self.parameters {
            let mut name = name.split(|&byte| byte == b'*');
            if !name
                .next()
                .is_some_and(|base| base.eq_ignore_ascii_case(wanted.as_bytes()))
            {
                continue;
            }
            let (number, encoded) = match (name.next(), name.next()) {
                (None, _) => {
                    plain_text.get_or_insert(text);
                    continue;
                }
                (Some(b""), None) => (Some(0), true),
                (Some(number), end) => {
                    let number = str::from_utf8(number).ok();
                    (number.and_then(|number| number.parse().ok()), end.is_some())
                }
            };
            match number {
                Some(number) => pieces.push((number, encoded, text)),
                None => complete = false,
            }
        }
        pieces.sort_by_key(|&(number, ..): &(usize, _, _)| number);
        pieces.dedup_by_key(|&mut (number, ..)| number);
        let read = pieces.iter().enumerate();
        let read = read.take_while(|&(at, &(number, ..))| at == number).count();
        complete &= read == pieces.len();
        if read == 0 {
            return (plain_text.map(|text| shown(plain(text).into())), complete);
        }
        let mut out = String::new();
        let mut encoding = None;
        let mut bytes = Vec::new();
        for (at, (_, encoded, text)) in pieces[..read].iter().enumerate() {
            let mut text: &[u8] = text;
            if !encoded {
                complete &= decode(encoding, &mut bytes, &mut out);
                out.push_str(&plain(text));
                continue;
            }
            // The first piece starts with a character set and a language.
            if at == 0
                && let Some((label, after)) = split_once(text, b'\'')
                && let Some((_, after)) = split_once(after, b'\'')
            {
                encoding = Encoding::for_label_no_replacement(label);
                complete &= encoding.is_some() || label.is_empty();
                text = after;
            }
            // A character can continue in the next piece.
            complete &= unescape(text, b'%', &mut bytes);
        }
        complete &= decode(encoding, &mut bytes, &mut out);
        (Some(shown(out)), complete)
    }
}

/// Moves the text of `bytes` to the end of `out`. Returns whether each byte
/// could be read.
fn decode(encoding: Option<&'static Encoding>, bytes: &mut Vec<u8>, out: &mut String) -> bool {
    let (text, damaged) = match encoding {
        Some(encoding) => encoding.decode_without_bom_handling(bytes),
        None => (plain(bytes), false),
    };
    out.push_str(&text);
    drop(text);
    bytes.clear();
    !damaged
}

/// Splits a text whose opening quote was read from what follows it.
fn quoted(text: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut escaped = false;
    let end = text.iter().position(|&byte| {
        let closes = byte == b'"' && !escaped;
        escaped = byte == b'\\' && !escaped;
        closes
    })?;
    Some((&text[..end], &text[end + 1..]))
}

/// Removes the backslashes before the characters that `escapes` accepts.
fn unescaped(text: &[u8], escapes: fn(u8) -> bool) -> Cow<'_, [u8]> {
    if !text.contains(&b'\\') {
        return text.into();
    }
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        let next = if byte == b'\\' {
            bytes.next_if(|&byte| escapes(byte))
        } else {
            None
        };
        out.push(next.unwrap_or(byte));
    }
    out.into()
}

/// Decodes the encoded words of a header (RFC 2047). Some senders split a
/// character between two words, so the bytes of neighbors are joined first.
/// Each word in ISO-2022-JP starts and ends in ASCII, and is decoded alone.
fn decode_words(value: &[u8], problems: &mut Problems) -> String {
    let mut out = String::with_capacity(value.len());
    let mut open = None;
    let mut bytes = Vec::new();
    let mut complete = true;
    let mut rest = value;
    while let Some(at) = rest.windows(2).position(|pair| pair == b"=?") {
        let (before, from) = rest.split_at(at);
        let word = encoded_word(&from[2..]);
        let Some((encoding, word)) = word.and_then(|word| Some((word.encoding?, word))) else {
            complete &= word.is_none();
            complete &= decode(open.take(), &mut bytes, &mut out);
            out.push_str(&plain(before));
            out.push_str("=?");
            rest = &from[2..];
            continue;
        };
        // White space between two encoded words is not part of the text.
        let adjacent = open.is_some() && before.trim_ascii().is_empty();
        if !adjacent || open != Some(encoding) || encoding == ISO_2022_JP {
            complete &= decode(open.take(), &mut bytes, &mut out);
        }
        if !adjacent {
            out.push_str(&plain(before));
        }
        open = Some(encoding);
        complete &= word.read(&mut bytes);
        rest = word.after;
    }
    complete &= decode(open, &mut bytes, &mut out);
    out.push_str(&plain(rest));
    if !complete {
        problems.add(DAMAGED_HEADER);
    }
    shown(out)
}

/// An encoded word, whose opening `=?` was read.
#[derive(Clone, Copy)]
struct Word<'a> {
    /// Absent if the character set is unknown.
    encoding: Option<&'static Encoding>,
    base64: bool,
    text: &'a [u8],
    after: &'a [u8],
}

/// Reads `charset?B?text?=`. No part holds a `?`, so each byte is looked at
/// once however many words are left open.
fn encoded_word(from: &[u8]) -> Option<Word<'_>> {
    let (charset, from) = split_once(from, b'?')?;
    let (form, from) = split_once(from, b'?')?;
    let (text, from) = split_once(from, b'?')?;
    let after = from.strip_prefix(b"=")?;
    // A language can follow the character set.
    let charset = split_once(charset, b'*').map_or(charset, |(charset, _)| charset);
    let base64 = form.eq_ignore_ascii_case(b"b");
    (base64 || form.eq_ignore_ascii_case(b"q")).then(|| Word {
        encoding: Encoding::for_label_no_replacement(charset),
        base64,
        text,
        after,
    })
}

impl Word<'_> {
    /// Adds the bytes of the word to `out`. Returns whether all could be read.
    fn read(&self, out: &mut Vec<u8>) -> bool {
        if self.base64 {
            let (bytes, complete) = decode_base64(self.text);
            out.extend(bytes);
            return complete;
        }
        let spaced = |&byte: &u8| if byte == b'_' { b' ' } else { byte };
        let text: Vec<_> = self.text.iter().map(spaced).collect();
        unescape(&text, b'=', out)
    }
}

/// Adds `text` to `out`, with each `mark` and its two digits as one byte.
/// Returns whether two digits followed each.
fn unescape(text: &[u8], mark: u8, out: &mut Vec<u8>) -> bool {
    let digit = |at: usize| text.get(at).and_then(|&byte| (byte as char).to_digit(16));
    let mut clean = true;
    let mut at = 0;
    while at < text.len() {
        let marked = text[at] == mark;
        match (digit(at + 1), digit(at + 2)) {
            (Some(high), Some(low)) if marked => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            _ => {
                clean &= !marked;
                out.push(text[at]);
                at += 1;
            }
        }
    }
    clean
}

/// Decodes quoted-printable text (RFC 2045). Also returns whether each `=`
/// stood before two digits or the end of its line.
fn decode_quoted(text: &[u8]) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(text.len());
    let mut clean = true;
    let mut rest = text;
    while !rest.is_empty() {
        let (line, after) = rest.split_at(line_end(rest));
        rest = after;
        let content = trim_break(line);
        let ending = &line[content.len()..];
        // Spaces at the end of a line are not part of the text.
        let content = content.trim_ascii_end();
        let continued = content.strip_suffix(b"=");
        clean &= unescape(continued.unwrap_or(content), b'=', &mut out);
        if continued.is_none() {
            out.extend(ending);
        }
    }
    (out, clean)
}

/// Decodes base64 and skips other characters. Also returns whether the text
/// was complete and held no other characters than white space.
fn decode_base64(text: &[u8]) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count, mut clean) = (0_u32, 0, true);
    for &byte in text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            // Text that was encoded in pieces has padding between them.
            b'=' => {
                (bits, count) = (0, 0);
                continue;
            }
            _ => {
                clean &= byte.is_ascii_whitespace();
                continue;
            }
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    (out, clean && count != 6)
}

/// The first identifier of a header.
fn identifier(value: &[u8], problems: &mut Problems) -> Option<String> {
    let mut list = Vec::new();
    identifiers(value, &mut list, problems);
    list.into_iter().next()
}

/// Adds the identifiers between angle brackets to `list`. Text around them is
/// a remark. Some senders leave out the brackets: then a word that is alone or
/// holds an `@` is an identifier.
fn identifiers(value: &[u8], list: &mut Vec<String>, problems: &mut Problems) {
    let value = value.trim_ascii();
    let start = find(value, |byte| byte == b'<');
    let pieces = value.split(|&byte| match start {
        Some(_) => byte == b'<',
        None => byte.is_ascii_whitespace(),
    });
    let mut complete = start.is_some() || value.is_empty();
    for piece in pieces.skip(usize::from(start.is_some())) {
        let id = match split_once(piece, b'>') {
            Some((id, _)) if start.is_some() => id.trim_ascii(),
            None if start.is_none() && (piece == value || piece.contains(&b'@')) => piece,
            _ => b"",
        };
        if id.is_empty() {
            complete &= start.is_none();
            continue;
        }
        if list.len() == ITEMS {
            return problems.add(format!("Only the first {ITEMS} identifiers were read."));
        }
        complete |= start.is_none();
        list.push(shown(plain(id).into()));
    }
    if !complete {
        problems.add("An identifier could not be read.");
    }
}

/// Adds the addresses of a header (RFC 5322) to `list`. Returns whether all
/// were read. The name of a group and comments are left out.
fn addresses(value: &[u8], list: &mut Vec<Address>, problems: &mut Problems) -> bool {
    let mut complete = true;
    // What was read since the last address, as it is written and as a name.
    let (mut text, mut name) = (Vec::new(), Vec::new());
    // A quote or a parenthesis that nothing closes is an ordinary character,
    // and so are all that follow it.
    let (mut quotes, mut comments) = (true, true);
    // A colon ends the name of a group only where a semicolon ends the group.
    let groups = value.iter().rposition(|&byte| byte == b';').unwrap_or(0);
    let mut rest = value;
    while let Some((&byte, after)) = rest.split_first() {
        rest = match byte {
            b'"' if quotes => match quoted(after) {
                Some((inner, after)) => {
                    text.push(b'"');
                    text.extend(inner);
                    text.push(b'"');
                    name.extend(&*unescaped(inner, |_| true));
                    after
                }
                None => {
                    quotes = false;
                    continue;
                }
            },
            b'(' if comments => match after_comment(after) {
                Some(after) => after,
                None => {
                    comments = false;
                    continue;
                }
            },
            b'<' => {
                let end = find(after, |byte| matches!(byte, b'>' | b'<' | b','));
                let (address, after) = after.split_at(end.unwrap_or(after.len()));
                let closed = after.strip_prefix(b">");
                complete &= closed.is_some() && add_address(list, &name, address, problems);
                text.clear();
                name.clear();
                closed.unwrap_or(after)
            }
            // The end of an address or of a group.
            b',' | b';' => {
                complete &= text.trim_ascii().is_empty() || add_address(list, b"", &text, problems);
                text.clear();
                name.clear();
                after
            }
            b':' if value.len() - after.len() <= groups => {
                text.clear();
                name.clear();
                after
            }
            // An address can end in the number of a computer, with its colons.
            b'[' if text.ends_with(b"@") => {
                let end = find(after, |byte| matches!(byte, b']' | b'<' | b','));
                let (number, after) = after.split_at(end.unwrap_or(after.len()));
                text.push(b'[');
                text.extend(number);
                after
            }
            // An encoded word can hold a comma or a quote.
            _ => {
                let word = rest.strip_prefix(b"=?").and_then(encoded_word);
                let after = word.map_or(after, |word| word.after);
                let read = &rest[..rest.len() - after.len()];
                text.extend(read);
                name.extend(read);
                after
            }
        };
    }
    complete &= text.trim_ascii().is_empty() || add_address(list, b"", &text, problems);
    complete
}

/// Adds one address. Returns whether it is one and `list` had room.
fn add_address(
    list: &mut Vec<Address>,
    name: &[u8],
    address: &[u8],
    problems: &mut Problems,
) -> bool {
    let address = plain(address.trim_ascii());
    let atom = |part: &str| {
        let refused = |c: char| c.is_whitespace() || c.is_control() || "<>()\"@".contains(c);
        !part.is_empty() && !part.contains(refused)
    };
    let valid = address.rsplit_once('@').is_some_and(|(user, host)| {
        let inner = user
            .strip_prefix('"')
            .and_then(|user| user.strip_suffix('"'));
        (inner.is_some() || atom(user)) && atom(host)
    });
    if !valid || list.len() == ITEMS {
        return false;
    }
    let name = decode_words(name.trim_ascii(), problems);
    list.push(Address {
        name: Some(name).filter(|name| !name.is_empty()),
        address: shown(address.into()),
    });
    true
}

/// What follows a comment whose opening parenthesis was read. One comment can
/// contain another.
fn after_comment(text: &[u8]) -> Option<&[u8]> {
    let (mut depth, mut escaped) = (1_usize, false);
    let end = text.iter().position(|byte| {
        if !std::mem::take(&mut escaped) {
            match byte {
                b'\\' => escaped = true,
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
        }
        depth == 0
    })?;
    Some(&text[end + 1..])
}

/// Reads the date of RFC 5322 with its older forms, in milliseconds since 1970.
fn date(value: &str) -> Option<i64> {
    let mut depth = 0_usize;
    let visible = value.replace(
        |c| {
            let comment = depth > 0 || c == '(';
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            comment || c == ','
        },
        " ",
    );
    let mut words = visible.split_ascii_whitespace().peekable();
    words.next_if(|word| word.starts_with(|c: char| c.is_ascii_alphabetic()));
    let day = number(words.next()?, 1..=31)?;
    let month = words.next()?.get(..3)?.to_ascii_lowercase();
    let month = "janfebmaraprmayjunjulaugsepoctnovdec".find(&month)?;
    let month = (month % 3 == 0).then_some(month as i64 / 3 + 1)?;
    let word = words.next()?;
    let year = match (word.len(), number(word, 0..=9999)?) {
        (2, year @ 0..50) => year + 2000,
        (2 | 3, year) => year + 1900,
        (_, year) => year,
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        28 + i64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year < 1900 || day > days[month as usize - 1] {
        return None;
    }
    let mut time = words.next()?.split(':');
    let hour = number(time.next()?, 0..=23)?;
    let minute = number(time.next()?, 0..=59)?;
    let second = time.next().map_or(Some(0), |word| number(word, 0..=60))?;
    let zone = words.next().unwrap_or("").to_ascii_uppercase();
    // Some senders write `GMT+0100`.
    let zone = zone.strip_prefix("GMT").unwrap_or(&zone);
    let zone = match zone {
        zone if zone.starts_with(['+', '-']) => {
            let digits = number(&zone[1..], 0..=9999)?;
            let minutes = digits / 100 * 60 + digits % 100;
            if zone.starts_with('-') {
                -minutes
            } else {
                minutes
            }
        }
        "EDT" => -4 * 60,
        "EST" | "CDT" => -5 * 60,
        "CST" | "MDT" => -6 * 60,
        "MST" | "PDT" => -7 * 60,
        "PST" => -8 * 60,
        // An unknown name says nothing about the difference to UTC.
        _ => 0,
    };
    let before = days[..month as usize - 1].iter().sum::<i64>();
    let past = year - 1;
    let years = past * 365 + past / 4 - past / 100 + past / 400;
    let days = years + before + day - 1 - 719_162;
    Some((((days * 24 + hour) * 60 + minute - zone) * 60 + second) * 1000)
}

/// Reads a word of digits alone.
fn number(word: &str, range: std::ops::RangeInclusive<i64>) -> Option<i64> {
    let digits = word.len() <= 4 && word.bytes().all(|byte| byte.is_ascii_digit());
    let value = word.parse().ok().filter(|_| digits)?;
    range.contains(&value).then_some(value)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use base64::Engine;
    use mailparse::{MailAddr, MailHeaderMap, ParsedMail};
    use serde_json::{Map, Value, json};

    use super::*;

    const MAIL: [&str; 15] = [
        "attachments",
        "bcc",
        "cc",
        "date",
        "from",
        "headers",
        "html",
        "inReplyTo",
        "messageId",
        "problems",
        "references",
        "replyTo",
        "subject",
        "text",
        "to",
    ];
    const ATTACHMENT: [&str; 4] = ["content", "contentId", "filename", "mimeType"];

    fn read(raw: &[u8]) -> Value {
        let (mail, _) = read_with_fuel(raw);
        mail
    }

    /// Reads a message, and gives the fuel that this used.
    fn read_with_fuel(raw: &[u8]) -> (Value, u64) {
        let mut fuel = Fuel::new(1 << 40);
        let mail = parse(vec![Data::Bytes(raw.to_vec())], &mut fuel).unwrap();
        (value(&mail, &MAIL), (1 << 40) - fuel.remaining())
    }

    /// The JSON of a result, with the names that the plan gives its fields.
    fn value(data: &Data, names: &[&str]) -> Value {
        match data {
            Data::Scalar(ScalarValue::String(units)) => json!(String::from_utf16(units).unwrap()),
            Data::Scalar(ScalarValue::Number(number)) => json!(f64::from_bits(*number) as i64),
            Data::Bytes(bytes) => {
                let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
                json!(digits.collect::<String>())
            }
            Data::Array(items) => items.iter().map(|item| value(item, names)).collect(),
            Data::Record(fields) => {
                let mut object = Map::new();
                for (id, field) in fields {
                    let id: usize = String::from_utf16(id).unwrap().parse().unwrap();
                    let name = names[id];
                    let names: &[&str] = match name {
                        "attachments" => &ATTACHMENT,
                        "headers" => &["name", "value"],
                        _ => &["address", "name"],
                    };
                    object.insert(name.into(), value(field, names));
                }
                Value::Object(object)
            }
            _ => panic!("a value that a mail does not have: {data:?}"),
        }
    }

    /// Each character of an input is one byte. An output leaves out empty lists,
    /// and most leave out the headers.
    #[test]
    fn a_message_gives_the_parts_of_the_vectors() {
        let vectors: Value = serde_json::from_str(include_str!("../vectors/mail.json")).unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            let raw = case["inputs"][0].as_str().unwrap();
            let raw: Vec<u8> = raw.chars().map(|c| u8::try_from(c).unwrap()).collect();
            let mut mail = read(&raw);
            let fields = mail.as_object_mut().unwrap();
            fields.retain(|_, field| field.as_array().is_none_or(|list| !list.is_empty()));
            let headers = fields.remove("headers");
            let mut expected = case["output"].clone();
            if let Some(listed) = expected.as_object_mut().unwrap().remove("headers") {
                let pair = |header: &Value| json!([header["name"], header["value"]]);
                let headers = headers.unwrap();
                let headers: Vec<_> = headers.as_array().unwrap().iter().map(pair).collect();
                assert_eq!(json!(headers), listed, "{}", case["about"]);
            }
            assert_eq!(mail, expected, "{}", case["about"]);
        }
    }

    /// A megabyte of each. Work that grows with the square of the length would
    /// take hours, so this test would not end.
    #[test]
    fn a_byte_of_a_hostile_megabyte_costs_no_more_than_in_half_of_it() {
        type Make<'a> = &'a dyn Fn(usize) -> Vec<u8>;
        let bounded = |about: &str, make: Make| {
            let cost = |size: usize| {
                let raw = make(size);
                let mut fuel = Fuel::new(1 << 40);
                // A text or a list past its limit would refuse the result.
                let mail = parse(vec![Data::Bytes(raw.clone())], &mut fuel);
                let weight = mail.unwrap().weight().unwrap();
                assert!(weight <= raw.len() * 4 + 2_000_000, "{about}: {weight}");
                ((1 << 40) - fuel.remaining(), raw.len() as u64)
            };
            let (half, _) = cost(500_000);
            let (whole, length) = cost(1_000_000);
            println!("{about}: {half}, {whole} for {length} bytes");
            assert!(
                whole <= half * 2 + half / 5 + 1000,
                "{about}: {half}, {whole}"
            );
            assert!(whole <= length * 4 + 500_000, "{about}: {whole}");
        };
        let filled = |piece: &[u8], size: usize| piece.repeat(size / piece.len());
        let message = |parameters: &[u8]| {
            let start = b"Content-Type: a/b".as_slice();
            [start, parameters, b"\r\n\r\nx"].concat()
        };
        let name = |piece: &[u8]| String::from_utf8_lossy(piece).into_owned();
        let pieces: [&[u8]; 25] = [
            b" =?x?=y",
            b" =?",
            b" =?a?=x",
            b" =?utf-8?Q?a?=",
            b" =?utf-8?Q?\xff?=",
            b" =?windows-1252?Q?\x80?=",
            b" =?utf-8?B?YQ?= x",
            b" =?iso-2022-jp?B?GyRC?=",
            b"\"",
            b"<",
            b"<a",
            b"<a>",
            b"a:",
            b"a:;",
            b",a@b",
            b"\xffa@b,",
            b",",
            b"(",
            b"\\\"\"",
            b"\x80",
            b"\xe9 ",
            b"a@b,\"",
            b"\r\n x",
            b"a@b ",
            b"=?utf-8?q?\"?=,<a@b>",
        ];
        for piece in pieces {
            bounded(&name(piece), &|size| {
                let list = filled(piece, size);
                let names: [&[u8]; 4] = [b"To: ", b"\r\nReferences: ", b"\r\nDate: ", b"\r\n\r\nx"];
                [names[0], &list, names[1], &list, names[2], &list, names[3]].concat()
            });
        }
        let pieces: [&[u8]; 9] = [
            b"; a=b",
            b";a*0*=x''%41",
            b";",
            b"; a=\"",
            b";a*=x'",
            b"; name*0=x; name*1=y",
            b";name*0*=utf-8''\xff",
            b"\x80",
            b"=",
        ];
        for piece in pieces {
            bounded(&name(piece), &|size| message(&filled(piece, size)));
        }
        let nested = b"--b\nContent-Type: multipart/mixed; boundary=b\n\n";
        let pieces: [&[u8]; 6] = [
            b"--b\r\n\r\nx\r\n",
            b"--b\n",
            b"--b\nContent-Type: a/b\n\nx\n",
            b"-",
            b"--b",
            nested,
        ];
        for piece in pieces {
            bounded(&name(piece), &|size| {
                let start = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n";
                [start.as_slice(), &filled(piece, size)].concat()
            });
        }
        // Each piece differs from the others.
        let numbered = |size: usize, piece: fn(usize) -> String| -> Vec<u8> {
            let count = size / piece(100_000).len();
            (0..count).flat_map(|id| piece(id).into_bytes()).collect()
        };
        let cases: [(&str, Make); 4] = [
            ("pieces of one parameter", &|size| {
                numbered(size, |id| format!(";name*{id}*=a"))
            }),
            ("pieces that start with 1", &|size| {
                numbered(size, |id| format!(";name*{}=a", id + 1))
            }),
            ("first pieces", &|size| {
                numbered(size, |id| format!(";a{id}*0*=a"))
            }),
            ("pieces beside a long one", &|size| {
                let many = numbered(size / 2, |id| format!(";name*a{id}*="));
                [b";name*0*=x''".as_slice(), &b"a".repeat(size / 2), &many].concat()
            }),
        ];
        for (about, value) in cases {
            bounded(about, &|size| message(&value(size)));
        }
        for mark in [":", "(", "\"", "<", "[", "@", "\\", "=?", ";"] {
            bounded(mark, &|size| {
                let marks = mark.repeat(size / 2 / mark.len());
                let long = "a".repeat(size / 2 - 1);
                format!("To: {long}@{marks}\r\nCc: {marks}{long}\r\n\r\nx").into_bytes()
            });
        }
        for piece in ["A: b\n", "nonsense\n", "\n", " x\n"] {
            bounded(piece, &|size| filled(piece.as_bytes(), size));
        }
        for (encoding, piece) in [
            ("quoted-printable", &b"="[..]),
            ("quoted-printable", b"=\n"),
            ("base64", b"=Q"),
            ("8bit", b"\xff"),
            ("8bit", b"\x81"),
        ] {
            bounded(encoding, &|size| {
                let start = format!(
                    "Content-Type: text/plain; charset=shift_jis\nContent-Transfer-Encoding: \
                     {encoding}\n\n"
                );
                [start.as_bytes(), &filled(piece, size)].concat()
            });
        }
        for depth in [DEPTH, DEPTH + 1] {
            bounded("nested", &|size| {
                let headers = (0..depth).map(|id| {
                    format!("Content-Type: multipart/mixed; boundary=b{id}\n\n--b{id}\n")
                });
                let mut raw = headers.collect::<String>().into_bytes();
                raw.extend(filled(b"text\n", size));
                raw
            });
        }
        bounded("nested in every part", &|size| {
            numbered(size, |id| {
                format!("Content-Type: multipart/mixed; boundary=b{id}\n\n--b{id}\n")
            })
        });
    }

    /// The parts beyond a limit are left out, and a problem says so.
    #[test]
    fn a_limit_is_named_among_the_problems() {
        let multipart = "Content-Type: multipart/mixed; boundary=b\n\n";
        for (raw, problem) in [
            (
                "A: b\n".repeat(ITEMS + 1),
                "Only the first 4096 headers were read.",
            ),
            (
                format!("{multipart}{}", "--b\n\nx\n".repeat(ITEMS + 1)),
                "Only the first 4096 parts were read.",
            ),
            (format!("\n{}", "x".repeat(MAX_STRING_UNITS + 1)), LONG_TEXT),
            (
                (0..=DEPTH)
                    .map(|id| format!("Content-Type: multipart/mixed; boundary=b{id}\n\n--b{id}\n"))
                    .collect(),
                "Parts nested deeper than 8 levels were left out.",
            ),
            (
                format!("To: {}\n\n", "a@b,".repeat(ITEMS + 1)),
                "Not every address in To could be read.",
            ),
            (
                format!("References: {}\n\n", "<a>".repeat(ITEMS + 1)),
                "Only the first 4096 identifiers were read.",
            ),
        ] {
            let mail = read(raw.as_bytes());
            let problems = mail["problems"].as_array().unwrap();
            assert!(
                problems.contains(&json!(problem)),
                "{problem}: {problems:?}"
            );
        }
    }

    /// A line that continues a header belongs to that header alone, also where
    /// the header was left out.
    #[test]
    fn a_header_ends_at_the_limit_of_a_text() {
        let long = "x".repeat(MAX_STRING_UNITS);
        for (raw, subject) in [
            (format!("Subject: a\n b\n {long}\n c\n\n"), Some("a b")),
            (format!("Subject: {long}\n b\n\n"), None),
            (format!("Subject: a\nX: {long}\n b\n\n"), Some("a")),
        ] {
            let mail = read(raw.as_bytes());
            assert_eq!(mail["subject"].as_str(), subject);
            assert_eq!(mail["problems"], json!([LONG_HEADER]));
        }
        let many = format!("{}B: c\n d\n\n", "A: b\n".repeat(ITEMS));
        let mail = read(many.as_bytes());
        assert_eq!(
            mail["headers"].as_array().unwrap().last().unwrap()["value"],
            "b"
        );
        let damaged = read(b"Subject: a\nnonsense\n b\n\n");
        assert_eq!(damaged["subject"], "a");
    }

    /// Numbers that repeat in each run of the test.
    struct Random(u64);
    impl Random {
        fn below(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % bound as u64) as usize
        }

        fn text(&mut self) -> String {
            let words = [
                "one",
                " ",
                "=",
                "caf\u{e9}",
                "\r\n",
                "--",
                ".",
                "\u{44f}",
                "?=",
            ];
            let text: String = (0..self.below(12)).map(|_| words[self.below(9)]).collect();
            text.trim().into()
        }

        /// Folds a header in some places and mostly damages it in one or two.
        fn damaged(&mut self, header: String) -> String {
            let mut characters: Vec<char> = header.chars().collect();
            for _ in 0..self.below(3) {
                let at = self.below(characters.len());
                match self.below(3) {
                    0 => drop(characters.remove(at)),
                    1 => characters.insert(at, characters[at]),
                    _ => {
                        let marks = [
                            '"', ',', '<', '>', '(', ')', ':', ';', '@', '\\', '=', '?', ' ',
                        ];
                        characters.insert(at, marks[self.below(marks.len())]);
                    }
                }
            }
            let mut out = String::new();
            for c in characters {
                if c == ' ' && self.below(6) == 0 {
                    out.push_str("\r\n");
                }
                out.push(c);
            }
            out
        }

        /// One word of a subject, which can be encoded.
        fn word(&mut self) -> String {
            let words = [
                "Re:",
                "caf\u{e9}",
                "=?utf-8?q?Gr=C3=BC=C3=9Fe_aus?=",
                "=?UTF-8?B?w6nDqQ==?=",
                "=?iso-8859-1?Q?=E9t=E9?=",
                "=?koi8-r?B?8NLJ18XU?=",
                "=?utf-8?B?4pw=?=",
                "=?utf-8?B?kw==?=",
                "a=b?",
            ];
            words[self.below(words.len())].into()
        }

        /// One address, with or without a name.
        fn address(&mut self) -> String {
            let user = ["ann", "b.c+d", "x_y", "\u{e9}"][self.below(4)];
            let address = format!("{user}{}@example.com", self.below(100));
            let names = [
                "Ann",
                "Ann B. Example",
                "\"Example, Ann\"",
                "\"a; \\\"b\\\" <c@d>: (e)\"",
                "=?utf-8?q?Zo=C3=AB?=",
                "\u{44f}",
            ];
            match self.below(4) {
                0 => address,
                1 => format!("<{address}>"),
                2 => format!("{} <{address}> (a comment, and more)", names[self.below(6)]),
                _ => format!("{} <{address}>", names[self.below(6)]),
            }
        }

        /// One parameter of a header in one of the forms that it can have.
        fn parameter(&mut self, name: &str) -> String {
            let words = ["a", "b c", "caf\u{e9}", "1.pdf", "x=y", "\u{44f}"];
            let mut word = || words[self.below(6)];
            let (first, second) = (word(), word());
            let quoted = format!("; {name}=\"{first}; {second}\"");
            let coded = |text: &str| -> String {
                let bytes = text.bytes();
                bytes.map(|byte| format!("%{byte:02X}")).collect()
            };
            match self.below(7) {
                0 => String::new(),
                1 => format!(";{name}={first}"),
                2 => format!(" ; {name}= {first} "),
                3 => quoted,
                4 => format!("; {name}*=utf-8'en'{}", coded(first)),
                5 => format!("; {name}*0=\"{first}\"; {name}*1=\"{second}\""),
                _ => format!(
                    "; {name}*1*={}; {name}*2=\"{first}\"; {name}*0*=utf-8''{}",
                    coded(second),
                    coded(first)
                ),
            }
        }

        /// A part with its headers.
        fn part(&mut self, depth: usize) -> Vec<u8> {
            if depth < 4 && self.below(3) == 0 {
                let boundary = format!("b{depth}-{}", self.below(100));
                let mut out =
                    format!("Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n")
                        .into_bytes();
                for _ in 0..1 + self.below(3) {
                    out.extend(format!("--{boundary}\r\n").bytes());
                    out.extend(self.part(depth + 1));
                    out.extend(b"\r\n");
                }
                out.extend(format!("--{boundary}--\r\n").bytes());
                return out;
            }
            let kind = ["text/plain", "text/html", "application/pdf"][self.below(3)];
            let charset = ["utf-8", "windows-1251", "koi8-r", "utf-16le"][self.below(4)];
            let text = self.text();
            let bytes = if charset == "utf-16le" {
                text.encode_utf16().flat_map(u16::to_le_bytes).collect()
            } else {
                let encoding = Encoding::for_label(charset.as_bytes()).unwrap();
                encoding.encode(&text).0.into_owned()
            };
            let (encoding, body) = match self.below(2) {
                0 => {
                    let text = base64::engine::general_purpose::STANDARD.encode(bytes);
                    let lines = text.as_bytes().chunks(20).map(<[u8]>::to_vec);
                    ("base64", lines.collect::<Vec<_>>().join(&b"\r\n"[..]))
                }
                _ => {
                    let options = quoted_printable::Options::default();
                    let options = options.input_mode(quoted_printable::InputMode::Binary);
                    let text = quoted_printable::encode_with_options(bytes, options);
                    ("quoted-printable", text.into_bytes())
                }
            };
            let mut out = format!(
                "Content-Type: {kind}; charset={charset}\r\nContent-Transfer-Encoding: \
                 {encoding}\r\n\r\n"
            )
            .into_bytes();
            out.extend(body);
            out
        }
    }

    /// `mailparse` reads whole messages too. On well-formed ones both agree.
    #[test]
    fn well_formed_messages_give_what_mailparse_reads() {
        fn collect(part: &ParsedMail, found: &mut BTreeMap<&str, Vec<String>>) {
            if !part.subparts.is_empty() {
                return part.subparts.iter().for_each(|part| collect(part, found));
            }
            let (place, body) = match part.ctype.mimetype.as_str() {
                "text/plain" => ("text", part.get_body().unwrap()),
                "text/html" => ("html", part.get_body().unwrap()),
                _ => ("attachments", {
                    let bytes = part.get_body_raw().unwrap();
                    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
                }),
            };
            found
                .entry(place)
                .or_default()
                .push(body.replace("\r\n", "\n"));
        }
        let mut random = Random(0x9e37_79b9);
        let mut parts = 0;
        for _ in 0..3000 {
            let subject = random.text().replace("\r\n", " ");
            let mut raw = format!("Subject: {subject}\r\n").into_bytes();
            raw.extend(random.part(0));
            let shown = String::from_utf8_lossy(&raw);
            let expected = mailparse::parse_mail(&raw).unwrap();
            let mail = read(&raw);
            assert_eq!(mail["problems"], json!([]), "{shown}");
            assert_eq!(
                mail["subject"].as_str(),
                expected.get_headers().get_first_value("Subject").as_deref(),
                "{shown}"
            );
            let mut found = BTreeMap::new();
            collect(&expected, &mut found);
            for place in ["text", "html"] {
                let expected = found.get(place).map(|texts| texts.join("\n"));
                assert_eq!(mail[place].as_str(), expected.as_deref(), "{shown}");
            }
            let attachments = mail["attachments"].as_array().unwrap().iter();
            let attachments: Vec<_> = attachments
                .map(|one| one["content"].as_str().unwrap().to_owned())
                .collect();
            let expected = found.remove("attachments").unwrap_or_default();
            assert_eq!(attachments, expected, "{shown}");
            parts += attachments.len();
        }
        assert!(parts > 1000, "{parts} attachments");
    }

    /// `mailparse` reads well-formed headers in the same way.
    #[test]
    fn well_formed_headers_give_what_mailparse_reads() {
        let mut random = Random(7);
        let mut named = 0;
        for _ in 0..20_000 {
            let count = 1 + random.below(4);
            let mut items: Vec<String> = (0..count).map(|_| random.address()).collect();
            if random.below(3) == 0 {
                let team = format!("Team: {}, {};", random.address(), random.address());
                items.push(team);
            }
            let written = items.join([",", ", ", " ,\t"][random.below(3)]);
            let mut found = Vec::new();
            let mut problems = Problems::default();
            let complete = addresses(written.as_bytes(), &mut found, &mut problems);
            assert!(complete && problems.0.is_empty(), "{written}");
            let expected = mailparse::addrparse(&written).unwrap().into_inner();
            let expected = expected.into_iter().flat_map(|address| match address {
                MailAddr::Single(single) => vec![single],
                MailAddr::Group(group) => group.addrs,
            });
            let expected: Vec<_> = expected
                .map(|one| {
                    let name = one.display_name;
                    let name = name.map(|name| decode_words(name.as_bytes(), &mut problems));
                    (name, one.addr)
                })
                .collect();
            let found: Vec<_> = found
                .into_iter()
                .map(|one| (one.name, one.address))
                .collect();
            assert_eq!(found, expected, "{written}");

            let mut written = String::from("Text/Plain");
            for name in ["charset", "name", "FileName", "boundary"] {
                written.push_str(&random.parameter(name));
            }
            let found = Content::read(written.as_bytes());
            let expected = mailparse::parse_content_type(&written);
            assert_eq!(found.value, b"Text/Plain");
            for name in ["charset", "name", "filename", "boundary"] {
                let (text, complete) = found.get(name);
                assert!(complete, "{name} in {written}");
                named += usize::from(text.is_some());
                assert_eq!(
                    text.as_ref(),
                    expected.params.get(name),
                    "{name} in {written}"
                );
            }
        }
        assert!(named > 40_000, "{named} parameters");
    }

    /// Why a list of addresses is not the one that `mailparse` reads. It takes
    /// all up to the next `>` or comma as an address, and the comma after an
    /// empty entry as part of the next name.
    fn other_addresses(found: &Value, expected: &Value) -> Option<&'static str> {
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let (mut merged, mut kept) = (false, Vec::new());
        for mut one in list(expected) {
            if let Some(name) = one["name"].as_str().filter(|name| name.starts_with(',')) {
                let name = name.trim_start_matches([',', ' ']).to_owned();
                if name.is_empty() {
                    one.as_object_mut().unwrap().remove("name");
                } else {
                    one["name"] = json!(name);
                }
            }
            let address = one["address"].as_str().unwrap();
            merged |= address.contains([',', '<', ';', '(']);
            let address = address.trim().trim_start_matches('<');
            let mut read = Vec::new();
            if add_address(&mut read, b"", address.as_bytes(), &mut Problems::default())
                && !address.contains([',', ';'])
            {
                let address = json!(address);
                one["address"] = address;
                kept.push(one);
            }
        }
        let found = list(found);
        if found == kept {
            Some("mailparse keeps what is not an address")
        } else if merged && kept.iter().all(|one| found.contains(one)) {
            Some("mailparse reads two entries as one")
        } else {
            None
        }
    }

    /// Why the words of a subject are not those that `mailparse` reads.
    fn other_words(written: &str, expected: &Value) -> Option<&'static str> {
        let reason = written.split_whitespace().find_map(|word| {
            let (before, inner) = word.split_once("=?")?;
            let Some(inner) = inner.strip_suffix("?=").filter(|_| before.is_empty()) else {
                return Some("an encoded word can stand inside other text");
            };
            let fields: Vec<_> = inner.split('?').collect();
            let [label, form, text] = fields[..] else {
                return Some("a question mark ends the encoded text");
            };
            if Encoding::for_label(label.as_bytes()).is_none() {
                return Some("the space before a word in an unknown encoding stays");
            }
            if form.eq_ignore_ascii_case("b") {
                let strict = base64::engine::general_purpose::STANDARD.decode(text);
                return strict
                    .is_err()
                    .then_some("damaged base64 gives the characters that can be read");
            }
            let mut escapes = text.split('=').skip(1);
            escapes
                .any(|rest| {
                    let digits = rest.bytes().take(2);
                    digits.filter(u8::is_ascii_hexdigit).count() < 2
                })
                .then_some("only the equals sign of a damaged escape stays")
        });
        reason.or_else(|| {
            let broken = expected
                .as_str()
                .is_some_and(|text| text.contains('\u{fffd}'));
            broken.then_some("a character can be divided between two words")
        })
    }

    /// Why the parameters of a header are not those that `mailparse` reads.
    fn other_parameters(written: &str) -> Option<&'static str> {
        let mut rest = written;
        while let Some((before, after)) = rest.split_once('"') {
            let closed = after.split_once('"');
            let ends = |after: &str| matches!(after.trim_start().chars().next(), None | Some(';'));
            match closed {
                Some((_, after)) if before.trim_end().ends_with('=') && ends(after) => rest = after,
                _ => return Some("a quoted text ends at the next quote"),
            }
        }
        let names: Vec<_> = written
            .split(';')
            .filter_map(|parameter| parameter.split_once('=')?.0.trim().split_once('*'))
            .collect();
        written.split(';').find_map(|parameter| {
            let (name, text) = parameter.split_once('=')?;
            let (name, form) = name.trim().split_once('*')?;
            if form == "0" && names.contains(&(name, "1*")) {
                return Some("an encoded piece can follow a plain one");
            }
            let known = text
                .split_once('\'')
                .is_some_and(|(label, _)| Encoding::for_label(label.trim().as_bytes()).is_some());
            match form.trim_end() {
                "" | "0*" if !known => Some("a text in an unknown encoding is read as UTF-8"),
                "" | "0" | "0*" | "1" | "1*" | "2" => None,
                _ => Some("a damaged number leaves out one piece"),
            }
        })
    }

    /// Headers with folded lines, encoded words and long parameters, of which
    /// most are damaged in one or two places.
    #[test]
    fn broken_headers_differ_from_mailparse_only_as_intended() {
        let mut random = Random(11);
        let mut same = BTreeMap::<&str, usize>::new();
        let mut reasons = BTreeMap::<&str, usize>::new();
        let mut others = Vec::new();
        for round in 0..60_000 {
            let name = ["To", "Subject", "Content-Type"][round % 3];
            let value = match name {
                "To" => {
                    let count = 1 + random.below(4);
                    let list: Vec<_> = (0..count).map(|_| random.address()).collect();
                    list.join(", ")
                }
                "Subject" => {
                    let count = 1 + random.below(5);
                    let words: Vec<_> = (0..count).map(|_| random.word()).collect();
                    words.join(" ")
                }
                _ => {
                    let names = ["charset", "name", "filename", "boundary"].iter();
                    let parameters = names.map(|name| random.parameter(name));
                    format!("text/plain{}", parameters.collect::<String>())
                }
            };
            let value = random.damaged(value);
            let raw = format!("{name}: {value}\r\n\r\n");
            let expected = mailparse::parse_mail(raw.as_bytes()).unwrap();
            let header = &expected.headers[0];
            let (found, expected) = match name {
                "To" => {
                    let Ok(expected) = mailparse::addrparse_header(header) else {
                        *reasons.entry("mailparse reads no address").or_default() += 1;
                        continue;
                    };
                    let expected = expected.into_inner().into_iter();
                    let expected = expected.flat_map(|address| match address {
                        MailAddr::Single(single) => vec![single],
                        MailAddr::Group(group) => group.addrs,
                    });
                    let expected = expected.map(|one| match one.display_name {
                        Some(name) => json!({"address": one.addr, "name": shown(name)}),
                        None => json!({"address": one.addr}),
                    });
                    (read(raw.as_bytes())["to"].clone(), expected.collect())
                }
                "Subject" => (
                    read(raw.as_bytes())["subject"].clone(),
                    json!(shown(header.get_value())),
                ),
                _ => {
                    let value = value.replace("\r\n", "");
                    let found = Content::read(value.as_bytes());
                    let names = ["charset", "name", "filename", "boundary"];
                    let found: Vec<_> = names.iter().map(|name| found.get(name).0).collect();
                    let expected = mailparse::parse_content_type(&value).params;
                    let expected = names.iter().map(|name| expected.get(*name).cloned());
                    let expected: Vec<_> = expected.map(|text| text.map(shown)).collect();
                    (json!(found), json!(expected))
                }
            };
            if found == expected {
                *same.entry(name).or_default() += 1;
            } else if let Some(reason) = match name {
                "To" => other_addresses(&found, &expected),
                "Subject" => other_words(&value.replace("\r\n", ""), &expected),
                _ => other_parameters(&value.replace("\r\n", "")),
            } {
                *reasons.entry(reason).or_default() += 1;
            } else {
                others.push(format!("{name} {value:?}\n  {found}\n  {expected}"));
            }
        }
        println!("{same:?} the same, {reasons:?}, {} others", others.len());
        assert!(
            others.is_empty(),
            "{}",
            others[..others.len().min(90)].join("\n")
        );
    }

    /// Pieces in any order always give a result.
    #[test]
    fn random_pieces_give_a_result() {
        let pieces: [&[u8]; 48] = [
            b"From: ",
            b"To: ",
            b"Subject: ",
            b"Date: ",
            b"Content-Type: ",
            b"multipart/mixed; boundary=b",
            b"multipart/alternative; boundary=\"c\"",
            b"text/html",
            b"; charset=utf-16",
            b"; charset=iso-2022-jp",
            b"\n",
            b"\r\n",
            b"\n\n",
            b"--b\n",
            b"--c\n",
            b"--b--\n",
            b"--c--\n",
            b" ",
            b"\t",
            b"=?utf-8?q?",
            b"?=",
            b"=C3",
            b"=0A",
            b"=?windows-1252?b?gA==?=",
            b"\xef\xbb\xbf",
            b"\x80",
            b"\"",
            b"<a@b>",
            b"a@b",
            b",",
            b":",
            b";",
            b"(",
            b")",
            b"\\",
            b"\xff",
            b"\xc3\xa9",
            b"name*0*=utf-8''%c3",
            b"; name*1=x",
            b"filename=",
            b"Content-Disposition: ",
            b"attachment",
            b"Content-Transfer-Encoding: ",
            b"base64",
            b"quoted-printable",
            b"QUJD",
            b"1 Jan 2020 10:00 +0000",
            b"\0",
        ];
        let mut random = Random(1);
        let mut attached = 0;
        for _ in 0..20_000 {
            let raw: Vec<u8> = (0..random.below(40))
                .flat_map(|_| pieces[random.below(pieces.len())].to_vec())
                .collect();
            let (mail, used) = read_with_fuel(&raw);
            assert!(used <= (raw.len() * 16 + 400) as u64, "{used}: {raw:?}");
            attached += mail["attachments"].as_array().unwrap().len();
        }
        assert!(attached > 100, "{attached}");
    }

    #[test]
    fn dates() {
        for (text, expected) in [
            (
                "Tue, 1 Dec 2026 10:00:00 +0100 (CET)",
                Some(1_796_115_600_000),
            ),
            ("1 Jan 1970 00:00 GMT", Some(0)),
            ("Thu, 29 Feb 2024 23:59:60 -0000", Some(1_709_251_200_000)),
            ("Fri,21 Nov 97 09:55:06 -0600", Some(880_127_706_000)),
            ("21 (a (b)) November 1997 09:55 EST", Some(880_124_100_000)),
            ("21 Nov 1997 09:55 est", Some(880_124_100_000)),
            ("1 Jan 1970 01:00 GMT+0100", Some(0)),
            ("31 Dec 1969 23:59:59 Z", Some(-1000)),
            ("soon", None),
            ("29 Feb 2023 00:00 Z", None),
            ("32 Jan 2023 00:00 Z", None),
            ("1 anf 2023 00:00 Z", None),
            ("1 Jan 2023", None),
            ("1 Jan 2023 24:00 Z", None),
            ("1 Jan 2023 00:00 +x", None),
            ("1 \u{e9}\u{e9}n 2023 00:00 +0000", None),
            ("", None),
        ] {
            assert_eq!(date(text), expected, "{text}");
        }
    }

    /// Whether each word could be read is the third.
    #[test]
    fn words() {
        let cases: [(&[u8], &str, bool); 15] = [
            (b"=?utf-8?q?a_b=5F?=", "a b_", true),
            (b"x =?utf-8?B?w6k=?= y", "x \u{e9} y", true),
            (b"=?utf-8?B?4pw=?=  =?UTF-8?B?kw==?=", "\u{2713}", true),
            (b"=?utf-8?q?a?= =?iso-8859-1?q?=E9?=", "a\u{e9}", true),
            (b"=?utf-8*en?q?a?=", "a", true),
            (b"=?made-up?q?a?= b", "=?made-up?q?a?= b", false),
            (b"=?utf-8?q?a", "=?utf-8?q?a", true),
            (b"=?utf-8?q?a?b?=", "=?utf-8?q?a?b?=", true),
            (b"=?=?utf-8?q?a?=", "=?a", true),
            (b"a =? =?utf-8?q?b?= =? c", "a =? b =? c", true),
            (b"=?utf-8?q?=C3?= =?utf-8?q?=A9=4?=", "\u{e9}=4", false),
            (b"=?utf-8?q?=C3?= x", "\u{fffd} x", false),
            (b"=?utf-8?b?YQ*?=", "a", false),
            (b"=?windows-1252?q?\x80?= \x80", "\u{20ac} \u{20ac}", true),
            (b"=?utf-8?q?a=0D=0AFrom:_b?=", "a  From: b", true),
        ];
        for (text, expected, complete) in cases {
            let mut problems = Problems::default();
            assert_eq!(decode_words(text, &mut problems), expected);
            assert_eq!(problems.0.is_empty(), complete, "{expected}");
        }
    }

    /// The cut does not divide a character.
    #[test]
    fn a_long_text_ends_with_a_whole_character() {
        let long = format!("\n{}\u{1f600}", "x".repeat(MAX_STRING_UNITS - 1));
        let mail = read(long.as_bytes());
        assert_eq!(mail["text"].as_str().unwrap().len(), MAX_STRING_UNITS - 1);
        assert_eq!(mail["problems"], json!([LONG_TEXT]));
    }

    /// The result of many small values costs more than its bytes.
    #[test]
    fn each_value_of_the_result_costs_fuel() {
        let cost = |raw: &str| read_with_fuel(raw.as_bytes()).1;
        let one = cost(&format!("\n{}", "a@b,".repeat(1000)));
        let many = cost(&format!("To: {}\n\n", "a@b,".repeat(1000)));
        assert!(many > one + 16_000, "{one}, {many}");
    }
}
