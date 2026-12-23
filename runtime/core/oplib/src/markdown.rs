//! Converts the visible content of HTML to Markdown.
//!
//! One pass over the tokens keeps a short list of open elements in place of a
//! document tree. Every token costs a bounded number of steps, and every part
//! of the input is written at most once.

use std::fmt::Write;

use super::{
    Fault, Fuel,
    html::{Tag, Token, Tokens},
    text::{MAX_STRING_UNITS, Text},
};

/// Elements that are followed. A deeper element keeps its text and has no
/// formatting of its own.
const DEPTH: usize = 256;
/// Quotes and list items that indent a line.
const INDENTS: usize = 16;

/// Converts a document or a fragment. An unpaired surrogate becomes U+FFFD.
pub fn from_html(html: &Text, fuel: &mut Fuel) -> Result<Text, Fault> {
    fuel.charge(html.index_key().len() as u64 * 2)?;
    let source = String::from_utf16_lossy(&html.to_utf16());
    let markdown = convert(&source, MAX_STRING_UNITS).ok_or(Fault::Range)?;
    fuel.charge(markdown.len() as u64)?;
    Ok(Text::from(markdown.as_str()))
}

/// Returns `None` when the result is longer than `limit` UTF-16 units.
fn convert(html: &str, limit: usize) -> Option<String> {
    let mut writer = Writer::new(limit);
    for token in Tokens::new(html) {
        match token {
            Token::Start(tag) => writer.start(&tag),
            Token::End(tag) => writer.end(tag.name.as_bytes()),
            Token::Text(text) => writer.text(&text),
        }
        if writer.full() {
            return None;
        }
    }
    writer.close(0);
    writer.flush();
    (!writer.full()).then_some(writer.out)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Inline,
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    /// Ends the paragraph before it and its own.
    Block,
    Heading(usize),
    Pre,
    Quote,
    List,
    Item,
    Table,
    Row,
    Cell,
    /// Neither the element nor what it holds is shown.
    Hidden,
}

impl Kind {
    /// Whether the element stands within a line of text.
    fn inline(self) -> bool {
        matches!(
            self,
            Self::Inline
                | Self::Bold
                | Self::Italic
                | Self::Strike
                | Self::Code
                | Self::Link
                | Self::Hidden
        )
    }
}

fn kind(name: &[u8]) -> Kind {
    use Kind::*;
    match name {
        b"b" | b"strong" => Bold,
        b"i" | b"em" | b"cite" | b"dfn" | b"var" => Italic,
        b"s" | b"strike" | b"del" => Strike,
        b"code" | b"kbd" | b"samp" | b"tt" => Code,
        b"a" => Link,
        [b'h', level @ b'1'..=b'6'] => Heading((level - b'0').into()),
        b"pre" | b"listing" | b"xmp" | b"plaintext" => Pre,
        b"blockquote" => Quote,
        b"ul" | b"ol" | b"menu" | b"dir" => List,
        b"li" => Item,
        b"table" => Table,
        b"tr" => Row,
        b"td" | b"th" => Cell,
        b"address" | b"article" | b"aside" | b"body" | b"caption" | b"center" | b"dd"
        | b"details" | b"dialog" | b"div" | b"dl" | b"dt" | b"fieldset" | b"figcaption"
        | b"figure" | b"footer" | b"form" | b"header" | b"hgroup" | b"html" | b"legend"
        | b"main" | b"nav" | b"p" | b"search" | b"section" | b"summary" | b"tbody" | b"tfoot"
        | b"thead" => Block,
        b"annotation" | b"annotation-xml" | b"audio" | b"canvas" | b"datalist" | b"iframe"
        | b"noembed" | b"noframes" | b"noscript" | b"object" | b"rp" | b"script" | b"select"
        | b"style" | b"svg" | b"template" | b"textarea" | b"title" | b"video" => Hidden,
        _ => Inline,
    }
}

/// An element without content has no end tag.
fn void(name: &[u8]) -> bool {
    matches!(
        name,
        b"area"
            | b"base"
            | b"basefont"
            | b"bgsound"
            | b"br"
            | b"col"
            | b"embed"
            | b"frame"
            | b"hr"
            | b"img"
            | b"input"
            | b"keygen"
            | b"link"
            | b"meta"
            | b"param"
            | b"source"
            | b"track"
            | b"wbr"
    )
}

