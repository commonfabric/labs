//! Converts the visible content of HTML to Markdown.
//!
//! One pass over the tokens keeps a short list of open elements in place of a
//! document tree. Every token costs a bounded number of steps. Every part of
//! the input is written at most once, after at most `INDENTS` quote marks and
//! list markers for each of its lines.

use std::{borrow::Cow, fmt::Write, ops::Range};

use super::{
    Fault, Fuel,
    html::{Tag, Token, Tokens},
    text::{MAX_STRING_UNITS, Text},
};

/// Elements that are followed. A deeper element keeps its text and its lines,
/// and has no formatting of its own.
const DEPTH: usize = 256;
/// Quotes and list items that indent a line.
const INDENTS: usize = 16;
/// Columns that a cell can take from the row that it stands in or a later one.
const SPANS: usize = 64;

/// Converts a document or a fragment. An unpaired surrogate becomes U+FFFD.
/// One unit of fuel pays for each unit of the text, for each byte of the
/// result before it is written, and for 16 open elements that a tag compares.
pub fn from_html(html: &Text, fuel: &mut Fuel) -> Result<Text, Fault> {
    let units = html.to_utf16();
    fuel.charge(units.len() as u64)?;
    let source = String::from_utf16_lossy(&units);
    drop(units);
    let html = source.strip_prefix('\u{feff}').unwrap_or(&source);
    let markdown = convert(html, MAX_STRING_UNITS, fuel)?;
    Ok(Text::from(markdown.as_str()))
}

