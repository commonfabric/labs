//! Splits HTML into tags and text as the tokenizer of the HTML standard does.
//! The caller says which elements stand in a drawing or a formula, because
//! that depends on the elements around them.
//!
//! Comments, declarations and parse errors are skipped. Text inside `script`,
//! `style` and similar elements comes out as one raw text. The content of
//! `title` and `textarea` does too, so its character references stay as they
//! are written.

use std::borrow::Cow;

/// The named character references of the HTML standard in the order of their
/// bytes, one on a line: the name, `,` if it also counts without its `;`, and
/// `;` otherwise, and its characters in hexadecimal.
const NAMES: &str = include_str!("html/names.txt");
/// The longest name, and the longest that counts without its `;`.
const LONGEST: usize = 31;
const LONGEST_BARE: usize = 6;

#[derive(Debug, PartialEq)]
pub enum Token<'a> {
    Start(Tag<'a>),
    End(Tag<'a>),
    /// All text up to the next tag or comment.
    Text(String),
}

#[derive(Debug, PartialEq)]
pub struct Tag<'a> {
    /// In lower case.
    pub name: String,
    /// What follows the name, up to the end of the tag.
    rest: &'a str,
    /// Whether the tag ends in `/>`. HTML gives that a meaning only in a
    /// drawing or a formula.
    pub closed: bool,
}

impl Tag<'_> {
    /// The value of the first attribute with this name.
    pub fn attribute(&self, name: &str) -> Option<String> {
        Attributes::new(self.rest)
            .find(|(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| decode(value, true).replace('\0', "\u{fffd}"))
    }
}

/// Reads the tokens of a text from its start to its end.
pub struct Tokens<'a> {
    rest: &'a str,
    /// The start tag whose content is read as raw text.
    raw: Option<&'static str>,
    /// Whether the next token is inside a drawing or a formula, where
    /// `<![CDATA[` starts a text.
    pub foreign: bool,
}

impl<'a> Tokens<'a> {
    /// Starts outside any element.
    pub fn new(html: &'a str) -> Self {
        Self {
            rest: html,
            raw: None,
            foreign: false,
        }
    }

    /// Reads the content of the last start tag as markup. In a drawing, an
    /// element such as `title` has no raw text.
    pub fn no_raw_text(&mut self) {
        self.raw = None;
    }

    /// Reads a tag after its `<` or `</`. A tag without an end is dropped with
    /// everything after it.
    fn tag(&mut self, from: &'a str) -> Option<Tag<'a>> {
        let end = from.bytes().position(ends_name);
        let (name, after) = from.split_at(end.unwrap_or(from.len()));
        let mut attributes = Attributes::new(after);
        attributes.by_ref().for_each(drop);
        let Attributes { left, closed } = attributes;
        self.rest = left.strip_prefix('>').unwrap_or("");
        let rest = &after[..after.len() - left.len()];
        let name = name.to_ascii_lowercase().replace('\0', "\u{fffd}");
        left.starts_with('>').then_some(Tag { name, rest, closed })
    }

    fn raw_text(&mut self, name: &str) -> &'a str {
        let end = match name {
            "plaintext" => None,
            "script" => script_end(self.rest),
            _ => end_tags(self.rest, name).next(),
        };
        let (text, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        text
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        if let Some(name) = self.raw.take() {
            let text = self.raw_text(name);
            if !text.is_empty() {
                return Some(Token::Text(lines(text).replace('\0', "\u{fffd}")));
            }
        }
        let mut text = String::new();
        loop {
            let at = self.rest.find('<').unwrap_or(self.rest.len());
            let (before, from) = self.rest.split_at(at);
            text.push_str(&decode(before, false));
            let after = from.get(1..).unwrap_or("");
            let first = after.bytes().next();
            // The end of a tag, a comment or a declaration starts here.
            let skipped = match first {
                Some(b'a'..=b'z' | b'A'..=b'Z' | b'!' | b'?') => true,
                Some(b'/') => after.len() > 1,
                _ => false,
            };
            if !skipped {
                // A `<` before anything else is text.
                let (own, rest) = from.split_at(from.len().min(1));
                text.push_str(own);
                self.rest = rest;
                if from.is_empty() {
                    return (!text.is_empty()).then_some(Token::Text(text));
                }
                continue;
            }
            if !text.is_empty() {
                self.rest = from;
                return Some(Token::Text(text));
            }
            match after.strip_prefix('/') {
                Some(name) if name.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                    if let Some(tag) = self.tag(name) {
                        return Some(Token::End(tag));
                    }
                }
                None if !after.starts_with(['!', '?']) => {
                    if let Some(tag) = self.tag(after) {
                        self.raw = RAW.into_iter().find(|name| *name == tag.name);
                        return Some(Token::Start(tag));
                    }
                }
                _ => self.rest = &after[comment(after, self.foreign)..],
            }
        }
    }
}

