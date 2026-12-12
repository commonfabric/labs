//! A prioritized NFA. Transitions cannot read captures, so all starts share
//! acceptance and branch decisions for each instruction and input position.

use super::{
    Fault, Fuel, Result,
    parser::{Assertion, Atom, ClassPart, Flags, Kind, Node, code_point},
};

enum Inst {
    Match,
    Atom(Atom, usize),
    Assert(Assertion, usize),
    Split(usize, usize),
    Save(usize, usize),
    Clear(std::ops::Range<usize>, usize),
}

struct Program(Vec<Inst>);

impl Program {
    fn emit(&mut self, inst: Inst) -> usize {
        let index = self.0.len();
        self.0.push(inst);
        index
    }

    fn link(&mut self, node: Node, next: usize) -> usize {
        match node {
            Node::Atom(atom) => self.emit(Inst::Atom(atom, next)),
            Node::Assert(assert) => self.emit(Inst::Assert(assert, next)),
            Node::Seq(nodes) => nodes
                .into_iter()
                .rev()
                .fold(next, |next, node| self.link(node, next)),
            Node::Alt(nodes) => {
                let mut nodes = nodes.into_iter().rev();
                let mut later = self.link(nodes.next().expect("one alternative"), next);
                for node in nodes {
                    let earlier = self.link(node, next);
                    later = self.emit(Inst::Split(earlier, later));
                }
                later
            }
            Node::Capture(index, node) => {
                let end = self.emit(Inst::Save(index * 2 + 1, next));
                let open = self.link(*node, end);
                self.emit(Inst::Save(index * 2, open))
            }
            Node::Repeat(repeat, greedy, node) => {
                let mut tail = next;
                if let Some(max) = repeat.max {
                    for _ in repeat.min..max {
                        let body = self.iteration(&node, tail);
                        tail = self.branch(body, next, greedy);
                    }
                } else {
                    let branch = self.emit(Inst::Match);
                    let body = self.iteration(&node, branch);
                    self.0[branch] = Self::split(body, next, greedy);
                    tail = branch;
                }
                for _ in 0..repeat.min {
                    tail = self.iteration(&node, tail);
                }
                tail
            }
        }
    }
    fn iteration(&mut self, node: &Node, next: usize) -> usize {
        let body = self.link(node.clone(), next);
        match node.capture_range() {
            Some(range) => self.emit(Inst::Clear(range.start * 2..range.end * 2, body)),
            None => body,
        }
    }

    fn branch(&mut self, body: usize, next: usize, greedy: bool) -> usize {
        self.emit(Self::split(body, next, greedy))
    }

    fn split(body: usize, next: usize, greedy: bool) -> Inst {
        if greedy {
            Inst::Split(body, next)
        } else {
            Inst::Split(next, body)
        }
    }
}

#[derive(Clone, Copy)]
enum Decision {
    Unseen,
    Refused,
    First,
    Second,
}

impl Decision {
    fn accepts(self) -> bool {
        matches!(self, Self::First | Self::Second)
    }
}

pub(super) struct Match {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) captures: Vec<Option<(usize, usize)>>,
}

pub(super) struct Machine<'a> {
    flags: &'a Flags,
    input: &'a [u16],
    program: Program,
    decisions: Vec<Decision>,
    entry: usize,
    capture_count: usize,
}

impl<'a> Machine<'a> {
    pub(super) fn new(
        node: Node,
        flags: &'a Flags,
        input: &'a [u16],
        capture_count: usize,
        fuel: &mut Fuel,
    ) -> Result<Self> {
        if input.len() > 4096 {
            return Err(Fault::Range.into());
        }
        let mut program = Program(vec![Inst::Match]);
        let entry = program.link(node, 0);
        let width = program.0.len();
        let states = width * (input.len() + 1);
        let class_checks: usize = program
            .0
            .iter()
            .map(|inst| match inst {
                Inst::Atom(Atom::Class { parts, .. }, _) => parts.len(),
                _ => 0,
            })
            .sum();
        fuel.charge(((4 * width + class_checks) * (input.len() + 1)) as u64)?;
        let mut machine = Self {
            flags,
            input,
            program,
            decisions: vec![Decision::Unseen; states],
            entry,
            capture_count,
        };
        for index in (0..=input.len()).rev() {
            for pc in 0..width {
                machine.decide(pc, index);
            }
        }
        Ok(machine)
    }

    fn offset(&self, pc: usize, index: usize) -> usize {
        index * self.program.0.len() + pc
    }

    fn decide(&mut self, pc: usize, index: usize) -> Decision {
        let offset = self.offset(pc, index);
        let earlier = self.decisions[offset];
        if !matches!(earlier, Decision::Unseen) {
            return earlier;
        }
        let yes = match &self.program.0[pc] {
            Inst::Match => Decision::First,
            Inst::Atom(atom, next) => {
                if let Some((character, width)) = self.point(index)
                    && self.atom(atom, character)
                    && self.decisions[self.offset(*next, index + width)].accepts()
                {
                    Decision::First
                } else {
                    Decision::Refused
                }
            }
            Inst::Assert(assert, next) => {
                if self.assert(assert, index) {
                    self.decide(*next, index)
                } else {
                    Decision::Refused
                }
            }
            Inst::Save(_, next) | Inst::Clear(_, next) => self.decide(*next, index),
            Inst::Split(first, second) => {
                let second = *second;
                if self.decide(*first, index).accepts() {
                    Decision::First
                } else if self.decide(second, index).accepts() {
                    Decision::Second
                } else {
                    Decision::Refused
                }
            }
        };
        self.decisions[offset] = yes;
        yes
    }