struct Open {
    name: Vec<u8>,
    kind: Kind,
    /// Whether the element opened one of `Writer::indents`.
    indents: bool,
}

/// What precedes each line of a block.
enum Indent {
    Quote,
    /// The marker is written once and later lines are indented by its width.
    Item {
        marker: String,
        written: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Link,
    Bold,
    Italic,
    Strike,
}

impl Mark {
    fn text(self) -> &'static str {
        match self {
            Self::Link => "[",
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
        }
    }
}

const MARKS: [Mark; 4] = [Mark::Link, Mark::Bold, Mark::Italic, Mark::Strike];

#[derive(Default)]
struct Marks {
    bold: usize,
    italic: usize,
    strike: usize,
    code: usize,
    pre: usize,
    hidden: usize,
}

struct Table {
    /// The rows are written as a Markdown table, because the first cell is a
    /// header. Other tables are mostly page layout, and each cell is a block.
    grid: Option<bool>,
    /// Finished lines.
    lines: String,
    /// The number of cells in the header, once it is written.
    columns: Option<usize>,
    /// The finished cells of the row, and their number.
    row: String,
    cells: usize,
}

struct Writer {
    out: String,
    units: usize,
    limit: usize,

    open: Vec<Open>,
    paragraphs: usize,
    /// Elements inside the deepest one that is followed.
    deeper: usize,
    /// The number of them at which hidden content began.
    deeper_hidden: Option<usize>,

    marks: Marks,
    indents: Vec<Indent>,
    /// The indents that the last written block shares with the next one.
    shared: usize,
    /// The number of indents of the last written block.
    last: usize,
    /// Whether the last written block belongs to a list item.
    listed: bool,
    /// The next number of each open list, or none for a list of bullets.
    lists: Vec<Option<u32>>,
    tables: Vec<Table>,
    /// Each open link, with its destination until the first text uses it.
    links: Vec<(usize, Option<String>)>,
    link_count: usize,

    /// The current paragraph, with the marks that are open in it.
    line: String,
    opened: Vec<Mark>,
    /// The link that is open in the line.
    linked: usize,
    destination: String,
    code: String,
    /// Whether the element of `code` has ended.
    code_ended: bool,
    pre: String,
    language: String,
    space: bool,
    breaks: usize,
}

impl Writer {
    fn new(limit: usize) -> Self {
        Self {
            out: String::new(),
            units: 0,
            limit,
            open: Vec::new(),
            paragraphs: 0,
            deeper: 0,
            deeper_hidden: None,
            marks: Marks::default(),
            indents: Vec::new(),
            shared: 0,
            last: 0,
            listed: false,
            lists: Vec::new(),
            tables: Vec::new(),
            links: Vec::new(),
            link_count: 0,
            line: String::new(),
            opened: Vec::new(),
            linked: 0,
            destination: String::new(),
            code: String::new(),
            code_ended: false,
            pre: String::new(),
            language: String::new(),
            space: false,
            breaks: 0,
        }
    }

    fn full(&self) -> bool {
        self.units > self.limit
    }

    fn hidden(&self) -> bool {
        self.marks.hidden > 0 || self.deeper_hidden.is_some()
    }

    fn grid(&self) -> bool {
        self.tables.iter().any(|t| t.grid == Some(true))
    }

    fn heading(&self) -> Option<usize> {
        self.open.iter().rev().find_map(|open| match open.kind {
            Kind::Heading(level) => Some(level),
            _ => None,
        })
    }

    // Elements

