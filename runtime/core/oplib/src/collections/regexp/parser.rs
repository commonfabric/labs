//! Parser for the bounded portable regexp subset.

use super::{Fault, Result};

mod sets;

#[derive(Default)]
pub(super) struct Flags {
    pub(super) global: bool,
    pub(super) insensitive: bool,
    pub(super) multiline: bool,
    pub(super) dot_all: bool,
    pub(super) unicode: bool,
    sets: bool,
}

impl Flags {
    pub(super) fn parse(units: &[u16]) -> Result<Self> {
        let mut flags = Self::default();
        for unit in units {
            let flag = match unit {
                103 => &mut flags.global,
                105 => &mut flags.insensitive,
                109 => &mut flags.multiline,
                115 => &mut flags.dot_all,
                117 => &mut flags.unicode,
                118 => &mut flags.sets,
                _ => return Err(Fault::Syntax.into()),
            };
            if std::mem::replace(flag, true) {
                return Err(Fault::Syntax.into());
            }
        }
        if flags.sets && flags.unicode {
            return Err(Fault::Syntax.into());
        }
        flags.unicode |= flags.sets;
        Ok(flags)
    }
}

#[derive(Clone)]
pub(super) enum Atom {
    Character(u32),
    Class {
        inverted: bool,
        parts: Vec<ClassPart>,
    },
    Dot,
}

#[derive(Clone)]
pub(super) enum ClassPart {
    Range(u32, u32),
    Kind(Kind, bool),
    Emoji(u8),
    String(Vec<u32>),
    Set(SetOp, Vec<ClassPart>),
}

#[derive(Clone, Copy)]
pub(super) enum SetOp {
    Union,
    Intersection,
    Difference,
    Complement,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Digit,
    Word,
    Space,
    Ascii,
    AsciiHex,
    Any,
    WhiteSpace,
}

#[derive(Clone)]
pub(super) enum Assertion {
    Start,
    End,
    Word(bool),
}

#[derive(Clone, Copy)]
pub(super) struct Repeat {
    pub(super) min: usize,
    pub(super) max: Option<usize>,
}

#[derive(Clone)]
pub(super) enum Node {
    Atom(Atom),
    Assert(Assertion),
    Seq(Vec<Self>),
    Alt(Vec<Self>),
    Capture(usize, Box<Self>),
    Repeat(Repeat, bool, Box<Self>),
}

impl Node {
    fn nullable(&self) -> bool {
        match self {
            Self::Atom(_) => false,
            Self::Assert(_) => true,
            Self::Seq(nodes) => nodes.iter().all(Self::nullable),
            Self::Alt(nodes) => nodes.iter().any(Self::nullable),
            Self::Capture(_, node) => node.nullable(),
            Self::Repeat(repeat, _, node) => repeat.min == 0 || node.nullable(),
        }
    }

    /// Marks the groups that take part in every match of this node.
    pub(super) fn mark_certain(&self, certain: &mut [bool]) {
        match self {
            Self::Atom(_) | Self::Assert(_) => {}
            Self::Seq(nodes) => nodes.iter().for_each(|node| node.mark_certain(certain)),
            // A match takes one of the branches.
            Self::Alt(nodes) => {
                if let [node] = nodes.as_slice() {
                    node.mark_certain(certain);
                }
            }
            Self::Capture(id, node) => {
                certain[*id] = true;
                node.mark_certain(certain);
            }
            Self::Repeat(repeat, _, node) => {
                if repeat.min > 0 {
                    node.mark_certain(certain);
                }
            }
        }
    }

    pub(super) fn instructions(&self) -> usize {
        match self {
            Self::Atom(_) | Self::Assert(_) => 1,
            Self::Seq(nodes) => nodes
                .iter()
                .map(Self::instructions)
                .fold(0, usize::saturating_add),
            Self::Alt(nodes) => nodes
                .iter()
                .map(Self::instructions)
                .fold(nodes.len() - 1, usize::saturating_add),
            Self::Capture(_, node) => node.instructions().saturating_add(2),
            Self::Repeat(repeat, _, node) => {
                let extra = repeat.max.map_or(1, |max| max - repeat.min);
                node.instructions()
                    .saturating_add(usize::from(node.capture_range().is_some()))
                    .saturating_mul(repeat.min.saturating_add(extra))
                    .saturating_add(extra)
            }
        }
    }