/// The elements whose content holds no tags.
const RAW: [&str; 10] = [
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
];

fn space(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

fn ends_name(byte: u8) -> bool {
    space(byte) || matches!(byte, b'/' | b'>')
}

/// The length of a comment or a declaration after its `<`.
fn comment(from: &str, foreign: bool) -> usize {
    if foreign && from.starts_with("![CDATA[") {
        return from.find("]]>").map_or(from.len(), |at| at + 3);
    }
    let Some(text) = from.strip_prefix("!--") else {
        return from.find('>').map_or(from.len(), |at| at + 1);
    };
    // `<!-->` and `<!--->` are comments without text.
    for (short, length) in [(">", 4), ("->", 5)] {
        if text.starts_with(short) {
            return length;
        }
    }
    let mut at = 0;
    while let Some(found) = text[at..].find("--") {
        at += found;
        for end in ["-->", "--!>"] {
            if text[at..].starts_with(end) {
                return 3 + at + end.len();
            }
        }
        at += 1;
    }
    from.len()
}

/// The places of the end tags of one element.
fn end_tags<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let places = text.match_indices("</").map(|(at, _)| at);
    places.filter(move |&at| names(&text[at + 2..], name))
}

/// Whether a tag with this name starts here.
fn names(from: &str, name: &str) -> bool {
    let (from, name) = (from.as_bytes(), name.as_bytes());
    from.get(..name.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(name))
        && from.get(name.len()).is_some_and(|&byte| ends_name(byte))
}

/// The end tag of a `script`. Inside `<!--` and `-->`, a `<script>` and its
/// end tag belong to the text.
fn script_end(text: &str) -> Option<usize> {
    let (mut escaped, mut nested) = (false, false);
    let mut at = 0;
    loop {
        at += text[at..].find(['<', '-'])?;
        let from = &text[at..];
        if !escaped && from.starts_with("<!--") {
            // The dashes can also be those of the end.
            escaped = true;
            at += 1;
        } else if escaped && from.starts_with("-->") {
            (escaped, nested) = (false, false);
        } else if let Some(name) = from.strip_prefix("</") {
            if names(name, "script") {
                if !nested {
                    return Some(at);
                }
                nested = false;
            }
        } else if escaped && !nested && from.starts_with('<') {
            nested = names(&from[1..], "script");
        }
        at += 1;
    }
}

/// Reads the names and the raw values of a tag's attributes.
struct Attributes<'a> {
    /// At the end this starts with the `>` of the tag, or is empty.
    left: &'a str,
    /// Whether the last thing read is a `/` that belongs to no value.
    closed: bool,
}

impl<'a> Attributes<'a> {
    fn new(left: &'a str) -> Self {
        Self {
            left,
            closed: false,
        }
    }
}

impl<'a> Iterator for Attributes<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        const SPACE: [char; 5] = ['\t', '\n', '\x0c', '\r', ' '];
        let skip = |text: &'a str| text.trim_start_matches(SPACE);
        let from = self
            .left
            .trim_start_matches(|c| c == '/' || SPACE.contains(&c));
        self.closed = self.left[..self.left.len() - from.len()].ends_with('/');
        self.left = from;
        if from.is_empty() || from.starts_with('>') {
            return None;
        }
        // A name can start with `=`.
        let end = |byte: u8| space(byte) || matches!(byte, b'/' | b'>' | b'=');
        let bytes = from.as_bytes();
        let length = bytes[1..].iter().position(|&byte| end(byte));
        // The first character can take more than one byte, none of them an end.
        let (name, rest) = from.split_at(length.map_or(bytes.len(), |at| at + 1));
        let Some(value) = skip(rest).strip_prefix('=').map(skip) else {
            self.left = rest;
            return Some((name, ""));
        };
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (value, rest) = match quote {
            // Without its closing quote the value never ends, nor does the tag.
            Some(quote) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
            None => {
                let end = value.bytes().position(|byte| space(byte) || byte == b'>');
                value.split_at(end.unwrap_or(value.len()))
            }
        };
        self.left = rest;
        Some((name, value))
    }
}

