//! Reads the tags and the text of HTML with the tokenizer of `html5gum`.
//! The caller says which elements stand in a drawing or a formula, because
//! that depends on the elements around them.

use std::{cell::Cell, collections::BTreeMap, rc::Rc};

use html5gum::{
    DefaultEmitter, Emitter, ForwardingEmitter, HtmlString, Spanned, State, StringReader,
    Token as Piece, Tokenizer,
};

#[derive(Debug, PartialEq)]
pub enum Token {
    Start(Tag),
    /// The name of an end tag in lower case.
    End(Vec<u8>),
    /// All text up to the next tag or comment.
    Text(String),
}

#[derive(Debug, PartialEq)]
pub struct Tag {
    /// In lower case.
    pub name: Vec<u8>,
    attributes: BTreeMap<HtmlString, Spanned<HtmlString, ()>>,
    /// Whether the tag ends in `/>`. HTML gives that a meaning only in a
    /// drawing or a formula.
    pub closed: bool,
}

impl Tag {
    /// The value of the first attribute with this name.
    pub fn attribute(&self, name: &str) -> Option<String> {
        let value = self.attributes.get(name.as_bytes())?;
        Some(String::from_utf8_lossy(value).into_owned())
    }
}

/// Tells the tokenizer when `<![CDATA[` starts a text.
struct Pieces {
    inner: DefaultEmitter,
    foreign: Rc<Cell<bool>>,
}

impl ForwardingEmitter for Pieces {
    type Token = Piece;

    fn inner(&mut self) -> &mut impl Emitter<Token = Piece> {
        &mut self.inner
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&mut self) -> bool {
        self.foreign.get()
    }
}

/// Reads the tokens of a text from its start to its end.
pub struct Tokens<'a> {
    pieces: Tokenizer<StringReader<'a>, Pieces>,
    foreign: Rc<Cell<bool>>,
    /// The tag after the text that was given last.
    tag: Option<Token>,
}

impl<'a> Tokens<'a> {
    /// Starts outside any element.
    pub fn new(html: &'a str) -> Self {
        let mut inner = DefaultEmitter::default();
        inner.naively_switch_states(true);
        let foreign = Rc::new(Cell::new(false));
        let pieces = Pieces {
            inner,
            foreign: foreign.clone(),
        };
        Self {
            pieces: Tokenizer::new_with_emitter(html, pieces),
            foreign,
            tag: None,
        }
    }

    /// Reads the content of the last start tag as markup. In a drawing, an
    /// element such as `title` has no raw text.
    pub fn no_raw_text(&mut self) {
        self.pieces.set_state(State::Data);
    }

    /// Says whether the next token is inside a drawing or a formula.
    pub fn set_foreign(&self, foreign: bool) {
        self.foreign.set(foreign);
    }
}

impl Iterator for Tokens<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        if let Some(tag) = self.tag.take() {
            return Some(tag);
        }
        let mut text = String::new();
        while let Some(Ok(piece)) = self.pieces.next() {
            let tag = match piece {
                Piece::String(value) => {
                    text.push_str(&String::from_utf8_lossy(&value));
                    continue;
                }
                Piece::StartTag(tag) => {
                    // `html5gum` knows the other elements of raw text.
                    if tag.name.0 == b"noframes" {
                        self.pieces.set_state(State::RawText);
                    }
                    Token::Start(Tag {
                        name: tag.name.0,
                        attributes: tag.attributes,
                        closed: tag.self_closing,
                    })
                }
                Piece::EndTag(tag) => Token::End(tag.name.0),
                Piece::Error(_) => continue,
                _ if text.is_empty() => continue,
                _ => break,
            };
            if text.is_empty() {
                return Some(tag);
            }
            self.tag = Some(tag);
            break;
        }
        (!text.is_empty()).then_some(Token::Text(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Work that grows with the square of the length would take hours, so this
    /// test would not end.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_megabyte_of_unfinished_markup_takes_linear_time() {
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
            let tokens = Tokens::new(&html);
            let other = |token| matches!(token, Token::Start(tag) if tag.attribute("c").is_some());
            assert!(!tokens.into_iter().any(other), "{piece}");
        }
    }

    #[test]
    fn raw_text_ends_with_the_end_tag_of_its_element() {
        for name in ["noembed", "noframes", "noscript", "script", "style", "xmp"] {
            let html = format!("<{name}><a></b></{name}x></{name}><i>");
            let tokens: Vec<_> = Tokens::new(&html).skip(1).collect();
            let text = Token::Text(format!("<a></b></{name}x>"));
            assert_eq!(tokens[..2], [text, Token::End(name.into())], "{name}");
            assert!(matches!(&tokens[2], Token::Start(tag) if tag.name == b"i"));
        }
    }

    /// A drawing changes how its elements and `<![CDATA[` are read.
    #[test]
    fn a_drawing_has_markup_in_a_title_and_text_in_a_cdata_section() {
        let read = |foreign: bool| {
            let mut tokens = Tokens::new("<title><b></title><![CDATA[a<b]]>c");
            let mut out = vec![];
            while let Some(token) = tokens.next() {
                if foreign && matches!(token, Token::Start(_)) {
                    tokens.no_raw_text();
                }
                tokens.set_foreign(foreign);
                out.push(match token {
                    Token::Start(tag) => format!("<{}>", String::from_utf8(tag.name).unwrap()),
                    Token::End(name) => format!("</{}>", String::from_utf8(name).unwrap()),
                    Token::Text(text) => text,
                });
            }
            out
        };
        assert_eq!(read(false), ["<title>", "<b>", "</title>", "c"]);
        assert_eq!(read(true), ["<title>", "<b>", "</title>", "a<bc"]);
    }
}
