//! ECMAScript Unicode set expressions. Each bracket level uses one operator.

use super::{Atom, ClassPart, Fault, Node, Parser, Result, SetOp};

impl ClassPart {
    /// Whether the class can match more or less than one character.
    pub(in super::super) fn contains_strings(&self) -> bool {
        match self {
            Self::Emoji(_) => true,
            Self::String(s) => s.len() != 1,
            Self::Set(SetOp::Intersection, parts) => parts.iter().all(Self::contains_strings),
            Self::Set(SetOp::Difference, parts) => parts[0].contains_strings(),
            Self::Set(_, parts) => parts.iter().any(Self::contains_strings),
            _ => false,
        }
    }

    fn empty_string(&self) -> bool {
        match self {
            Self::String(s) => s.is_empty(),
            Self::Set(SetOp::Intersection, parts) => parts.iter().all(Self::empty_string),
            Self::Set(SetOp::Difference, parts) => {
                parts[0].empty_string() && !parts[1..].iter().any(Self::empty_string)
            }
            Self::Set(SetOp::Union, parts) => parts.iter().any(Self::empty_string),
            _ => false,
        }
    }

    pub(super) fn node(self) -> Node {
        let empty = self.empty_string();
        let consuming = Node::Atom(Atom::Class {
            inverted: false,
            parts: vec![self],
        });
        if empty {
            Node::Alt(vec![consuming, Node::Seq(vec![])])
        } else {
            consuming
        }
    }

    pub(in crate::collections::regexp) fn cost(&self) -> usize {
        match self {
            Self::Set(_, parts) => 1 + parts.iter().map(Self::cost).sum::<usize>(),
            Self::String(points) => 1 + points.len(),
            // At most 15 UTF-16 units with a binary search per unit.
            Self::Emoji(_) => 15 * 14,
            _ => 1,
        }
    }
}

impl Parser<'_> {
    fn operator(&self) -> Option<u16> {
        match self.units {
            [op @ (38 | 45), next, ..] if op == next => Some(*op),
            _ => None,
        }
    }

    pub(super) fn set_class(&mut self, depth: usize) -> Result<ClassPart> {
        if depth >= 16 {
            return Err(Fault::Range.into());
        }
        let inverted = self.eat(94);
        let mut parts = Vec::new();
        let mut operator = None;
        while !self.eat(93) {
            if !parts.is_empty() {
                if self.operator() != operator {
                    return Err(Fault::Syntax.into());
                }
                if let Some(op) = operator {
                    self.units = &self.units[2..];
                    if op == 38 && self.peek() == Some(38) {
                        return Err(Fault::Syntax.into());
                    }
                }
            }
            let mut range = false;
            let part = if self.eat(91) {
                self.set_class(depth + 1)?
            } else if self.units.starts_with(&[92, 113, 123]) {
                self.units = &self.units[3..];
                self.strings()?
            } else {
                let first = self.set_character()?;
                if self.operator().is_none() && self.eat(45) {
                    let ClassPart::Range(lo, _) = first else {
                        return Err(Fault::Syntax.into());
                    };
                    let ClassPart::Range(hi, _) = self.set_character()? else {
                        return Err(Fault::Syntax.into());
                    };
                    if lo > hi {
                        return Err(Fault::Syntax.into());
                    }
                    range = true;
                    ClassPart::Range(lo, hi)
                } else {
                    first
                }
            };
            if parts.is_empty() {
                operator = self.operator();
            }
            if range && operator.is_some() {
                return Err(Fault::Syntax.into());
            }
            parts.push(part);
        }
        let op = match operator {
            Some(38) => SetOp::Intersection,
            Some(_) => SetOp::Difference,
            None => SetOp::Union,
        };
        let set = ClassPart::Set(op, parts);
        if !inverted {
            return Ok(set);
        }
        if set.contains_strings() {
            return Err(Fault::Syntax.into());
        }
        Ok(ClassPart::Set(SetOp::Complement, vec![set]))
    }

    fn set_character(&mut self) -> Result<ClassPart> {
        match self.units {
            [40 | 41 | 45 | 47 | 91 | 93 | 123..=125, ..] => Err(Fault::Syntax.into()),
            [
                a @ (33 | 35..=38 | 42 | 43 | 44 | 46 | 58..=64 | 94 | 96 | 126),
                b,
                ..,
            ] if a == b => Err(Fault::Syntax.into()),
            _ => self.class_character(),
        }
    }

    fn strings(&mut self) -> Result<ClassPart> {
        let mut parts = Vec::new();
        loop {
            let mut string = Vec::new();
            while !matches!(self.peek(), Some(124 | 125)) {
                let ClassPart::Range(point, _) = self.set_character()? else {
                    return Err(Fault::Syntax.into());
                };
                string.push(point);
            }
            parts.push(ClassPart::String(string));
            if self.eat(125) {
                break;
            }
            self.take();
        }
        Ok(ClassPart::Set(SetOp::Union, parts))
    }
}