    pub(super) fn capture_range(&self) -> Option<std::ops::Range<usize>> {
        match self {
            Self::Capture(slot, node) => {
                Some(*slot..node.capture_range().map_or(slot + 1, |range| range.end))
            }
            Self::Seq(nodes) | Self::Alt(nodes) => {
                let mut ranges = nodes.iter().filter_map(Self::capture_range);
                let first = ranges.next()?;
                Some(first.start..ranges.next_back().map_or(first.end, |range| range.end))
            }
            Self::Repeat(_, _, node) => node.capture_range(),
            Self::Assert(_) | Self::Atom(_) => None,
        }
    }
}

pub(super) struct Parser<'a> {
    units: &'a [u16],
    flags: &'a Flags,
    pub(super) captures: Vec<Option<Vec<u16>>>,
}

impl<'a> Parser<'a> {
    pub(super) fn parse(
        units: &'a [u16],
        flags: &'a Flags,
    ) -> Result<(Node, Vec<Option<Vec<u16>>>)> {
        if units.len() > 256 {
            return Err(Fault::Range.into());
        }
        let mut parser = Self {
            units,
            flags,
            captures: Vec::new(),
        };
        let node = parser.alternation(0)?;
        if parser.peek().is_some() {
            return Err(Fault::Syntax.into());
        }
        if node.instructions() > 1024 {
            return Err(Fault::Range.into());
        }
        Ok((node, parser.captures))
    }

    fn alternation(&mut self, depth: usize) -> Result<Node> {
        if depth > 16 {
            return Err(Fault::Range.into());
        }
        let mut alternatives = Vec::new();
        loop {
            let mut elements = Vec::new();
            while !matches!(self.peek(), None | Some(41 | 124)) {
                elements.push(self.element(depth)?);
            }
            alternatives.push(Node::Seq(elements));
            if !self.eat(124) {
                break;
            }
        }
        Ok(Node::Alt(alternatives))
    }

    fn element(&mut self, depth: usize) -> Result<Node> {
        let node = match self.take().ok_or(Fault::Syntax)? {
            40 => self.group(depth)?,
            91 if self.flags.sets => self.set_class(depth)?.node(),
            91 => Node::Atom(self.class()?),
            46 => Node::Atom(Atom::Dot),
            94 => Node::Assert(Assertion::Start),
            36 => Node::Assert(Assertion::End),
            92 if self.eat(98) => Node::Assert(Assertion::Word(true)),
            92 if self.eat(66) => Node::Assert(Assertion::Word(false)),
            92 => Node::Atom(match self.escape(false)? {
                ClassPart::Range(point, _) => Atom::Character(point),
                class => Atom::Class {
                    inverted: false,
                    parts: vec![class],
                },
            }),
            42 | 43 | 63 | 123 | 125 | 93 => return Err(Fault::Syntax.into()),
            unit => Node::Atom(Atom::Character(self.character(unit)?)),
        };
        let (min, max) = match self.peek() {
            Some(42) => (0, None),
            Some(43) => (1, None),
            Some(63) => (0, Some(1)),
            Some(123) => {
                self.take();
                let min = self.decimal()?.ok_or(Fault::Syntax)?;
                let max = if self.eat(44) {
                    self.decimal()?
                } else {
                    Some(min)
                };
                if !self.eat(125) || max.is_some_and(|max| max < min) {
                    return Err(Fault::Syntax.into());
                }
                let greedy = !self.eat(63);
                return Self::repeated(node, min, max, greedy);
            }
            _ => return Ok(node),
        };
        self.take();
        let greedy = !self.eat(63);
        Self::repeated(node, min, max, greedy)
    }

    fn repeated(node: Node, min: usize, max: Option<usize>, greedy: bool) -> Result<Node> {
        if matches!(node, Node::Assert(_)) || node.nullable() {
            return Err(Fault::Syntax.into());
        }
        Ok(Node::Repeat(Repeat { min, max }, greedy, Box::new(node)))
    }