    pub(super) fn advance(&self, index: usize) -> usize {
        index + self.point(index).map_or(1, |(_, width)| width)
    }

    fn point(&self, index: usize) -> Option<(u32, usize)> {
        self.input.get(index).map(|unit| {
            code_point(
                *unit,
                self.input.get(index + 1).copied(),
                self.flags.unicode,
            )
        })
    }

    fn atom(&self, atom: &Atom, character: u32) -> bool {
        match atom {
            Atom::Dot => self.flags.dot_all || !line(character),
            Atom::Character(expected) => {
                character == *expected
                    || (self.flags.insensitive
                        && self.ascii_lower(character) == self.ascii_lower(*expected))
            }
            Atom::Class { inverted, parts } => {
                let folded = self.ascii_lower(character);
                let upper = if (97..=122).contains(&folded) {
                    folded - 32
                } else {
                    folded
                };
                let matches = parts.iter().any(|part| match part {
                    ClassPart::Range(first, last) => {
                        let range = *first..=*last;
                        range.contains(&character)
                            || (self.flags.insensitive
                                && (range.contains(&folded) || range.contains(&upper)))
                    }
                    ClassPart::Kind(kind, inverted) => {
                        let matched = match kind {
                            Kind::Digit => matches!(character, 48..=57),
                            Kind::Word => word_character(if self.flags.insensitive {
                                folded
                            } else {
                                character
                            }),
                            Kind::Space => crate::text::is_whitespace(character),
                            Kind::Ascii => {
                                character <= 127 || (self.flags.insensitive && folded <= 127)
                            }
                            Kind::AsciiHex => matches!(character, 48..=57 | 65..=70 | 97..=102),
                            Kind::Any => true,
                            Kind::WhiteSpace => {
                                character == 0x85
                                    || (character != 0xfeff
                                        && crate::text::is_whitespace(character))
                            }
                        };
                        matched != *inverted
                    }
                });
                matches != *inverted
            }
        }
    }

    fn ascii_lower(&self, character: u32) -> u32 {
        match character {
            65..=90 => character + 32,
            0x017f if self.flags.unicode => 115,
            0x212a if self.flags.unicode => 107,
            _ => character,
        }
    }

    fn word(&self, unit: Option<u16>) -> bool {
        let Some(unit) = unit else { return false };
        let point = if self.flags.insensitive {
            self.ascii_lower(unit.into())
        } else {
            unit.into()
        };
        word_character(point)
    }

    fn assert(&self, kind: &Assertion, index: usize) -> bool {
        let before = index
            .checked_sub(1)
            .and_then(|at| self.input.get(at))
            .copied();
        let after = self.input.get(index).copied();
        match kind {
            Assertion::Start => {
                index == 0 || (self.flags.multiline && before.is_some_and(|unit| line(unit.into())))
            }
            Assertion::End => {
                index == self.input.len()
                    || (self.flags.multiline && after.is_some_and(|unit| line(unit.into())))
            }
            Assertion::Word(expected) => (self.word(before) != self.word(after)) == *expected,
        }
    }

    pub(super) fn find(&self, mut index: usize, fuel: &mut Fuel) -> Result<Option<Match>> {
        while index <= self.input.len() {
            fuel.charge(1)?;
            if self.decisions[self.offset(self.entry, index)].accepts() {
                return self.capture(index, fuel).map(Some);
            }
            index = self.advance(index);
        }
        Ok(None)
    }

    fn capture(&self, start: usize, fuel: &mut Fuel) -> Result<Match> {
        let mut index = start;
        let mut pc = self.entry;
        fuel.charge((self.capture_count * 2) as u64)?;
        let mut slots = vec![None; self.capture_count * 2];
        loop {
            fuel.charge(1)?;
            pc = match &self.program.0[pc] {
                Inst::Match => break,
                Inst::Atom(_, next) => {
                    index = self.advance(index);
                    *next
                }
                Inst::Assert(_, next) => *next,
                Inst::Save(slot, next) => {
                    slots[*slot] = Some(index);
                    *next
                }
                Inst::Clear(range, next) => {
                    fuel.charge(range.len() as u64)?;
                    slots[range.clone()].fill(None);
                    *next
                }
                Inst::Split(first, second) => {
                    if matches!(self.decisions[self.offset(pc, index)], Decision::First) {
                        *first
                    } else {
                        *second
                    }
                }
            }
        }
        Ok(Match {
            start,
            end: index,
            captures: slots
                .chunks_exact(2)
                .map(|pair| pair[0].zip(pair[1]))
                .collect(),
        })
    }
}

fn line(character: u32) -> bool {
    matches!(character, 10 | 13 | 0x2028 | 0x2029)
}

fn word_character(point: u32) -> bool {
    matches!(point, 48..=57 | 65..=90 | 97..=122 | 95)
}
