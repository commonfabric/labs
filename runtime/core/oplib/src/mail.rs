//! Reads one mail message, however malformed, in time linear in its length.
//!
//! `mailparse` reads addresses and header parameters. Its decoding of encoded
//! words takes time quadratic in the length of a line, and it gives a date for
//! text that holds none, so this module does the rest itself.

use std::borrow::Cow;

use encoding_rs::{Encoding, WINDOWS_1252};
use mailparse::{MailAddr, ParsedContentType};

use crate::{
    Fuel,
    collections::{Data, Error, MAX_ELEMENTS as ITEMS},
    text::MAX_STRING_UNITS,
    value::ScalarValue,
};

type Result<T> = std::result::Result<T, Error>;

/// The multiparts inside one another that are followed.
const DEPTH: usize = 32;
/// The bytes of one pass over the message that a unit of fuel pays for.
const BYTES_PER_UNIT: usize = 4;
/// The most problems that are listed.
const PROBLEMS: usize = 32;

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
    problems: Vec<String>,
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

struct Header<'a> {
    name: Cow<'a, str>,
    /// The value without its line breaks, and not decoded.
    value: String,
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
    reader.part(&headers, body, 0, "text/plain")?;
    Ok(reader.finish())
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

    /// The fields have the order of their names, which the plan numbers.
    fn finish(mut self) -> Data {
        let mut mail = std::mem::take(&mut self.mail);
        let html = mail.html.take().map(|text| self.body(text));
        let text = mail.text.take().map(|text| self.body(text));
        let addresses = |list: Vec<Address>| {
            let list = list.into_iter().map(|one| {
                record([
                    Some(string(&one.address)),
                    one.name.map(|name| string(&name)),
                ])
            });
            Some(Data::Array(list.collect()))
        };
        let attachments = mail.attachments.into_iter().map(|one| {
            record([
                Some(Data::Bytes(one.bytes)),
                one.content_id.map(|id| string(&id)),
                one.name.map(|name| string(&name)),
                Some(string(&one.content_type)),
            ])
        });
        let headers = mail.headers.iter();
        let headers = headers.map(|(name, value)| record([name, value].map(|x| Some(string(x)))));
        record([
            Some(Data::Array(attachments.collect())),
            addresses(mail.bcc),
            addresses(mail.cc),
            mail.date.map(|date| Data::number(date as f64)),
            addresses(mail.from),
            Some(Data::Array(headers.collect())),
            html,
            Some(strings(&mail.in_reply_to)),
            mail.message_id.map(|id| string(&id)),
            Some(strings(
                &self
                    .mail
                    .problems
                    .into_iter()
                    .chain(mail.problems)
                    .collect::<Vec<_>>(),
            )),
            Some(strings(&mail.references)),
            addresses(mail.reply_to),
            mail.subject.map(|subject| string(&subject)),
            text,
            addresses(mail.to),
        ])
    }

    /// The text of a body, cut at the length limit of a string.
    fn body(&mut self, text: String) -> Data {
        let mut units: Vec<_> = text.encode_utf16().take(MAX_STRING_UNITS + 1).collect();
        if units.len() > MAX_STRING_UNITS {
            units.truncate(MAX_STRING_UNITS);
            self.problem("The text is longer than 1,048,576 characters and was cut there.");
        }
        Data::Scalar(ScalarValue::String(units))
    }

    fn problem(&mut self, text: impl Into<String>) {
        let problems = &mut self.mail.problems;
        let text = text.into();
        if problems.len() < PROBLEMS && !problems.contains(&text) {
            problems.push(text);
        }
    }

    /// The headers at the start of `raw`, and what follows the empty line.
    fn headers<'a>(&mut self, raw: &'a [u8]) -> Result<(Vec<Header<'a>>, &'a [u8])> {
        let mut headers: Vec<Header> = Vec::new();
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
                    Some(header) => header.value.push_str(&plain(line)),
                    None => self.problem("The first line continues a header that is missing."),
                }
                continue;
            }
            let colon = line.iter().position(|&byte| byte == b':');
            let name = &line[..colon.unwrap_or(0)];
            let name = name.trim_ascii_end();
            if name.is_empty() || name.iter().any(|byte| !byte.is_ascii_graphic()) {
                self.problem("A line among the headers is not a header.");
            } else if headers.len() == ITEMS {
                self.problem(format!("Only the first {ITEMS} headers were read."));
            } else {
                headers.push(Header {
                    name: String::from_utf8_lossy(name),
                    value: plain(&line[colon.unwrap_or(0) + 1..]).into_owned(),
                });
            }
        }
        Ok((headers, rest))
    }

    /// Reads the headers of the message itself.
    fn envelope(&mut self, headers: &[Header]) {
        for header in headers {
            let decoded = decode_words(header.value.trim());
            let is = |name: &str| header.name.eq_ignore_ascii_case(name);
            if is("subject") && self.mail.subject.is_none() {
                self.mail.subject = Some(decoded.clone());
            } else if is("date") && self.mail.date.is_none() {
                self.mail.date = date(&header.value);
                if self.mail.date.is_none() {
                    self.problem("The date could not be read.");
                }
            } else if is("message-id") && self.mail.message_id.is_none() {
                self.mail.message_id = message_ids(&header.value).next();
            } else if is("in-reply-to") {
                self.mail.in_reply_to.extend(message_ids(&header.value));
                self.mail.in_reply_to.truncate(ITEMS);
            } else if is("references") {
                self.mail.references.extend(message_ids(&header.value));
                self.mail.references.truncate(ITEMS);
            } else if let Some(list) = match () {
                () if is("from") => Some(&mut self.mail.from),
                () if is("reply-to") => Some(&mut self.mail.reply_to),
                () if is("to") => Some(&mut self.mail.to),
                () if is("cc") => Some(&mut self.mail.cc),
                () if is("bcc") => Some(&mut self.mail.bcc),
                () => None,
            } {
                let complete = addresses(&header.value, list);
                if !complete {
                    self.problem(format!(
                        "Not every address in {} could be read.",
                        header.name
                    ));
                }
            }
            self.mail.headers.push((header.name.to_string(), decoded));
        }
    }

    fn part(&mut self, headers: &[Header], body: &[u8], depth: usize, default: &str) -> Result<()> {
        let value = |name: &str| {
            let header = headers
                .iter()
                .find(|header| header.name.eq_ignore_ascii_case(name));
            header.map(|header| header.value.trim())
        };
        let content = mailparse::parse_content_type(value("content-type").unwrap_or(default));
        let kind = content.mimetype.to_ascii_lowercase();
        if let Some(subtype) = kind.strip_prefix("multipart/") {
            let boundary = content
                .params
                .get("boundary")
                .filter(|text| !text.is_empty());
            match boundary {
                Some(_) if depth == DEPTH => {
                    self.problem(format!(
                        "Parts nested deeper than {DEPTH} levels were left out."
                    ));
                    return Ok(());
                }
                Some(boundary) => {
                    let default = if subtype == "digest" {
                        "message/rfc822"
                    } else {
                        "text/plain"
                    };
                    return self.multipart(body, boundary.as_bytes(), depth, default);
                }
                None => self.problem("A multipart has no boundary, so it was read as text."),
            }
        }
        let disposition = value("content-disposition").map(mailparse::parse_content_disposition);
        let name = disposition
            .as_ref()
            .and_then(|disposition| disposition.params.get("filename"))
            .or_else(|| content.params.get("name"))
            .map(|name| decode_words(name));
        let attached = name.is_some()
            || disposition
                .is_some_and(|it| matches!(it.disposition, mailparse::DispositionType::Attachment));
        self.charge(body.len())?;
        let encoding = value("content-transfer-encoding")
            .unwrap_or("")
            .to_ascii_lowercase();
        let bytes = match encoding.as_str() {
            "base64" => {
                let (bytes, complete) = decode_base64(body);
                if !complete {
                    self.problem("Base64 text holds other characters or ends early.");
                }
                Cow::Owned(bytes)
            }
            "quoted-printable" => Cow::Owned(
                quoted_printable::decode(body, quoted_printable::ParseMode::Robust)
                    .unwrap_or_default(),
            ),
            "" | "7bit" | "8bit" | "binary" => Cow::Borrowed(body),
            _ => {
                self.problem("A part has an unknown transfer encoding and was not decoded.");
                Cow::Borrowed(body)
            }
        };
        let place = match kind.as_str() {
            "text/html" if !attached => &mut self.mail.html,
            kind if !attached && (kind == "text/plain" || kind.starts_with("multipart/")) => {
                &mut self.mail.text
            }
            _ => {
                let content_id = value("content-id").and_then(|value| message_ids(value).next());
                let content_type = kind;
                let bytes = bytes.into_owned();
                self.mail.attachments.push(Attachment {
                    name,
                    content_type,
                    content_id,
                    bytes,
                });
                return Ok(());
            }
        };
        let (text, known) = decode_body(&bytes, &content);
        let text = text.replace("\r\n", "\n");
        match place {
            Some(before) => {
                before.push('\n');
                before.push_str(&text);
            }
            None => *place = Some(text),
        }
        if !known {
            self.problem("A part has an unknown character set.");
        }
        Ok(())
    }

    fn multipart(
        &mut self,
        body: &[u8],
        boundary: &[u8],
        depth: usize,
        default: &str,
    ) -> Result<()> {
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
                    self.child(trim_break(&body[start..at.max(start)]), depth, default)?;
                }
                start = Some(end);
                closed = after == Some(b"--");
            }
            at = end;
        }
        match start {
            Some(_) if closed => {}
            Some(start) => {
                self.problem("The end of a multipart is missing.");
                self.child(&body[start..], depth, default)?;
            }
            None => {
                self.problem("A multipart does not contain its boundary, so it was read as text.");
                self.part(&[], body, depth, "text/plain")?;
            }
        }
        Ok(())
    }

    fn child(&mut self, raw: &[u8], depth: usize, default: &str) -> Result<()> {
        if self.parts == ITEMS {
            self.problem(format!("Only the first {ITEMS} parts were read."));
            return Ok(());
        }
        self.parts += 1;
        let (headers, body) = self.headers(raw)?;
        self.part(&headers, body, depth + 1, default)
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
    raw.iter()
        .position(|&byte| byte == b'\n')
        .map_or(raw.len(), |at| at + 1)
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

/// The text of a body, and whether its character set is known.
fn decode_body<'a>(bytes: &'a [u8], content: &ParsedContentType) -> (Cow<'a, str>, bool) {
    // `mailparse` reports `us-ascii` where none is declared.
    match Encoding::for_label_no_replacement(content.charset.as_bytes()) {
        Some(encoding) if encoding == WINDOWS_1252 => (plain(bytes), true),
        Some(encoding) => (encoding.decode_with_bom_removal(bytes).0, true),
        None => (plain(bytes), false),
    }
}