/// The result has at most `limit` UTF-16 units.
fn convert(html: &str, limit: usize, fuel: &mut Fuel) -> Result<String, Fault> {
    let mut writer = Writer::new(limit, fuel);
    let mut tokens = Tokens::new(html);
    while let Some(token) = tokens.next() {
        match token {
            Token::Start(tag) => {
                if writer.start(&tag) {
                    tokens.no_raw_text();
                }
            }
            Token::End(name) => writer.end(&name),
            Token::Text(text) => writer.text(&text),
        }
        tokens.set_foreign(writer.marks.foreign > 0);
        writer.fuel.charge(writer.steps / 16)?;
        writer.steps %= 16;
        if let Some(fault) = writer.fault {
            return Err(fault);
        }
    }
    writer.close(0);
    writer.flush();
    writer.fault.map_or(Ok(writer.out), Err)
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

/// The elements of HTML that end an open drawing or formula.
fn ends_drawing(name: &[u8]) -> bool {
    matches!(
        name,
        b"b" | b"big"
            | b"blockquote"
            | b"body"
            | b"br"
            | b"center"
            | b"code"
            | b"dd"
            | b"div"
            | b"dl"
            | b"dt"
            | b"em"
            | b"embed"
            | [b'h', b'1'..=b'6']
            | b"head"
            | b"hr"
            | b"i"
            | b"img"
            | b"li"
            | b"listing"
            | b"menu"
            | b"meta"
            | b"nobr"
            | b"ol"
            | b"p"
            | b"pre"
            | b"ruby"
            | b"s"
            | b"small"
            | b"span"
            | b"strong"
            | b"strike"
            | b"sub"
            | b"sup"
            | b"table"
            | b"tt"
            | b"u"
            | b"ul"
            | b"var"
    )
}

/// The elements of a drawing or a formula that hold HTML.
fn holds_html(name: &[u8]) -> bool {
    matches!(
        name,
        b"foreignobject"
            | b"desc"
            | b"title"
            | b"annotation-xml"
            | b"mi"
            | b"mo"
            | b"mn"
            | b"ms"
            | b"mtext"
    )
}

struct Open {
    name: Vec<u8>,
    kind: Kind,
    /// Whether the element opened one of `Writer::indents`.
    indents: bool,
    /// Whether an element in it belongs to a drawing or a formula.
    foreign: bool,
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

/// A mark that is open in the line.
struct Opened {
    mark: Mark,
    /// Where `_` can stand in place of its `*`, which is after anything but a
    /// letter.
    place: Option<usize>,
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
    /// Drawings and formulas.
    foreign: usize,
}

/// The markers `*` and `1)` in place of `-` and `1.` tell a list from one
/// that ends just before it.
#[derive(Clone, Copy, PartialEq)]
struct List {
    /// The next number, or none for bullets.
    next: Option<u32>,
    other: bool,
}

struct Table {
    /// The rows are written as a Markdown table, because the first cell is a
    /// header. Other tables are mostly page layout, and each cell is a block.
    grid: Option<bool>,
    /// The cells of the first row, until the row ends. They become blocks if
    /// the row turns out to be layout too.
    first: Vec<String>,
    /// Finished lines.
    lines: String,
    /// The number of cells in the header, once it is written.
    columns: Option<usize>,
    /// The finished cells of the row, and their number.
    row: String,
    cells: usize,
    /// For each column, the number of rows below that a cell above covers.
    spans: Vec<u32>,
    /// The columns and rows that the open cell takes.
    span: (u32, u32),
    /// Whether a cell has content.
    filled: bool,
}

impl Table {
    /// Writes an empty cell.
    fn skip(&mut self) {
        self.cells += 1;
        if self.columns.is_none_or(|columns| self.cells <= columns) {
            self.row.push_str("|  ");
        }
    }

    /// Writes an empty cell for each next column that a cell above covers.
    fn cover(&mut self) {
        while let Some(rows) = self.spans.get_mut(self.cells)
            && *rows > 0
        {
            *rows -= 1;
            self.skip();
        }
    }
}

struct Writer<'a> {
    out: String,
    units: usize,
    limit: usize,
    fuel: &'a mut Fuel,
    fault: Option<Fault>,

    open: Vec<Open>,
    paragraphs: usize,
    /// Open elements that were compared with a name and are not paid for.
    steps: u64,

    marks: Marks,
    indents: Vec<Indent>,
    /// The indents that the last written block shares with the next one.
    shared: usize,
    /// The number of indents of the last written block.
    last: usize,
    /// Whether the last written block belongs to a list item.
    listed: bool,
    lists: Vec<List>,
    /// The list that has ended since the last written block, and the number of
    /// lists around it.
    ended: Option<(usize, List)>,
    tables: Vec<Table>,
    /// Whether one of the tables is written as a Markdown table.
    grid: bool,
    /// The columns and rows of the open cell in that table.
    /// The levels of the open headings.
    headings: Vec<usize>,
    /// Each open link, with its destination until the first text uses it.
    links: Vec<(usize, Option<String>)>,
    link_count: usize,

    /// The current paragraph, with the marks that are open in it.
    line: String,
    opened: Vec<Opened>,
    /// Whether the line ends in an address that is not between `<` and `>`.
    /// Some readers take everything up to the next space as a part of it.
    bare: bool,
    /// The link that is open in the line.
    linked: usize,
    destination: String,
    code: String,
    /// Whether the element of `code` has ended.
    code_ended: bool,
    pre: String,
    /// Whether a preformatted text begins here. Its first line break does not
    /// count.
    pre_begins: bool,
    language: String,
    space: bool,
    breaks: usize,
}

impl<'a> Writer<'a> {
    fn new(limit: usize, fuel: &'a mut Fuel) -> Self {
        Self {
            out: String::new(),
            units: 0,
            limit,
            fuel,
            fault: None,
            open: Vec::new(),
            paragraphs: 0,
            steps: 0,
            marks: Marks::default(),
            indents: Vec::new(),
            shared: 0,
            last: 0,
            listed: false,
            lists: Vec::new(),
            ended: None,
            tables: Vec::new(),
            grid: false,
            headings: Vec::new(),
            links: Vec::new(),
            link_count: 0,
            line: String::new(),
            opened: Vec::new(),
            bare: false,
            linked: 0,
            destination: String::new(),
            code: String::new(),
            code_ended: false,
            pre: String::new(),
            pre_begins: false,
            language: String::new(),
            space: false,
            breaks: 0,
        }
    }

    fn hidden(&self) -> bool {
        self.marks.hidden > 0
    }

    /// Whether the next element belongs to a drawing or a formula.
    fn foreign(&self) -> bool {
        self.open.last().is_some_and(|open| open.foreign)
    }

    fn end_drawings(&mut self) {
        while self.foreign() {
            let drawing = |open: &Open| matches!(open.name.as_slice(), b"svg" | b"math");
            self.close(self.open.iter().rposition(drawing).unwrap_or(0));
        }
    }

    fn is_open(&self, mark: Mark) -> bool {
        self.opened.iter().any(|open| open.mark == mark)
    }

    // Elements

    /// Returns whether the element belongs to a drawing or a formula.
    fn start(&mut self, tag: &Tag) -> bool {
        let name = tag.name.as_slice();
        let attribute = |name: &str| tag.attribute(name);
        self.pre_begins = false;
        if ends_drawing(name) {
            self.end_drawings();
        }
        let foreign = self.foreign();
        if tag.closed && (foreign || matches!(name, b"svg" | b"math")) {
            return foreign;
        }
        let concealed = attribute("hidden").is_some()
            || attribute("style").is_some_and(|style| concealed(&style))
            || (name == b"dialog" && attribute("open").is_none());
        if void(name) {
            if name == b"hr" {
                self.end_paragraph();
            }
            if !concealed && !self.hidden() {
                self.void(name, attribute);
            }
            return foreign;
        }
        let mut kind = kind(name);
        if concealed {
            kind = Kind::Hidden;
        }
        if !foreign {
            self.implied_ends(name);
        }
        if kind != Kind::Hidden {
            if self.hidden() {
                kind = Kind::Inline;
            } else if self.marks.pre > 0 {
                // Only the text and its lines matter inside preformatted text.
                if self.language.is_empty() {
                    self.language = attribute("class").map(language).unwrap_or_default();
                }
                kind = if kind.inline() {
                    Kind::Inline
                } else {
                    Kind::Block
                };
            }
        }
        // A hidden element is always followed, so its content stays hidden, and
        // has as many levels of its own.
        let deep = if self.hidden() { 2 * DEPTH } else { DEPTH };
        if self.open.len() >= deep && (kind != Kind::Hidden || self.hidden()) {
            if !kind.inline() {
                self.boundary();
            }
            return foreign;
        }
        let mut open = Open {
            name: name.to_vec(),
            kind,
            indents: false,
            foreign: matches!(name, b"svg" | b"math") || foreign && !holds_html(name),
        };
        if matches!(
            kind,
            Kind::Table | Kind::Heading(_) | Kind::List | Kind::Item | Kind::Quote | Kind::Pre
        ) {
            self.lay_out();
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
                self.language = attribute("class").map(language).unwrap_or_default();
                self.pre_begins = true;
            }
            Kind::Table => {
                self.boundary();
                self.tables.push(Table {
                    grid: None,
                    first: Vec::new(),
                    lines: String::new(),
                    columns: None,
                    row: String::new(),
                    cells: 0,
                    spans: Vec::new(),
                    span: (1, 1),
                    filled: false,
                });
            }
            Kind::Cell => {
                self.boundary();
                if let Some(table) = self.tables.last_mut() {
                    let span = |name| attribute(name).and_then(number).unwrap_or(1);
                    table.span = (span("colspan"), span("rowspan"));
                    if table.grid.is_none() {
                        let grid = name == b"th" && !self.grid;
                        table.grid = Some(grid);
                        self.grid |= grid;
                    }
                }
            }
            _ => self.boundary(),
        }
        self.count(kind, 1);
        if !self.grid {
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
            let next = (name == b"ol").then_some(start);
            let other = self.ended.is_some_and(|(around, list)| {
                around == self.lists.len() && list.next.is_some() == next.is_some() && !list.other
            });
            self.lists.push(List { next, other });
        }
        if let Kind::Heading(level) = kind {
            self.headings.push(level);
        }
        self.paragraphs += usize::from(name == b"p");
        self.marks.foreign += usize::from(matches!(name, b"svg" | b"math"));
        self.open.push(open);
        foreign
    }

    fn marker(&mut self, value: Option<String>) -> String {
        let Some(list) = self.lists.last_mut() else {
            return "- ".into();
        };
        let Some(next) = &mut list.next else {
            return if list.other { "* " } else { "- " }.into();
        };
        let current = value.and_then(number).unwrap_or(*next);
        *next = (current + 1).min(999_999_999);
        format!("{current}{} ", if list.other { ')' } else { '.' })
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
            b"select" => (&[b"select"], &[]),
            b"option" => (&[b"option"], &[b"select", b"datalist"]),
            b"optgroup" => (&[b"optgroup", b"option"], &[b"select", b"datalist"]),
            b"rp" | b"rt" => (&[b"rp", b"rt"], &[b"ruby"]),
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
        let heading = |name: &[u8]| matches!(kind(name), Kind::Heading(_));
        if heading(name) && self.open.last().is_some_and(|open| heading(&open.name)) {
            self.close(self.open.len() - 1);
        }
    }

    /// The nearest open element with one of the names. The search ends at a
    /// name of `until`, at a table unless it looks for a part of one, and at an
    /// element whose content cannot end what is around it.
    fn find(&mut self, names: &[&[u8]], until: &[&[u8]]) -> Option<usize> {
        let first = *names.first()?;
        let part = matches!(kind(first), Kind::Table | Kind::Row | Kind::Cell)
            || matches!(
                first,
                b"thead" | b"tbody" | b"tfoot" | b"caption" | b"optgroup"
            );
        for (at, open) in self.open.iter().enumerate().rev() {
            self.steps += 1;
            let name = open.name.as_slice();
            if names.contains(&name) {
                // Of nested parts of one table, the outermost one ends.
                if part && names.len() > 1 {
                    self.steps += at as u64;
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
            let ends = match name {
                b"template" | b"noscript" => true,
                b"td" | b"th" | b"caption" | b"select" | b"object" => !part,
                b"table" => true,
                _ => false,
            };
            if ends || until.contains(&name) {
                return None;
            }
        }
        None
    }

    fn end(&mut self, name: &[u8]) {
        self.pre_begins = false;
        if matches!(name, b"br" | b"p") {
            self.end_drawings();
        }
        if name == b"br" && !self.hidden() {
            self.void(name, |_| None);
        }
        if void(name) {
            return;
        }
        if name == b"ruby"
            && let Some(at) = self.find(&[b"rp", b"rt"], &[b"ruby"])
        {
            self.close(at);
        }
        // The end of one heading ends any other.
        const HEADINGS: [&[u8]; 6] = [b"h1", b"h2", b"h3", b"h4", b"h5", b"h6"];
        let names = if HEADINGS.contains(&name) {
            &HEADINGS[..]
        } else {
            &[name]
        };
        let found = if matches!(name, b"template" | b"noscript" | b"select") {
            // Whatever is open inside ends too, also the parts of a table.
            self.steps += self.open.len() as u64;
            let ends = |open: &Open| open.name == name || open.name == b"template";
            let at = self.open.iter().rposition(ends);
            at.filter(|at| self.open[*at].name == name)
        } else {
            self.find(names, &[])
        };
        let Some(at) = found else {
            if name == b"p" && !self.hidden() {
                self.boundary();
            }
            return;
        };
        let shown = self.open[at].kind != Kind::Hidden;
        if shown && !kind(name).inline() {
            self.close(at);
            return;
        }
        let mut blocks = false;
        if self.hidden() {
            self.steps += (self.open.len() - at) as u64;
            let mut inside = self.open[at + 1..].iter();
            blocks = inside.any(|open| !kind(&open.name).inline());
        }
        if shown {
            // The end of formatting leaves the blocks inside it open. Without
            // one, it ends an element such as a hidden `span` inside it.
            if self.hidden() && !blocks {
                for inner in (at + 1..self.open.len()).rev() {
                    if kind(&self.open[inner].name) == Kind::Inline {
                        self.remove(inner);
                    }
                }
            }
            self.remove(at);
        } else if kind(name) != Kind::Inline || !blocks {
            // A `span` does not end while a block inside it is open.
            self.close(at);
        }
    }

    /// Ends the open elements from this one on.
    fn close(&mut self, at: usize) {
        while self.open.len() > at {
            self.remove(self.open.len() - 1);
        }
    }

    fn remove(&mut self, at: usize) {
        let kind = self.open[at].kind;
        match kind {
            Kind::Inline | Kind::Bold | Kind::Italic | Kind::Strike | Kind::Hidden => {}
            Kind::Code => self.code_ended = true,
            Kind::Link => {
                self.links.pop();
            }
            Kind::Pre => self.end_pre(),
            Kind::Cell => self.end_cell(),
            Kind::Row => {
                self.boundary();
                self.end_row();
            }
            Kind::Table => {
                self.boundary();
                self.end_row();
                if let Some(table) = self.tables.pop()
                    && table.grid == Some(true)
                {
                    self.grid = false;
                    if table.filled {
                        self.block(&table.lines);
                    }
                }
                // Text between the cells follows the table.
                if !self.grid {
                    self.flush();
                }
            }
            _ => self.boundary(),
        }
        self.count(kind, -1);
        match kind {
            Kind::List => self.ended = self.lists.pop().map(|list| (self.lists.len(), list)),
            Kind::Heading(_) => drop(self.headings.pop()),
            _ => {}
        }
        let open = self.open.remove(at);
        self.paragraphs -= usize::from(open.name == b"p");
        self.marks.foreign -= usize::from(matches!(open.name.as_slice(), b"svg" | b"math"));
        if open.indents {
            self.indents.pop();
            self.shared = self.shared.min(self.indents.len());
        }
    }

    /// A rule ends an open paragraph, also when it is hidden.
    fn end_paragraph(&mut self) {
        if self.marks.pre == 0
            && let Some(at) = self.find(&[b"p"], &[b"button"])
        {
            self.close(at);
        }
    }

    fn void(&mut self, name: &[u8], attribute: impl Fn(&str) -> Option<String>) {
        match name {
            b"br" if self.marks.pre > 0 => self.pre.push('\n'),
            b"br" => self.breaks += 1,
            b"hr" if self.marks.pre > 0 => self.pre_line(),
            b"hr" => {
                self.boundary();
                if !self.grid {
                    // `* ***` is one rule, not a rule in an item.
                    let star = self.indents.iter().any(|indent| {
                        matches!(indent, Indent::Item { marker, written: false } if marker == "* ")
                    });
                    self.block(if star { "---" } else { "***" });
                }
            }
            b"img" => {
                let size = |name| {
                    attribute(name)
                        .is_some_and(|s| matches!(s.trim().trim_end_matches("px"), "0" | "1"))
                };
                if size("width") || size("height") {
                    return;
                }
                let alt = attribute("alt").unwrap_or_default();
                let url = attribute("src").filter(|_| self.marks.pre == 0);
                let Some(url) = url.and_then(|url| destination(&url)) else {
                    self.text(&alt);
                    return;
                };
                self.sync('[');
                let mut text = String::new();
                for word in printable(&alt).split_whitespace() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    escape(&mut text, word, false, true, true);
                }
                if self.is_open(Mark::Link) {
                    // Some readers drop the `\` before a bracket in a link.
                    text = text.replace("\\[", "&#91;").replace("\\]", "&#93;");
                }
                write!(self.line, "![{text}]({url})").unwrap();
            }
            _ => {}
        }
    }

    // Text

    fn text(&mut self, text: &str) {
        let begins = std::mem::take(&mut self.pre_begins);
        if self.hidden() {
            return;
        }
        let text = printable(text);
        if self.marks.pre > 0 {
            let text = match text.strip_prefix('\n') {
                Some(after) if begins => after,
                _ => &text,
            };
            self.pre.extend(
                text.chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t')),
            );
            return;
        }
        let mut rest = &*text;
        while !rest.is_empty() {
            let word = rest.trim_start_matches(char::is_whitespace);
            if word.len() < rest.len() {
                self.space = true;
            }
            let end = word.find(char::is_whitespace).unwrap_or(word.len());
            let (word, after) = word.split_at(end);
            rest = after;
            let Some(next) = word.chars().next() else {
                continue;
            };
            if self.marks.code == 0 {
                // A link cannot hold another one.
                let linked = self.links.last().is_some_and(|(id, url)| {
                    url.is_some() || (*id == self.linked && self.is_open(Mark::Link))
                });
                let addresses = if linked { vec![] } else { addresses(word) };
                self.sync(match addresses.first() {
                    Some(address) if address.start == 0 => '<',
                    _ => next,
                });
                self.word(word, &addresses, rest.is_empty());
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
            self.code.push_str(word);
        }
    }

    /// Writes a word that is not code. `joined` is true where other text can
    /// follow without a space.
    fn word(&mut self, word: &str, addresses: &[Range<usize>], joined: bool) {
        let mut first = self.line.is_empty() || self.line.ends_with('\n');
        let linked = self.is_open(Mark::Link);
        // An address can begin in the word before.
        let mut known = self.line.char_indices().nth_back(2).map_or(0, |(at, _)| at);
        let mut from = 0;
        for place in addresses {
            escape(&mut self.line, &word[from..place.start], first, true, false);
            (first, from) = (false, place.end);
            let address = &word[place.clone()];
            if !address[..4].eq_ignore_ascii_case("www.") {
                write!(self.line, "<{address}>").unwrap();
            } else {
                // Only an address with a scheme can stand between `<` and `>`.
                self.escape_exclamation();
                self.line.push('[');
                escape(&mut self.line, address, false, false, true);
                let url = destination(&format!("http://{address}")).unwrap_or_default();
                write!(self.line, "]({url})").unwrap();
            }
            known = self.line.len();
            self.bare = false;
        }
        escape(&mut self.line, &word[from..], first, joined, linked);
        let end = self.line[known..].to_ascii_lowercase();
        self.bare |= end.contains("www.") || end.contains("://");
    }

    /// Keeps a `!` before a `[` from making an image of a link.
    fn escape_exclamation(&mut self) {
        if self.line.ends_with('!') {
            self.line.insert(self.line.len() - 1, '\\');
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
            .position(|open| !self.wants(open.mark))
            .unwrap_or(self.opened.len())
    }

    /// The marks that begin at the next word. A link begins once.
    fn new_marks(&self) -> impl Iterator<Item = Mark> {
        let kept = &self.opened[..self.kept_marks()];
        MARKS.into_iter().filter(move |mark| match mark {
            Mark::Link => self.links.last().is_some_and(|(_, url)| url.is_some()),
            _ => self.wants(*mark) && !kept.iter().any(|open| open.mark == *mark),
        })
    }

    /// Writes what stands between the text so far and a word that begins with
    /// `next`: the end of marks, a space or line break, and new marks.
    fn sync(&mut self, next: char) {
        if self.breaks > 1 && !self.grid {
            self.flush();
        }
        self.end_code();
        let before = self.line.chars().next_back();
        let start = self.line.len();
        let new: Vec<_> = self.new_marks().collect();
        let open: String = new.iter().map(|mark| mark.text()).collect();
        let spaced = self.space || self.breaks > 0;
        let after = open.chars().next().unwrap_or(next);
        self.end_marks(self.kept_marks(), if spaced { ' ' } else { after });
        if let Some(before) = before {
            let marks = self.line.len() > start || !open.is_empty() || matches!(next, '`' | '[');
            if self.breaks > 0 && !self.grid && self.headings.is_empty() {
                // Some readers take a `\` for a part of the address before it.
                self.line.push_str(if self.bare { " \\\n" } else { "\\\n" });
                self.bare = false;
            } else if self.space
                || self.breaks > 0
                || (self.bare && marks)
                || !read_as_marks(before, &self.line[start..], &open, next)
            {
                self.line.push(' ');
                self.bare = false;
            }
        }
        self.space = false;
        self.breaks = 0;
        if open.starts_with('[') {
            self.escape_exclamation();
        }
        let before = self.line.chars().next_back();
        let place = (!before.is_some_and(letter)).then_some(self.line.len());
        self.line.push_str(&open);
        if new.contains(&Mark::Link)
            && let Some((id, Some(url))) = self.links.last_mut().map(|(id, url)| (*id, url.take()))
        {
            self.linked = id;
            self.destination = url;
        }
        let mut from = 0;
        for mark in new {
            let place = place.map(|start| start + from);
            self.opened.push(Opened { mark, place });
            from += mark.text().len();
        }
    }

    /// Ends all but the first marks, before the character `after`.
    fn end_marks(&mut self, keep: usize, after: char) {
        while self.opened.len() > keep
            && let Some(Opened { mark, place }) = self.opened.pop()
        {
            match (mark, place) {
                (Mark::Link, _) => {
                    self.line.push_str("](");
                    self.line.push_str(&std::mem::take(&mut self.destination));
                    self.line.push(')');
                }
                // Some readers of `***a* b *c***` pair the wrong marks.
                (Mark::Italic, Some(at))
                    if !letter(after)
                        && (self.is_open(Mark::Bold) || self.line[at..].contains("**")) =>
                {
                    self.line.replace_range(at..=at, "_");
                    self.line.push('_');
                }
                _ => self.line.push_str(mark.text()),
            }
        }
    }

    fn end_code(&mut self) {
        let code = std::mem::take(&mut self.code);
        if code.is_empty() {
            return;
        }
        // Some readers do not see where such code ends, and look for marks and
        // links in it. In a link they drop the `\` before a bracket.
        let linked = self.is_open(Mark::Link);
        let dropped = linked && (code.contains("\\[") || code.contains("\\]"));
        let marked = !self.opened.is_empty() || code.contains(['*', '_', '~', '[']);
        if dropped
            || marked && code.contains('`')
            || !self.opened.is_empty() && code.ends_with('\\')
        {
            for (at, word) in code.split(' ').enumerate() {
                if at > 0 {
                    self.line.push(' ');
                    self.bare = false;
                }
                let addresses = if linked { vec![] } else { addresses(word) };
                self.word(word, &addresses, true);
            }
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

    /// A first row that holds a block other than a paragraph is layout, and so
    /// is its table.
    /// Its cells so far become blocks.
    fn lay_out(&mut self) {
        let grid = |table: &&mut Table| table.grid == Some(true);
        let Some(table) = self.tables.iter_mut().rev().find(grid) else {
            return;
        };
        if table.columns.is_some() {
            return;
        }
        table.grid = Some(false);
        self.grid = false;
        for cell in std::mem::take(&mut table.first) {
            self.block(&cell);
        }
    }

    /// The end of a paragraph, or a space where only one line is possible.
    fn boundary(&mut self) {
        if self.marks.pre > 0 {
            self.pre_line();
        } else if self.grid {
            self.end_code();
            self.space = true;
        } else {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.end_code();
        self.end_marks(0, ' ');
        self.space = false;
        self.breaks = 0;
        self.bare = false;
        let mut line = std::mem::take(&mut self.line);
        if line.is_empty() {
            return;
        }
        if let Some(&level) = self.headings.last() {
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
        if self.grid {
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
        self.end_marks(0, ' ');
        self.space = false;
        self.breaks = 0;
        self.bare = false;
        let line = std::mem::take(&mut self.line);
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        table.filled |= !line.is_empty();
        table.cover();
        if table.columns.is_none() {
            table.first.push(line.clone());
        }
        let column = table.cells;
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
        let (columns, rows) = table.span;
        let end = SPANS.min(column.saturating_add(columns.max(1) as usize));
        for column in column..end {
            if column >= table.cells {
                table.skip();
            }
            if table.spans.len() <= column {
                table.spans.resize(column + 1, 0);
            }
            // No rows mean all rows to the end.
            table.spans[column] = rows.wrapping_sub(1);
        }
    }

    fn end_row(&mut self) {
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        if table.grid != Some(true) {
            return;
        }
        if table.cells == 1 && table.columns.is_none() {
            // One column says no more than its cells.
            self.lay_out();
            return;
        }
        let empty = table.cells == 0;
        if !empty {
            table.cover();
        }
        for rows in table.spans.iter_mut().skip(table.cells) {
            *rows = rows.saturating_sub(1);
        }
        self.steps += table.spans.len() as u64;
        if empty {
            return;
        }
        if !table.lines.is_empty() {
            table.lines.push('\n');
        }
        table.lines.push_str(&std::mem::take(&mut table.row));
        table.lines.push('|');
        if table.columns.is_none() {
            table.columns = Some(table.cells);
            table.first.clear();
            table.lines.push('\n');
            for _ in 0..table.cells {
                table.lines.push_str("| --- ");
            }
            table.lines.push('|');
        }
        table.cells = 0;
    }

    /// Adds to the result, after paying for it.
    fn write(&mut self, text: &str) {
        if self.fault.is_some() {
            return;
        }
        self.units += text.encode_utf16().count();
        if let Err(fault) = self.fuel.charge(text.len() as u64) {
            self.fault = Some(fault);
        } else if self.units > self.limit {
            self.fault = Some(Fault::Range);
        } else {
            self.out.push_str(text);
        }
    }

    /// Writes one block with its quote marks and list markers.
    fn block(&mut self, text: &str) {
        if text.is_empty() || self.fault.is_some() {
            return;
        }
        if !self.out.is_empty() {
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
                    if at < self.last {
                        self.ended
                            .is_none_or(|(around, _)| around >= self.lists.len())
                    } else {
                        matches!(marker.as_str(), "- " | "* " | "1. " | "1) ")
                    }
                });
            self.write("\n");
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
                self.write(blank.trim_end());
                self.write("\n");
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
            let prefix = if at == 0 { &first } else { &later };
            let prefix = if line.is_empty() {
                prefix.trim_end()
            } else {
                prefix
            };
            if at > 0 {
                self.write("\n");
            }
            self.write(prefix);
            self.write(line);
            if self.fault.is_some() {
                return;
            }
        }
        self.ended = None;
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

/// Whether an element's own style hides it. The last rule for a property
/// counts, and one with `!important` before any other.
fn concealed(style: &str) -> bool {
    let style = without_comments(&style.to_ascii_lowercase());
    // For `display` and `visibility`, whether the element is hidden and
    // whether the rule is important.
    let mut rules = [(false, false); 2];
    for (name, value) in style.split(';').filter_map(|rule| rule.split_once(':')) {
        let (value, important) = match value.split_once('!') {
            None => (value.trim(), false),
            Some((value, mark)) if mark.trim() == "important" => (value.trim(), true),
            Some(_) => continue,
        };
        let (rule, hides) = match name.trim() {
            "display" => (0, value == "none"),
            "visibility" => (1, matches!(value, "hidden" | "collapse")),
            _ => continue,
        };
        // A browser ignores a rule with an invalid value.
        let valid = hides || !value.split_whitespace().any(|word| word == "none");
        if valid && !value.is_empty() && (important || !rules[rule].1) {
            rules[rule] = (hides, important);
        }
    }
    rules.iter().any(|(hidden, _)| *hidden)
}

/// A style with a space for each comment. One that has no end takes the rest.
fn without_comments(mut style: &str) -> String {
    let mut out = String::new();
    while let Some((before, comment)) = style.split_once("/*") {
        out.push_str(before);
        out.push(' ');
        style = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    out + style
}

/// Drops the control characters that are not white space.
fn printable(text: &str) -> Cow<'_, str> {
    let dropped = |c: char| c.is_control() && !c.is_whitespace();
    if text.contains(dropped) {
        Cow::Owned(text.replace(dropped, ""))
    } else {
        Cow::Borrowed(text)
    }
}

/// The places of the web addresses in a word that escaping would change, or
/// the text after them. Some readers of Markdown make a link of an address, and
/// then read an escape as part of it. They read no escape between `<` and `>`.
fn addresses(word: &str) -> Vec<Range<usize>> {
    let lower = word.to_ascii_lowercase();
    let mut found = vec![];
    let mut end = 0;
    // A reader looks for the end of an address up to the next `<`.
    for part in word.split_inclusive('<') {
        let mut from = end;
        end += part.len();
        let mut escaped = String::new();
        escape(&mut escaped, part, false, true, false);
        if escaped == part {
            continue;
        }
        for text in part.trim_end_matches('<').split('>') {
            let begins = |scheme| lower[from..from + text.len()].match_indices(scheme).next();
            let begins = ["https://", "http://", "ftp://", "www."].map(begins);
            if let Some((start, scheme)) = begins.into_iter().flatten().min() {
                let address = without_end(&text[start..]);
                if address.len() > scheme.len() {
                    found.push(from + start..from + start + address.len());
                }
            }
            from += text.len() + 1;
        }
    }
    found
}

/// An address without the punctuation that ends the sentence around it.
fn without_end(mut address: &str) -> &str {
    let count = |c: char| address.matches(c).count();
    let mut unopened = count(')').saturating_sub(count('('));
    while let Some(last) = address.chars().next_back() {
        let closes = last == ')' && unopened > 0;
        if !closes && !matches!(last, '?' | '!' | '.' | ',' | ':' | ';' | '*' | '\'' | '"') {
            break;
        }
        unopened -= usize::from(closes);
        address = &address[..address.len() - 1];
    }
    address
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

/// Whether Markdown can take a character for a letter. That is every character
/// that is neither a space nor punctuation, such as a joiner of no width.
fn letter(c: char) -> bool {
    c.is_alphanumeric()
        || !(c.is_ascii()
            || c.is_whitespace()
            || matches!(c, '\u{ab}' | '\u{bb}' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}'))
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
            let (left, right) = (text[at - 1], text[at + run]);
            // Some readers take a `~` beside a `*` for a letter.
            let letter = |c| letter(c) || mark == '*' && c == '~';
            // A longer run that ends some marks and begins others is ambiguous.
            let both = at < middle && at + run > middle && run > 3;
            if both
                || (at < middle && !left.is_alphanumeric() && letter(right))
                || (at + run > middle && letter(left) && !right.is_alphanumeric())
            {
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
/// `first` is true at the start of a line, `joined` where other text can
/// follow without a space, and `linked` in the text of a link or an image.
fn escape(out: &mut String, word: &str, first: bool, joined: bool, linked: bool) {
    let start = out.len();
    let mut chars = word.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        let alone = first && out.len() == start;
        let special = match c {
            // Before a space it is only text. Elsewhere some readers take the
            // text up to the next `>` for a tag, or a `\` before it for a part
            // of an address.
            '<' if joined || next.is_some() => {
                out.push_str("&lt;");
                continue;
            }
            '\\' | '`' | '*' | '[' | ']' | '~' => true,
            // Some readers drop the `\` before a bracket in the text of a link
            // and then look for links in it.
            '(' => linked && out.ends_with(']'),
            // A row of `:-` below another line makes a table of both.
            ':' => alone && next.is_none_or(|c| c == '-'),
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
    use crate::{
        collections::Data,
        profile::{BootstrapLibraryOp, operation},
    };

    fn converted(html: &str, limit: usize) -> Result<String, Fault> {
        convert(html, limit, &mut Fuel::new(u64::MAX))
    }

    #[test]
    fn html_gives_the_markdown_of_the_vectors() {
        let vectors: Value = serde_json::from_str(include_str!("../vectors/html.json")).unwrap();
        let id = BootstrapLibraryOp::HtmlToMarkdown as u32;
        assert!(BootstrapLibraryOp::server_only(id));
        let operation = operation(id).unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            let html = case["inputs"][0].as_str().unwrap();
            let markdown = operation.run(vec![Data::text(html)], None, &mut Fuel::new(1 << 20));
            assert_eq!(
                markdown,
                Ok(Data::text(case["output"].as_str().unwrap())),
                "{html}"
            );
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
        assert_eq!(used(&"word ".repeat(1000)), 5000 + 4999);
        // Each end tag is compared with one open element.
        assert_eq!(used(&"<b></b>".repeat(1600)), 7 * 1600 + 100);
        // The marks before each line count too.
        let quoted = format!("<blockquote><pre>{}x", "\n".repeat(1000));
        assert_eq!(used(&quoted), 1018 + 6 + 999 * 2 + 4 + 5);
        let refused = from_html(&"word ".repeat(1000).as_str().into(), &mut Fuel::new(9998));
        assert_eq!(refused, Err(Fault::Fuel));
    }

    /// Long markers before many lines end the work at the limit of the
    /// result, not after a text of many times that size.
    #[test]
    fn the_limit_holds_while_a_block_is_written() {
        let html = format!(
            "{}<blockquote><pre>{}x",
            "<ol start=999999999><li>".repeat(15),
            "\n".repeat(100_000)
        );
        let mut fuel = Fuel::new(u64::MAX);
        let mut writer = Writer::new(1000, &mut fuel);
        for token in Tokens::new(&html) {
            match token {
                Token::Start(tag) => drop(writer.start(&tag)),
                Token::End(name) => writer.end(&name),
                Token::Text(text) => writer.text(&text),
            }
        }
        writer.close(0);
        assert_eq!(writer.fault, Some(Fault::Range));
        assert!(writer.out.len() < 1200, "{}", writer.out.len());
    }

    #[test]
    fn a_result_longer_than_a_text_is_refused() {
        let stars =
            |count: usize| from_html(&"*".repeat(count).as_str().into(), &mut Fuel::new(1 << 30));
        // Each star is escaped.
        let longest = MAX_STRING_UNITS / 2;
        assert_eq!(stars(longest).unwrap().to_utf16().len(), MAX_STRING_UNITS);
        assert_eq!(stars(longest + 1), Err(Fault::Range));
        // The empty lines between blocks count too.
        let rules = "x<hr>".repeat(100);
        assert_eq!(converted(&rules, 798).unwrap().len(), 798);
        assert_eq!(converted(&rules, 797), Err(Fault::Range));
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
            "<th colspan=99 rowspan=0>x",
            "<th colspan=99 rowspan=0>x<tr>",
            "<table><th colspan=99>x<th>y<tr></table>",
            "<svg><title>",
            "<select>",
            "<template><td>x",
            "<noframes>x</noframes>",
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
            let markdown = converted(&html, usize::MAX).unwrap();
            assert!(
                markdown.len() <= html.len() * 40,
                "{piece}: {}",
                markdown.len()
            );
        }
        // A link is written once, whatever it holds.
        let html = format!("{long}{}", "<p>x".repeat(1000));
        let markdown = converted(&html, usize::MAX).unwrap();
        assert_eq!(markdown.matches("](").count(), 1);
        assert_eq!(converted(&"<li>x".repeat(100), 100), Err(Fault::Range));
    }

    /// A megabyte of each, which is the longest text that a handler can read.
    /// Work that grows with the square of the length would take hours, so this
    /// test would not end.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_byte_of_a_megabyte_of_hostile_markup_costs_no_more_than_in_half_of_it() {
        let nested = |size: usize| {
            let depth = size / 11;
            format!("{}x{}", "<div>".repeat(depth), "</div>".repeat(depth))
        };
        let names = |size: usize| {
            let names: String = (0..size / 8).map(|i| format!(" a{i:x}=b")).collect();
            format!("<p{names}>x")
        };
        let cases: [(&str, &dyn Fn(usize) -> String); 11] = [
            ("nested elements", &nested),
            ("open b", &|size| "<b>".repeat(size / 3)),
            ("open b and i", &|size| "<b><i></b>".repeat(size / 10)),
            ("open lists", &|size| "<ul><li>x".repeat(size / 9)),
            ("open tables", &|size| "<table><tr><td>".repeat(size / 15)),
            ("open headings", &|size| "<h1>x".repeat(size / 5)),
            ("open drawings", &|size| "<svg><title>".repeat(size / 12)),
            ("wide cells", &|size| {
                let cell = "<tr><th colspan=64 rowspan=0>x<th>y";
                format!("<table>{}", cell.repeat(size / cell.len()))
            }),
            ("a long attribute", &|size| {
                format!("<a href='/{}'>x</a>", "u".repeat(size))
            }),
            ("many attributes", &names),
            ("character references", &|size| {
                "&lt;&notit;&#x41;".repeat(size / 17)
            }),
        ];
        for (name, html) in cases {
            let cost = |size: usize| {
                let mut fuel = Fuel::new(u64::MAX);
                let html = html(size);
                let result = from_html(&html.as_str().into(), &mut fuel);
                assert!(matches!(result, Ok(_) | Err(Fault::Range)), "{name}");
                (u64::MAX - fuel.remaining(), html.len() as u64)
            };
            let (half, half_length) = cost(500_000);
            let (whole, length) = cost(1_000_000);
            assert!(whole >= length, "{name}: {whole} for {length}");
            assert!(
                whole * half_length <= half * length * 21 / 20,
                "{name}: {half} for {half_length}, then {whole} for {length}"
            );
        }
    }

    /// Whatever stays open inside a hidden element, its own end shows the text
    /// after it.
    #[test]
    fn hidden_content_ends_with_its_element() {
        for (html, expected) in [
            ("<svg>{}</svg>after", "<symbol><path/></symbol>"),
            ("<svg>{}</svg>after", "<path>"),
            ("<select>{}</select>after", "<option>x"),
            ("<div hidden>{}</div>after", "<b>"),
            ("<div hidden>{}</div>after", "<p><i>x"),
            ("<video>{}</video>after", "<source><div>"),
            ("<div hidden>{}hidden</div>after", "<div>a</div>"),
            ("<li hidden>{}hidden</li>after", "<ul><li>x</ul>"),
        ]
        .map(|(html, piece)| (html.replace("{}", &piece.repeat(600)), "after"))
        {
            let shown = &html[..html.len().min(40)];
            let markdown = converted(&html, usize::MAX).unwrap();
            assert_eq!(markdown, expected, "{shown}");
            let nested = format!("{}{html}", "<div>".repeat(DEPTH));
            let markdown = converted(&nested, usize::MAX).unwrap();
            assert_eq!(markdown, expected, "{shown}");
        }
        let deep = format!("{}<p>one</p><p>two</p>", "<div>".repeat(DEPTH));
        assert_eq!(converted(&deep, usize::MAX).unwrap(), "one\n\ntwo");
    }

    /// Random markup always gives a result, for work within a fixed multiple of
    /// its length.
    #[test]
    fn random_markup_gives_a_result_for_bounded_work() {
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
            let mut fuel = Fuel::new(20 * html.len() as u64 + 20);
            let markdown = from_html(&html.as_str().into(), &mut fuel);
            assert!(markdown.is_ok(), "{html}");
        }
    }
}