    fn start(&mut self, tag: &Tag) {
        let name = tag.name.as_bytes();
        let attribute = |name: &str| tag.attribute(name);
        if void(name) {
            if !self.hidden() {
                self.void(name, attribute);
            }
            return;
        }
        let mut kind = kind(name);
        if attribute("hidden").is_some() || attribute("style").is_some_and(|s| concealed(&s)) {
            kind = Kind::Hidden;
        }
        self.implied_ends(name);
        if self.open.len() == DEPTH {
            self.deeper += 1;
            if kind == Kind::Hidden {
                self.deeper_hidden.get_or_insert(self.deeper);
            }
            return;
        }
        let mut open = Open {
            name: name.to_vec(),
            kind,
            indents: false,
        };
        if self.marks.pre > 0 && !matches!(kind, Kind::Hidden | Kind::Pre) {
            // Only the text and its lines matter inside preformatted text.
            if !kind.inline() {
                self.pre_line();
            }
            if self.language.is_empty() {
                self.language = attribute("class").map(language).unwrap_or_default();
            }
            open.kind = Kind::Inline;
            self.push(open);
            return;
        }
        match kind {
            Kind::Inline | Kind::Bold | Kind::Italic | Kind::Strike | Kind::Code | Kind::Hidden => {
            }
            Kind::Link => {
                self.link_count += 1;
                let url = attribute("href").and_then(|url| destination(&url));
                self.links.push((self.link_count, url));
            }
            Kind::Pre => {
                self.boundary();
                if self.marks.pre == 0 {
                    self.language = attribute("class").map(language).unwrap_or_default();
                }
            }
            Kind::Table => {
                self.boundary();
                self.tables.push(Table {
                    grid: None,
                    lines: String::new(),
                    columns: None,
                    row: String::new(),
                    cells: 0,
                });
            }
            Kind::Cell => {
                self.boundary();
                let nested = self.tables.len() > 1 && self.grid();
                if let Some(table) = self.tables.last_mut() {
                    table.grid.get_or_insert(name == b"th" && !nested);
                }
            }
            _ => self.boundary(),
        }
        self.count(kind, 1);
        if !self.grid() && !self.hidden() {
            let indent = match kind {
                Kind::Quote => Some(Indent::Quote),
                Kind::Item => Some(Indent::Item {
                    marker: self.marker(attribute("value")),
                    written: false,
                }),
                _ => None,
            };
            if let Some(indent) = indent.filter(|_| self.indents.len() < INDENTS) {
                self.indents.push(indent);
                open.indents = true;
            }
        }
        if kind == Kind::List {
            let start = attribute("start").and_then(number).unwrap_or(1);
            self.lists.push((name == b"ol").then_some(start));
        }
        self.push(open);
    }

    fn push(&mut self, open: Open) {
        self.paragraphs += usize::from(open.name == b"p");
        self.open.push(open);
    }

    fn marker(&mut self, value: Option<String>) -> String {
        let Some(Some(next)) = self.lists.last_mut() else {
            return "- ".into();
        };
        let current = value.and_then(number).unwrap_or(*next);
        *next = (current + 1).min(999_999_999);
        format!("{current}. ")
    }

    fn count(&mut self, kind: Kind, by: isize) {
        let marks = &mut self.marks;
        let count = match kind {
            Kind::Bold => &mut marks.bold,
            Kind::Italic => &mut marks.italic,
            Kind::Strike => &mut marks.strike,
            Kind::Code => &mut marks.code,
            Kind::Pre => &mut marks.pre,
            Kind::Hidden => &mut marks.hidden,
            _ => return,
        };
        *count = count.saturating_add_signed(by);
    }

    /// The end tags that HTML allows an author to leave out.
    fn implied_ends(&mut self, name: &[u8]) {
        let (closes, until): (&[&[u8]], &[&[u8]]) = match name {
            b"li" => (&[b"li"], &[b"ul", b"ol", b"menu", b"dir"]),
            b"dt" | b"dd" => (&[b"dt", b"dd"], &[b"dl"]),
            b"td" | b"th" => (&[b"td", b"th", b"caption"], &[b"tr", b"table"]),
            b"tr" => (&[b"tr", b"caption"], &[b"table"]),
            b"thead" | b"tbody" | b"tfoot" => (
                &[b"thead", b"tbody", b"tfoot", b"tr", b"caption"],
                &[b"table"],
            ),
            b"a" => (&[b"a"], &[]),
            _ => (&[], &[]),
        };
        if let Some(at) = self.find(closes, until) {
            if name == b"a" {
                self.remove(at);
            } else {
                self.close(at);
            }
        }
        if self.paragraphs > 0
            && !kind(name).inline()
            && let Some(at) = self.find(&[b"p"], &[b"button"])
        {
            self.close(at);
        }
    }