/// Decodes the encoded words of a header (RFC 2047). The characters of one
/// word may continue in the next, so the bytes of neighbors are joined first.
fn decode_words(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut open: Option<(&'static Encoding, Vec<u8>)> = None;
    let mut rest = value;
    while let Some(at) = rest.find("=?") {
        let (before, from) = rest.split_at(at);
        let Some((encoding, bytes, after)) = encoded_word(&from[2..]) else {
            flush(&mut out, &mut open);
            out.push_str(before);
            out.push_str("=?");
            rest = &from[2..];
            continue;
        };
        match &mut open {
            // White space between two encoded words is not part of the text.
            Some((same, all)) if before.trim().is_empty() && *same == encoding => all.extend(bytes),
            _ => {
                let adjacent = open.is_some() && before.trim().is_empty();
                flush(&mut out, &mut open);
                if !adjacent {
                    out.push_str(before);
                }
                open = Some((encoding, bytes));
            }
        }
        rest = after;
    }
    flush(&mut out, &mut open);
    out.push_str(rest);
    out
}

fn flush(out: &mut String, open: &mut Option<(&'static Encoding, Vec<u8>)>) {
    if let Some((encoding, bytes)) = open.take() {
        out.push_str(&encoding.decode_without_bom_handling(&bytes).0);
    }
}

/// Reads `charset?B?text?=`. No part holds a `?`, so each byte is looked at
/// once however many words are left open.
fn encoded_word(from: &str) -> Option<(&'static Encoding, Vec<u8>, &str)> {
    let (charset, from) = from.split_once('?')?;
    let (kind, from) = from.split_once('?')?;
    let (text, from) = from.split_once('?')?;
    let after = from.strip_prefix('=')?;
    let charset = charset.split('*').next()?;
    let encoding = Encoding::for_label_no_replacement(charset.as_bytes())?;
    let bytes = match kind {
        "B" | "b" => decode_base64(text.as_bytes()).0,
        "Q" | "q" => decode_q(text.as_bytes()),
        _ => return None,
    };
    Some((encoding, bytes, after))
}

fn decode_q(text: &[u8]) -> Vec<u8> {
    let digit = |at: usize| text.get(at).and_then(|&byte| (byte as char).to_digit(16));
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match (text[at], digit(at + 1), digit(at + 2)) {
            (b'=', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 2;
            }
            (b'_', ..) => out.push(b' '),
            (byte, ..) => out.push(byte),
        }
        at += 1;
    }
    out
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

/// The identifiers between angle brackets.
fn message_ids(value: &str) -> impl Iterator<Item = String> + '_ {
    value.split('<').skip(1).filter_map(|item| {
        let id = item.split_once('>')?.0.trim();
        (!id.is_empty()).then(|| id.to_owned())
    })
}

/// Adds the addresses of a header to `list`. Returns whether all were read.
fn addresses(value: &str, list: &mut Vec<Address>) -> bool {
    let value = value.trim();
    if let Ok(all) = mailparse::addrparse(value) {
        return add_all(all.into_inner(), list);
    }
    // One malformed address refuses the whole list, so each is read alone.
    let mut complete = false;
    for item in split_list(value) {
        if let Ok(all) = mailparse::addrparse(item) {
            complete = add_all(all.into_inner(), list) && complete;
        }
    }
    complete
}

fn add_all(all: Vec<MailAddr>, list: &mut Vec<Address>) -> bool {
    let singles = all.into_iter().flat_map(|address| match address {
        MailAddr::Single(single) => vec![single],
        MailAddr::Group(group) => group.addrs,
    });
    for single in singles {
        if list.len() == ITEMS {
            return false;
        }
        let name = single.display_name.map(|name| decode_words(&name));
        let name = name.filter(|name| !name.is_empty());
        list.push(Address {
            name,
            address: single.addr,
        });
    }
    true
}

/// Splits at the commas outside quotes.
fn split_list(value: &str) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped) = (false, false);
    value.split(move |c| {
        let plain = !std::mem::take(&mut escaped);
        match c {
            '"' if plain => quoted = !quoted,
            '\\' if plain && quoted => escaped = true,
            ',' => return !quoted,
            _ => {}
        }
        false
    })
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
    let zone = match words.next().unwrap_or("") {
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
    use super::*;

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

    #[test]
    fn words() {
        for (text, expected) in [
            ("=?utf-8?q?a_b=5F?=", "a b_"),
            ("x =?utf-8?B?w6k=?= y", "x \u{e9} y"),
            ("=?utf-8?B?4pw=?=  =?UTF-8?B?kw==?=", "\u{2713}"),
            ("=?utf-8?q?a?= =?iso-8859-1?q?=E9?=", "a\u{e9}"),
            ("=?utf-8*en?q?a?=", "a"),
            ("=?made-up?q?a?= b", "=?made-up?q?a?= b"),
            ("=?utf-8?q?a", "=?utf-8?q?a"),
            ("=?utf-8?q?a?b?=", "=?utf-8?q?a?b?="),
            ("=?=?utf-8?q?a?=", "=?a"),
            ("a =? =?utf-8?q?b?= =? c", "a =? b =? c"),
        ] {
            assert_eq!(decode_words(text), expected, "{text}");
        }
    }
}