    fn decimal(&mut self) -> Result<Option<usize>> {
        let mut result = None;
        while let Some(digit @ 48..=57) = self.peek() {
            self.take();
            let count = result.unwrap_or(0) * 10 + usize::from(digit - 48);
            if count > 1024 {
                return Err(Fault::Range.into());
            }
            result = Some(count);
        }
        Ok(result)
    }

    fn group(&mut self, depth: usize) -> Result<Node> {
        let extension = self.eat(63);
        let capture = if extension && self.eat(58) {
            None
        } else {
            let name = if extension {
                if !self.eat(60) {
                    return Err(Fault::Syntax.into());
                }
                let mut name = Vec::new();
                while let Some(unit) = self.take() {
                    if unit == 62 {
                        break;
                    }
                    if !matches!(unit, 65..=90|97..=122|95|36)
                        && (name.is_empty() || !matches!(unit, 48..=57))
                    {
                        return Err(Fault::Syntax.into());
                    }
                    name.push(unit);
                }
                if name.is_empty() || self.captures.contains(&Some(name.clone())) {
                    return Err(Fault::Syntax.into());
                }
                Some(name)
            } else {
                None
            };
            if self.captures.len() >= 16 {
                return Err(Fault::Range.into());
            }
            let id = self.captures.len();
            self.captures.push(name);
            Some(id)
        };
        let node = self.alternation(depth + 1)?;
        if !self.eat(41) {
            return Err(Fault::Syntax.into());
        }
        Ok(match capture {
            Some(id) => Node::Capture(id, Box::new(node)),
            None => node,
        })
    }

    fn class(&mut self) -> Result<Atom> {
        let inverted = self.eat(94);
        let mut parts = Vec::new();
        while !self.eat(93) {
            let part = self.class_character()?;
            if self.peek() == Some(45) && self.units.get(1) != Some(&93) {
                self.take();
                let ClassPart::Range(from, _) = part else {
                    return Err(Fault::Syntax.into());
                };
                let ClassPart::Range(to, _) = self.class_character()? else {
                    return Err(Fault::Syntax.into());
                };
                if from > to {
                    return Err(Fault::Syntax.into());
                }
                parts.push(ClassPart::Range(from, to));
            } else {
                parts.push(part);
            }
        }
        Ok(Atom::Class { inverted, parts })
    }

    fn class_character(&mut self) -> Result<ClassPart> {
        match self.take().ok_or(Fault::Syntax)? {
            92 if self.eat(98) => Ok(ClassPart::Range(8, 8)),
            92 => self.escape(true),
            unit => self
                .character(unit)
                .map(|point| ClassPart::Range(point, point)),
        }
    }

    fn escape(&mut self, in_class: bool) -> Result<ClassPart> {
        let lead = self.take().ok_or(Fault::Syntax)?;
        let point = match lead {
            100 | 68 => return Ok(ClassPart::Kind(Kind::Digit, lead == 68)),
            119 | 87 => return Ok(ClassPart::Kind(Kind::Word, lead == 87)),
            115 | 83 => return Ok(ClassPart::Kind(Kind::Space, lead == 83)),
            112 | 80 if self.flags.unicode => return self.property(lead == 80),
            48 if !matches!(self.peek(), Some(48..=57)) => 0,
            102 => 12,
            110 => 10,
            114 => 13,
            116 => 9,
            118 => 11,
            99 => match self.take() {
                Some(unit @ (65..=90 | 97..=122)) => u32::from(unit % 32),
                _ => return Err(Fault::Syntax.into()),
            },
            120 => self.hex(2)?,
            117 if self.flags.unicode && self.eat(123) => {
                let mut point = self.hex(1)?;
                while !self.eat(125) {
                    point = point * 16 + self.hex(1)?;
                    if point > 0x10ffff {
                        return Err(Fault::Syntax.into());
                    }
                }
                point
            }
            117 => {
                let high = self.hex(4)?;
                let saved = self.units;
                if self.flags.unicode
                    && (0xd800..=0xdbff).contains(&high)
                    && self.eat(92)
                    && self.eat(117)
                    && let Ok(low @ 0xdc00..=0xdfff) = self.hex(4)
                {
                    let point =
                        self.check_case(code_point(high as u16, Some(low as u16), true).0)?;
                    return Ok(ClassPart::Range(point, point));
                }
                self.units = saved;
                high
            }
            45 if in_class || !self.flags.unicode => 45,
            33 | 35 | 37 | 38 | 44 | 58..=62 | 64 | 96 | 126 if in_class && self.flags.sets => {
                lead.into()
            }
            unit @ (36 | 40..=43 | 46 | 47 | 63 | 91..=94 | 123..=125) => unit.into(),
            _ => return Err(Fault::Syntax.into()),
        };
        let point = self.check_case(point)?;
        Ok(ClassPart::Range(point, point))
    }