    /// The nearest open element with one of the names. The search ends at a
    /// name of `until`, and at a table unless it looks for a part of one.
    fn find(&self, names: &[&[u8]], until: &[&[u8]]) -> Option<usize> {
        let first = *names.first()?;
        let part = matches!(kind(first), Kind::Table | Kind::Row | Kind::Cell)
            || matches!(first, b"thead" | b"tbody" | b"tfoot" | b"caption");
        for (at, open) in self.open.iter().enumerate().rev() {
            let name = open.name.as_slice();
            if names.contains(&name) {
                // Of nested parts of one table, the outermost one ends.
                if part && names.len() > 1 {
                    let start = self.open[..at]
                        .iter()
                        .rposition(|open| until.contains(&open.name.as_slice()))
                        .map_or(0, |at| at + 1);
                    let outer = self.open[start..at]
                        .iter()
                        .position(|open| names.contains(&open.name.as_slice()));
                    return Some(outer.map_or(at, |outer| start + outer));
                }
                return Some(at);
            }
            if until.contains(&name)
                || (!part && matches!(name, b"td" | b"th" | b"table" | b"caption"))
                || (part && name == b"table")
            {
                return None;
            }
        }
        None
    }

    fn end(&mut self, name: &[u8]) {
        if name == b"br" {
            self.void(name, |_| None);
            return;
        }
        if void(name) {
            return;
        }
        if self.deeper > 0 {
            if self.deeper_hidden == Some(self.deeper) {
                self.deeper_hidden = None;
            }
            self.deeper -= 1;
            return;
        }
        let Some(at) = self.find(&[name], &[]) else {
            if name == b"p" && !self.hidden() {
                self.boundary();
            }
            return;
        };
        // The end of formatting leaves the blocks inside it open.
        if kind(name).inline() {
            self.remove(at);
        } else {
            self.close(at);
        }
    }

    /// Ends the open elements from this one on.
    fn close(&mut self, at: usize) {
        while self.open.len() > at {
            self.remove(self.open.len() - 1);
        }
        self.deeper = 0;
        self.deeper_hidden = None;
    }

    fn remove(&mut self, at: usize) {
        let kind = self.open[at].kind;
        match kind {
            Kind::Inline | Kind::Bold | Kind::Italic | Kind::Strike | Kind::Hidden => {}
            Kind::Code => self.code_ended = true,
            Kind::Link => {
                self.links.pop();
            }
            Kind::Pre => {
                if self.marks.pre == 1 {
                    self.end_pre();
                }
            }
            Kind::Cell => self.end_cell(),
            Kind::Row => {
                self.boundary();
                self.end_row();
            }
            Kind::Table => {
                self.boundary();
                self.end_row();
                if let Some(table) = self.tables.pop() {
                    self.block(&table.lines);
                }
            }
            _ => self.boundary(),
        }
        self.count(kind, -1);
        if kind == Kind::List {
            self.lists.pop();
        }
        let open = self.open.remove(at);
        self.paragraphs -= usize::from(open.name == b"p");
        if open.indents {
            self.indents.pop();
            self.shared = self.shared.min(self.indents.len());
        }
    }