/// Gives every line break as `\n`.
fn lines(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Replaces the line breaks and the character references of a text or an
/// attribute's value.
fn decode(text: &str, attribute: bool) -> Cow<'_, str> {
    let text = lines(text);
    if !text.contains('&') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = &*text;
    while let Some((before, from)) = rest.split_once('&') {
        out.push_str(before);
        let length = match from.strip_prefix('#') {
            Some(number) => numeric(number, &mut out).map(|length| length + 1),
            None => named(from, attribute, &mut out),
        };
        if length.is_none() {
            out.push('&');
        }
        rest = &from[length.unwrap_or(0)..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Writes the character that a number names. Returns the length read.
fn numeric(from: &str, out: &mut String) -> Option<usize> {
    let (radix, start) = if from.starts_with(['x', 'X']) {
        (16, 1)
    } else {
        (10, 0)
    };
    let digits = from[start..]
        .bytes()
        .take_while(|byte| (*byte as char).is_digit(radix))
        .count();
    if digits == 0 {
        return None;
    }
    let end = start + digits;
    // A number too large to read names no character either.
    let digits = from[start..end].trim_start_matches('0');
    let code = u32::from_str_radix(digits, radix).unwrap_or(0);
    out.push(match code {
        0 => '\u{fffd}',
        0x80..=0x9f => WINDOWS_1252[code as usize - 0x80],
        code => char::from_u32(code).unwrap_or('\u{fffd}'),
    });
    Some(end + usize::from(from[end..].starts_with(';')))
}

/// What the numbers 128 to 159 stand for.
const WINDOWS_1252: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

/// Writes the characters of the longest name at the start of `from`. Returns
/// its length.
fn named(from: &str, attribute: bool, out: &mut String) -> Option<usize> {
    let letters = from
        .bytes()
        .take(LONGEST + 1)
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    let after = from.as_bytes().get(letters);
    let mut found = None;
    if after == Some(&b';') {
        found = lookup(&from[..letters]).map(|(_, codes)| (letters + 1, codes));
    }
    for length in (2..=letters.min(LONGEST_BARE)).rev() {
        if found.is_some() {
            break;
        }
        let next = from.as_bytes().get(length);
        // In the address `?a=1&copy=2` the name is a parameter's.
        let parameter = next.is_some_and(|&byte| byte == b'=' || byte.is_ascii_alphanumeric());
        found = lookup(&from[..length])
            .filter(|(bare, _)| *bare)
            .map(|(_, codes)| (length, codes));
        if found.is_some() && attribute && parameter {
            return None;
        }
    }
    let (length, codes) = found?;
    out.extend(
        codes
            .split(' ')
            .filter_map(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?)),
    );
    Some(length)
}

/// Whether a name counts without its `;`, and its characters.
fn lookup(name: &str) -> Option<(bool, &'static str)> {
    let (mut low, mut high) = (0, NAMES.len());
    while low < high {
        // The line that holds the middle.
        let middle = (low + high) / 2;
        let start = NAMES[..middle].rfind('\n').map_or(0, |at| at + 1);
        let end = middle + NAMES[middle..].find('\n')?;
        let line = &NAMES[start..end];
        let split = line.find([',', ';'])?;
        match name.cmp(&line[..split]) {
            std::cmp::Ordering::Less => high = start,
            std::cmp::Ordering::Greater => low = end + 1,
            std::cmp::Ordering::Equal => {
                return Some((line.as_bytes()[split] == b',', &line[split + 1..]));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use html5gum::{DefaultEmitter, Tokenizer};

    use super::*;

    const ASKED: [&str; 5] = ["a", "href", "hidden", "=", "x\u{e9}"];

    /// A start tag with the attributes that are asked for, an end tag, or a
    /// text up to the next tag.
    #[derive(Debug, PartialEq)]
    enum Item {
        Start(String, [Option<String>; ASKED.len()]),
        End(String),
        Text(String),
    }

    fn joined(items: impl Iterator<Item = Item>) -> Vec<Item> {
        let mut out: Vec<Item> = Vec::new();
        for item in items {
            match (out.last_mut(), item) {
                (Some(Item::Text(text)), Item::Text(more)) => text.push_str(&more),
                (_, item) => out.push(item),
            }
        }
        out
    }

    fn tokens(html: &str) -> Vec<Item> {
        joined(Tokens::new(html).map(|token| match token {
            Token::Start(tag) => {
                let values = ASKED.map(|name| tag.attribute(name));
                Item::Start(tag.name, values)
            }
            Token::End(tag) => Item::End(tag.name),
            Token::Text(text) => Item::Text(text),
        }))
    }

    fn expected(html: &str) -> Vec<Item> {
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        let mut emitter = DefaultEmitter::default();
        emitter.naively_switch_states(true);
        let tokens = Tokenizer::new_with_emitter(html, emitter);
        joined(tokens.filter_map(|token| match token.unwrap() {
            html5gum::Token::StartTag(tag) => {
                let value = |name: &str| tag.attributes.get(name.as_bytes());
                let values = ASKED.map(|name| value(name).map(|value| text(value)));
                Some(Item::Start(text(&tag.name), values))
            }
            html5gum::Token::EndTag(tag) => Some(Item::End(text(&tag.name))),
            html5gum::Token::String(value) => Some(Item::Text(text(&value))),
            _ => None,
        }))
    }

    #[test]
    fn random_markup_gives_the_tokens_of_the_standard() {
        let pieces = [
            "<",
            ">",
            "</",
            "/",
            "=",
            "\"",
            "'",
            " ",
            "\n",
            "\r",
            "\r\n",
            "\t",
            "\x0c",
            "\0",
            "!",
            "?",
            "-",
            "--",
            "<!--",
            "-->",
            "--!>",
            "<!",
            "<!DOCTYPE html PUBLIC \"",
            "<![CDATA[",
            "a",
            "A",
            "x\u{e9}",
            "\u{e9}",
            "\u{10348}",
            "href",
            "hidden",
            "script",
            "<script",
            "</script",
            "<script>",
            "</script>",
            "<style>",
            "</STYLE ",
            "<xmp>",
            "</xmp>",
            "<plaintext>",
            "<iframe>",
            "</iframe>",
            "&",
            "&amp;",
            "&amp",
            "&#",
            "&#x",
            "&#x80;",
            "&#128",
            "&#0;",
            "&#xd800;",
            "&#x110000;",
            "&#99999999999;",
            "&#0000000000065;",
            ";",
            "&copy",
            "&copy=",
            "&notin;",
            "&notit;",
            "1",
            "f",
            "X",
            "&fjlig;",
            "&CounterClockwiseContourIntegral;",
            "&CounterClockwiseContourIntegralx;",
            "<a ",
            "<b/",
            "</p",
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as usize % bound
        };
        for _ in 0..50_000 {
            let html: String = (0..=next(14)).map(|_| pieces[next(pieces.len())]).collect();
            assert_eq!(tokens(&html), expected(&html), "{html:?}");
        }
    }

    /// Work that grows with the square of the length would take minutes.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_megabyte_of_unfinished_markup_takes_linear_time() {
        let start = std::time::Instant::now();
        for (before, piece) in [
            ("", "<"),
            ("", "</"),
            ("", "<!--"),
            ("<!--", "--!"),
            ("", "<a b='"),
            ("", "<a b='>"),
            ("<a ", "b "),
            ("", "&a"),
            ("", "&aaaaaa;"),
            ("<a b='", "&copy"),
            ("<script>", "<!--</script"),
            ("<script><!--", "<script></script>"),
            ("<script><!--", "<"),
            ("<script>", "<!--"),
            ("<xmp>", "</xmp"),
        ] {
            let html = format!("{before}{}", piece.repeat((1 << 20) / piece.len()));
            for token in Tokens::new(&html) {
                if let Token::Start(tag) = token {
                    assert_eq!(tag.attribute("other"), None);
                }
            }
        }
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }

    #[test]
    fn every_name_gives_the_characters_of_the_standard() {
        assert_eq!(NAMES.lines().count(), 2125);
        for line in NAMES.lines() {
            let name = line.split([',', ';']).next().unwrap();
            let text = format!("&{name}; &{name} &{name}x; &x{name};");
            let tag = format!("<a href='&{name}' a='&{name};&{name}='>");
            for html in [text, tag] {
                assert_eq!(tokens(&html), expected(&html), "{html}");
            }
        }
    }
}