    fn hex(&mut self, digits: usize) -> Result<u32> {
        let mut point = 0;
        for _ in 0..digits {
            let digit = char::from_u32(self.take().ok_or(Fault::Syntax)?.into())
                .and_then(|c| c.to_digit(16))
                .ok_or(Fault::Syntax)?;
            point = point * 16 + digit;
        }
        Ok(point)
    }

    fn property(&mut self, inverted: bool) -> Result<ClassPart> {
        if !self.eat(123) {
            return Err(Fault::Syntax.into());
        }
        let start = self.units;
        while let Some(unit) = self.take() {
            if unit == 125 {
                let name = &start[..start.len() - self.units.len() - 1];
                let is = |ascii: &str| name.iter().copied().eq(ascii.encode_utf16());
                let kind = if is("ASCII") {
                    Kind::Ascii
                } else if is("ASCII_Hex_Digit") || is("AHex") {
                    Kind::AsciiHex
                } else if is("Any") {
                    Kind::Any
                } else if is("White_Space") || is("space") {
                    Kind::WhiteSpace
                } else if self.flags.sets && !inverted {
                    let mask = match String::from_utf16_lossy(name).as_str() {
                        "Basic_Emoji" => 1,
                        "Emoji_Keycap_Sequence" => 2,
                        "RGI_Emoji_Modifier_Sequence" => 4,
                        "RGI_Emoji_Flag_Sequence" => 8,
                        "RGI_Emoji_Tag_Sequence" => 16,
                        "RGI_Emoji_ZWJ_Sequence" => 32,
                        "RGI_Emoji" => 63,
                        _ => return Err(Fault::Syntax.into()),
                    };
                    return Ok(ClassPart::Emoji(mask));
                } else {
                    return Err(Fault::Syntax.into());
                };
                // Under /iu a negated Unicode property uses the folded complement.
                if inverted && self.flags.insensitive && !self.flags.sets {
                    return Err(Fault::Syntax.into());
                }
                return Ok(ClassPart::Kind(kind, inverted));
            }
        }
        Err(Fault::Syntax.into())
    }

    fn character(&mut self, first: u16) -> Result<u32> {
        let (scalar, width) = code_point(first, self.peek(), self.flags.unicode);
        if width == 2 {
            self.take();
        }
        self.check_case(scalar)
    }

    fn check_case(&self, scalar: u32) -> Result<u32> {
        if self.flags.insensitive && scalar > 127 {
            return Err(Fault::Syntax.into());
        }
        Ok(scalar)
    }

    fn peek(&self) -> Option<u16> {
        self.units.first().copied()
    }

    fn take(&mut self) -> Option<u16> {
        let (&unit, rest) = self.units.split_first()?;
        self.units = rest;
        Some(unit)
    }

    fn eat(&mut self, unit: u16) -> bool {
        if self.peek() != Some(unit) {
            return false;
        }
        self.take();
        true
    }
}

pub(super) fn code_point(first: u16, second: Option<u16>, unicode: bool) -> (u32, usize) {
    if unicode
        && (0xd800..=0xdbff).contains(&first)
        && let Some(second @ 0xdc00..=0xdfff) = second
    {
        return (
            0x10000 + (u32::from(first - 0xd800) << 10) + u32::from(second - 0xdc00),
            2,
        );
    }
    (first.into(), 1)
}