    fn void(&mut self, name: &[u8], attribute: impl Fn(&str) -> Option<String>) {
        match name {
            b"br" if self.marks.pre > 0 => self.pre.push('\n'),
            b"br" => self.breaks += 1,
            b"hr" if self.marks.pre > 0 => self.pre_line(),
            b"hr" => {
                if let Some(at) = self.find(&[b"p"], &[b"button"]) {
                    self.close(at);
                }
                self.boundary();
                if !self.grid() {
                    self.block("***");
                }
            }
            b"img" if self.marks.pre == 0 => {
                let size = |name| attribute(name).is_some_and(|s| matches!(s.trim(), "0" | "1"));
                if attribute("hidden").is_some()
                    || attribute("style").is_some_and(|s| concealed(&s))
                    || size("width")
                    || size("height")
                {
                    return;
                }
                let alt = attribute("alt").unwrap_or_default();
                let Some(url) = attribute("src").and_then(|url| destination(&url)) else {
                    self.text(&alt);
                    return;
                };
                self.sync('!');
                let mut text = String::new();
                for word in alt.split_ascii_whitespace() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    escape(&mut text, word, false, true);
                }
                write!(self.line, "![{text}]({url})").unwrap();
            }
            _ => {}
        }
    }

    // Text

    fn text(&mut self, text: &str) {
        if self.hidden() {
            return;
        }
        if self.marks.pre > 0 {
            let start = self.pre.len();
            self.pre.extend(
                text.chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t')),
            );
            if start == 0 && self.pre.starts_with('\n') {
                self.pre.remove(0);
            }
            return;
        }
        let mut rest = text;
        while !rest.is_empty() {
            let word = rest.trim_start_matches(char::is_whitespace);
            if word.len() < rest.len() {
                self.space = true;
            }
            let end = word.find(char::is_whitespace).unwrap_or(word.len());
            let (word, after) = word.split_at(end);
            rest = after;
            let Some(next) = word.chars().find(|c| !c.is_control()) else {
                continue;
            };
            if self.marks.code == 0 {
                self.sync(next);
                let first = self.line.is_empty() || self.line.ends_with('\n');
                escape(&mut self.line, word, first, rest.is_empty());
                continue;
            }
            let same = !self.code.is_empty()
                && (!self.space || !self.code_ended)
                && self.breaks == 0
                && self.kept_marks() == self.opened.len()
                && self.new_marks().next().is_none();
            if !same {
                self.sync('`');
            } else if self.space {
                self.code.push(' ');
            }
            self.space = false;
            self.code_ended = false;
            self.code.extend(word.chars().filter(|c| !c.is_control()));
        }
    }

    fn wants(&self, mark: Mark) -> bool {
        match mark {
            Mark::Link => self.links.last().is_some_and(|(id, _)| *id == self.linked),
            Mark::Bold => self.marks.bold > 0,
            Mark::Italic => self.marks.italic > 0,
            Mark::Strike => self.marks.strike > 0,
        }
    }

    /// The number of open marks that continue.
    fn kept_marks(&self) -> usize {
        self.opened
            .iter()
            .position(|mark| !self.wants(*mark))
            .unwrap_or(self.opened.len())
    }

    /// The marks that begin at the next word. A link begins once.
    fn new_marks(&self) -> impl Iterator<Item = Mark> {
        let kept = &self.opened[..self.kept_marks()];
        MARKS.into_iter().filter(move |mark| match mark {
            Mark::Link => self.links.last().is_some_and(|(_, url)| url.is_some()),
            _ => self.wants(*mark) && !kept.contains(mark),
        })
    }

    /// Writes what stands between the text so far and a word that begins with
    /// `next`: the end of marks, a space or line break, and new marks.
    fn sync(&mut self, next: char) {
        if self.breaks > 1 && !self.grid() {
            self.flush();
        }
        self.end_code();
        let before = self.line.chars().next_back();
        let start = self.line.len();
        self.end_marks(self.kept_marks());
        let new: Vec<_> = self.new_marks().collect();
        let open: String = new.iter().map(|mark| mark.text()).collect();
        if let Some(before) = before {
            if self.breaks > 0 && !self.grid() && self.heading().is_none() {
                self.line.push_str("\\\n");
            } else if self.space
                || self.breaks > 0
                || !read_as_marks(before, &self.line[start..], &open, next)
            {
                self.line.push(' ');
            }
        }
        self.space = false;
        self.breaks = 0;
        self.line.push_str(&open);
        if new.contains(&Mark::Link)
            && let Some((id, Some(url))) = self.links.last_mut().map(|(id, url)| (*id, url.take()))
        {
            self.linked = id;
            self.destination = url;
        }
        self.opened.extend(new);
    }

    fn end_marks(&mut self, keep: usize) {
        for mark in self.opened.drain(keep..).rev() {
            if mark == Mark::Link {
                self.line.push_str("](");
                self.line.push_str(&std::mem::take(&mut self.destination));
                self.line.push(')');
            } else {
                self.line.push_str(mark.text());
            }
        }
    }

    fn end_code(&mut self) {
        let code = std::mem::take(&mut self.code);
        if code.is_empty() {
            return;
        }
        let fence = "`".repeat(ticks(&code) + 1);
        let pad = if code.starts_with('`') || code.ends_with('`') {
            " "
        } else {
            ""
        };
        write!(self.line, "{fence}{pad}{code}{pad}{fence}").unwrap();
    }

    // Blocks

    /// The end of a paragraph, or a space where only one line is possible.
    fn boundary(&mut self) {
        if self.grid() {
            self.end_code();
            self.space = true;
        } else {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.end_code();
        self.end_marks(0);
        self.space = false;
        self.breaks = 0;
        let mut line = std::mem::take(&mut self.line);
        if line.is_empty() {
            return;
        }
        if let Some(level) = self.heading() {
            // A trailing `#` would be read as part of the heading's form.
            let at = line.trim_end_matches('#').len();
            if at < line.len() && line[..at].ends_with(' ') {
                line.insert(at, '\\');
            }
            line.insert_str(0, &format!("{} ", "#".repeat(level)));
        }
        self.block(&line);
    }

    fn pre_line(&mut self) {
        if !self.pre.is_empty() && !self.pre.ends_with('\n') {
            self.pre.push('\n');
        }
    }

    fn end_pre(&mut self) {
        let text = std::mem::take(&mut self.pre);
        let language = std::mem::take(&mut self.language);
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        if self.grid() {
            // A cell has one line.
            let pre = std::mem::take(&mut self.marks.pre);
            self.text(text);
            self.marks.pre = pre;
            return;
        }
        let fence = "`".repeat(ticks(text).max(2) + 1);
        self.block(&format!("{fence}{language}\n{text}\n{fence}"));
    }

    fn end_cell(&mut self) {
        self.end_code();
        let Some(table) = self.tables.last() else {
            self.flush();
            return;
        };
        if table.grid != Some(true) {
            self.boundary();
            return;
        }
        self.end_marks(0);
        self.space = false;
        self.breaks = 0;
        let line = std::mem::take(&mut self.line);
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        table.cells += 1;
        // A reader ignores the cells beyond the header, so the last one holds
        // the rest.
        if table.columns.is_none_or(|columns| table.cells <= columns) {
            table.row.push_str("| ");
        }
        let mut escaped = false;
        for c in line.chars() {
            if c == '|' && !escaped {
                table.row.push('\\');
            }
            escaped = c == '\\' && !escaped;
            table.row.push(c);
        }
        table.row.push(' ');
    }

    fn end_row(&mut self) {
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        if table.cells == 0 {
            return;
        }
        if !table.lines.is_empty() {
            table.lines.push('\n');
        }
        table.lines.push_str(&std::mem::take(&mut table.row));
        table.lines.push('|');
        if table.columns.is_none() {
            table.columns = Some(table.cells);
            table.lines.push('\n');
            for _ in 0..table.cells {
                table.lines.push_str("| --- ");
            }
            table.lines.push('|');
        }
        table.cells = 0;
    }

    /// Writes one block with its quote marks and list markers.
    fn block(&mut self, text: &str) {
        if text.is_empty() || self.full() {
            return;
        }
        let start = self.out.len();
        if start > 0 {
            let marker = self
                .indents
                .iter()
                .enumerate()
                .find_map(|(at, indent)| match indent {
                    Indent::Item {
                        marker,
                        written: false,
                    } => Some((at, marker)),
                    _ => None,
                });
            // The first item of a list can follow the text of the item around
            // it only as a bullet or as number one.
            let tight = self.listed
                && marker.is_some_and(|(at, marker)| {
                    at < self.last || marker == "- " || marker == "1. "
                });
            self.out.push('\n');
            if !tight {
                let mut blank = String::new();
                for indent in &self.indents[..self.shared] {
                    match indent {
                        Indent::Quote => blank.push_str("> "),
                        Indent::Item { marker, .. } => {
                            blank.extend(marker.chars().map(|_| ' '));
                        }
                    }
                }
                self.out.push_str(blank.trim_end());
                self.out.push('\n');
            }
        }
        let mut first = String::new();
        let mut later = String::new();
        for indent in &mut self.indents {
            match indent {
                Indent::Quote => {
                    first.push_str("> ");
                    later.push_str("> ");
                }
                Indent::Item { marker, written } => {
                    let spaces = " ".repeat(marker.len());
                    first.push_str(if *written { &spaces } else { marker });
                    later.push_str(&spaces);
                    *written = true;
                }
            }
        }
        for (at, line) in text.split('\n').enumerate() {
            if at > 0 {
                self.out.push('\n');
            }
            let prefix = if at == 0 { &first } else { &later };
            if line.is_empty() {
                self.out.push_str(prefix.trim_end());
            } else {
                self.out.push_str(prefix);
                self.out.push_str(line);
            }
        }
        self.units += self.out[start..].encode_utf16().count();
        self.shared = self.indents.len();
        self.last = self.indents.len();
        self.listed = self
            .indents
            .iter()
            .any(|indent| matches!(indent, Indent::Item { .. }));
    }
}

