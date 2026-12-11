//! Parser for the bounded portable regexp subset.

use super::{Fault, Result};

#[derive(Default)]
pub(super) struct Flags {
    pub(super) global: bool,
    pub(super) insensitive: bool,
    pub(super) multiline: bool,
    pub(super) dot_all: bool,
    pub(super) unicode: bool,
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
                _ => return Err(Fault::Syntax.into()),
            };
            if std::mem::replace(flag, true) {
                return Err(Fault::Syntax.into());
            }
        }
        Ok(flags)
    }
}

pub(super) enum Atom {
    Character(u32),
    Class {
        inverted: bool,
        ranges: Vec<(u32, u32)>,
    },
    Dot,
}

pub(super) enum Assertion {
    Start,
    End,
    Word(bool),
}

#[derive(Clone, Copy)]
pub(super) enum Repeat {
    Optional,
    ZeroOrMore,
    OneOrMore,
}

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
            Self::Capture(_, node) | Self::Repeat(Repeat::OneOrMore, _, node) => node.nullable(),
            Self::Repeat(_, _, _) => true,
        }
    }

    fn captures(&self) -> bool {
        match self {
            Self::Capture(_, _) => true,
            Self::Seq(nodes) | Self::Alt(nodes) => nodes.iter().any(Self::captures),
            Self::Repeat(_, _, node) => node.captures(),
            Self::Assert(_) | Self::Atom(_) => false,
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
            91 => Node::Atom(self.class()?),
            46 => Node::Atom(Atom::Dot),
            94 => Node::Assert(Assertion::Start),
            36 => Node::Assert(Assertion::End),
            92 if self.eat(98) => Node::Assert(Assertion::Word(true)),
            92 if self.eat(66) => Node::Assert(Assertion::Word(false)),
            92 => Node::Atom(Atom::Character(self.escape(false)?)),
            42 | 43 | 63 | 123 | 125 | 93 => return Err(Fault::Syntax.into()),
            unit => Node::Atom(Atom::Character(self.character(unit)?)),
        };
        let repeat = match self.peek() {
            Some(42) => Repeat::ZeroOrMore,
            Some(43) => Repeat::OneOrMore,
            Some(63) => Repeat::Optional,
            _ => return Ok(node),
        };
        self.take();
        if node.nullable() || (!matches!(repeat, Repeat::Optional) && node.captures()) {
            // Repeated nullable or captured tails require ECMAScript's
            // empty-iteration and capture-reset rules.
            return Err(Fault::Syntax.into());
        }
        let greedy = !self.eat(63);
        Ok(Node::Repeat(repeat, greedy, Box::new(node)))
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
        let mut ranges = Vec::new();
        while !self.eat(93) {
            let from = self.class_character()?;
            let to = if self.peek() == Some(45) && self.units.get(1) != Some(&93) {
                self.take();
                self.class_character()?
            } else {
                from
            };
            if from > to {
                return Err(Fault::Syntax.into());
            }
            ranges.push((from, to));
        }
        Ok(Atom::Class { inverted, ranges })
    }

    fn class_character(&mut self) -> Result<u32> {
        match self.take().ok_or(Fault::Syntax)? {
            92 if self.eat(98) => Ok(8),
            92 => self.escape(true),
            unit => self.character(unit),
        }
    }

    fn escape(&mut self, in_class: bool) -> Result<u32> {
        Ok(match self.take().ok_or(Fault::Syntax)? {
            102 => 12,
            110 => 10,
            114 => 13,
            116 => 9,
            118 => 11,
            45 if in_class || !self.flags.unicode => 45,
            unit @ (36 | 40..=43 | 46 | 47 | 63 | 91..=94 | 123..=125) => unit.into(),
            _ => return Err(Fault::Syntax.into()),
        })
    }

    fn character(&mut self, first: u16) -> Result<u32> {
        let (scalar, width) = code_point(first, self.peek(), self.flags.unicode);
        if width == 2 {
            self.take();
        }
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