fn number(text: String) -> Option<u32> {
    text.trim().parse().ok().filter(|n| *n <= 999_999_999)
}

fn concealed(style: &str) -> bool {
    style.split(';').any(|rule| {
        rule.split_once(':').is_some_and(|(name, value)| {
            let is = |text: &str, wanted: &str| text.trim().eq_ignore_ascii_case(wanted);
            let value = value.trim().split_ascii_whitespace().next().unwrap_or("");
            let value = value.split('!').next().unwrap_or("");
            (is(name, "display") && is(value, "none"))
                || (is(name, "visibility") && is(value, "hidden"))
        })
    })
}

/// The name of a programming language that a class states.
fn language(class: String) -> String {
    class
        .split_ascii_whitespace()
        .find_map(|name| {
            name.strip_prefix("language-")
                .or_else(|| name.strip_prefix("lang-"))
        })
        .filter(|name| {
            name.len() <= 32
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'_' | b'#'))
        })
        .unwrap_or_default()
        .into()
}

/// Whether Markdown reads these marks as marks without a space between them.
/// Marks do not end after punctuation, or begin before it, when they touch a
/// letter on their other side.
fn read_as_marks(before: char, ends: &str, begins: &str, next: char) -> bool {
    let text: Vec<char> = std::iter::once(before)
        .chain(ends.chars())
        .chain(begins.chars())
        .chain([next])
        .collect();
    let middle = 1 + ends.chars().count();
    let mut at = 1;
    while at < text.len() - 1 {
        let mark = text[at];
        let run = text[at..text.len() - 1]
            .iter()
            .take_while(|c| **c == mark)
            .count();
        if matches!(mark, '*' | '~') {
            let left = text[at - 1].is_alphanumeric();
            let right = text[at + run].is_alphanumeric();
            // A longer run that ends some marks and begins others is ambiguous.
            let both = at < middle && at + run > middle && run > 3;
            if both || (at < middle && !left && right) || (at + run > middle && left && !right) {
                return false;
            }
        }
        at += run;
    }
    true
}

/// The longest run of backticks.
fn ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// A link or image address without schemes that run code or hold the content
/// itself.
fn destination(url: &str) -> Option<String> {
    let url: String = url.trim().chars().filter(|c| !c.is_control()).collect();
    if url.is_empty() {
        return None;
    }
    if let Some(at) = url.find([':', '/', '?', '#'])
        && url[at..].starts_with(':')
        && !["http", "https", "mailto", "tel", "cid"]
            .iter()
            .any(|scheme| url[..at].eq_ignore_ascii_case(scheme))
    {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    for (at, c) in url.char_indices() {
        match c {
            ' ' | '(' | ')' | '<' | '>' | '\\' | '"' | '`' | '|' => {
                write!(out, "%{:02X}", c as u32).unwrap();
            }
            '&' if entity(&url[at + 1..], false) => out.push_str("\\&"),
            _ => out.push(c),
        }
    }
    Some(out)
}

/// Whether text after `&` would be read as a character reference.
fn entity(rest: &str, joined: bool) -> bool {
    let end = rest
        .bytes()
        .take(33)
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
        .count();
    rest.as_bytes().get(end).map_or(joined, |b| *b == b';')
}

/// Appends a word of text so that Markdown reads it as the same text.
/// `first` is true at the start of a line, and `joined` where other text can
/// follow without a space.
fn escape(out: &mut String, word: &str, first: bool, joined: bool) {
    let start = out.len();
    let mut chars = word.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c.is_control() {
            continue;
        }
        let next = chars.peek().map(|(_, c)| *c);
        let alone = first && out.len() == start;
        let special = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' | '~' => true,
            // A link can follow.
            '!' => joined && next.is_none(),
            '_' => {
                !(next.is_some_and(char::is_alphanumeric)
                    && out.chars().next_back().is_some_and(char::is_alphanumeric))
            }
            '&' => entity(&word[at + 1..], joined),
            '#' | '>' | '+' | '-' | '=' | '|' => alone,
            '.' | ')' if next.is_none() => {
                let digits = out
                    .bytes()
                    .rev()
                    .take(10)
                    .take_while(u8::is_ascii_digit)
                    .count();
                let before = out.len() - digits;
                (1..=9).contains(&digits) && (before == 0 || out[..before].ends_with('\n'))
            }
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn html_gives_the_markdown_of_the_vectors() {
        let vectors: Value = serde_json::from_str(include_str!("../vectors/html.json")).unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            let html = case["inputs"][0].as_str().unwrap();
            let markdown = from_html(&html.into(), &mut Fuel::new(1 << 20)).unwrap();
            assert_eq!(markdown, case["output"].as_str().unwrap().into(), "{html}");
        }
    }

    #[test]
    fn an_unpaired_surrogate_becomes_the_replacement_character() {
        let html = Text::from_utf16(&[0x61, 0xd800, 0x62]);
        let markdown = from_html(&html, &mut Fuel::new(100)).unwrap();
        assert_eq!(markdown, "a\u{fffd}b".into());
    }

    #[test]
    fn fuel_follows_the_input_and_the_output() {
        let used = |html: &str| {
            let mut fuel = Fuel::new(1 << 30);
            from_html(&html.into(), &mut fuel).unwrap();
            (1 << 30) - fuel.remaining()
        };
        assert_eq!(used(&"word ".repeat(1000)), 2 * 5000 + 4999);
        assert_eq!(used(&"<b></b>".repeat(1000)), 2 * 7000);
        let refused = from_html(&"word ".repeat(1000).as_str().into(), &mut Fuel::new(9999));
        assert_eq!(refused, Err(Fault::Fuel));
    }

    #[test]
    fn a_result_longer_than_a_text_is_refused() {
        let stars =
            |count: usize| from_html(&"*".repeat(count).as_str().into(), &mut Fuel::new(1 << 30));
        // Each star is escaped.
        let longest = MAX_STRING_UNITS / 2;
        assert_eq!(stars(longest).unwrap().to_utf16().len(), MAX_STRING_UNITS);
        assert_eq!(stars(longest + 1), Err(Fault::Range));
    }

    /// Each piece of markup is repeated far beyond the nesting that is
    /// followed. The size of the result stays within a fixed multiple.
    #[test]
    fn repeated_markup_neither_fails_nor_multiplies_the_output() {
        let long = format!("<a href=/{}>", "u".repeat(2000));
        for piece in [
            "<div>",
            "</div>",
            "<b>",
            "<b><i></b></i>",
            "<b>x<i>y</b>z</i>",
            "<p>x",
            "<ul><li>x",
            "<ol start=999999999><li>x",
            "<blockquote>x",
            "<blockquote><p>x</blockquote>",
            "<table><tr><th>x",
            "<table><tr><th>x</table>",
            "<th>x<tr>",
            "<h1>#",
            "<pre>`",
            "<pre>`</pre>",
            "<code>`</code>",
            "<a href=x>",
            "<div hidden>x",
            "x<br>",
            "<hr>",
            "<img src=x>",
            "&amp;",
            "<",
            "<!--",
            "<a b",
            "<script>",
            long.as_str(),
            "<p>x</p></a><a href=/y>",
        ] {
            let html = piece.repeat(20_000 / piece.len() + 1);
            let markdown = convert(&html, usize::MAX).unwrap();
            assert!(
                markdown.len() <= html.len() * 40,
                "{piece}: {}",
                markdown.len()
            );
        }
        // A link is written once, whatever it holds.
        let html = format!("{long}{}", "<p>x".repeat(1000));
        assert_eq!(convert(&html, usize::MAX).unwrap().matches("](").count(), 1);
        assert_eq!(convert(&"<li>x".repeat(100), 100), None);
    }

    /// Random markup always gives a result, and the same one each time.
    #[test]
    fn random_markup_gives_one_result() {
        let pieces = [
            "<b>",
            "</b>",
            "<i>",
            "</i>",
            "<a href=/u>",
            "</a>",
            "<p>",
            "</p>",
            "<div>",
            "</div>",
            "<ul>",
            "</ul>",
            "<ol start=7>",
            "</ol>",
            "<li>",
            "</li>",
            "<table>",
            "</table>",
            "<tr>",
            "<td>",
            "</td>",
            "<th>",
            "<pre>",
            "</pre>",
            "<code>",
            "</code>",
            "<br>",
            "<hr>",
            "<h2>",
            "</h2>",
            "<blockquote>",
            "</blockquote>",
            "<div hidden>",
            "<script>",
            "</script>",
            "<caption>",
            "<thead>",
            "word",
            " ",
            "#",
            "`",
            "*",
            "&lt;",
            "1.",
            "|",
            "\\",
            "é",
        ];
        let mut state = 0x9e37_79b9_u32;
        let mut next = |bound: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % bound
        };
        for _ in 0..3000 {
            let html: String = (0..next(60)).map(|_| pieces[next(pieces.len())]).collect();
            let markdown = convert(&html, usize::MAX).unwrap();
            assert_eq!(convert(&html, usize::MAX), Some(markdown), "{html}");
        }
    }
}
