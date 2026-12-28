//! A prioritized NFA. Transitions cannot read captures, so all starts share
//! acceptance and branch decisions for each instruction and input position.
//!
//! The decisions at one position make a row, and the rows are found from the
//! end of the input to its start. If no atom matches more than one character, a
//! row follows from the row after the character, from the atoms that match the
//! character, and from the assertions that hold there. Positions that agree in
//! these three have the same row, so a long text needs few of them.

use super::{
    Fuel, Result,
    parser::{Assertion, Atom, ClassPart, Flags, Kind, Node, SetOp, code_point},
};

// Each prefix at a position is identified by its UTF-16 length. A quoted
// string fits within the 256-unit source, including its delimiters. Empty
// strings are epsilon branches in the program.
#[derive(Clone, Copy, Default)]
struct Lengths([u64; 4]);

impl Lengths {
    fn one(width: usize) -> Self {
        let mut lengths = Self::default();
        if width != 0 {
            lengths.0[width / 64] |= 1 << (width % 64);
        }
        lengths
    }

    fn combine(&mut self, other: Self, op: SetOp) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            match op {
                SetOp::Union => *a |= b,
                SetOp::Intersection => *a &= b,
                SetOp::Difference => *a &= !b,
                SetOp::Complement => unreachable!(),
            }
        }
    }

    fn complement(self, mut one: Self) -> Self {
        one.combine(self, SetOp::Difference);
        one
    }

    fn longest(&mut self) -> Option<usize> {
        let index = self.0.iter().rposition(|word| *word != 0)?;
        let word = &mut self.0[index];
        let bit = 63 - word.leading_zeros() as usize;
        *word ^= 1 << bit;
        Some(index * 64 + bit)
    }
}

// Nodes contain a UTF-16 unit, the first child index and a property mask,
// stored as one column per byte. The next node's first child is the exclusive
// end of this node's children.
const EMOJI: &[u8] = include_bytes!("../../../emoji.bin");
const _: () = assert!(EMOJI.len().is_multiple_of(5));

fn emoji_byte(column: usize, node: usize) -> u8 {
    EMOJI[column * (EMOJI.len() / 5) + node]
}

fn emoji_unit(node: usize) -> u16 {
    u16::from_le_bytes([emoji_byte(0, node), emoji_byte(1, node)])
}

fn emoji_children(node: usize) -> std::ops::Range<usize> {
    let start = |node| u16::from_le_bytes([emoji_byte(2, node), emoji_byte(3, node)]);
    start(node).into()..start(node + 1).into()
}

fn emoji(input: &[u16], mask: u8) -> Lengths {
    let mut lengths = Lengths::default();
    let mut node = 0;
    for (i, unit) in input.iter().enumerate() {
        let mut children = emoji_children(node);
        while children.len() > 1 {
            let middle = children.start.midpoint(children.end);
            if *unit < emoji_unit(middle) {
                children.end = middle;
            } else {
                children.start = middle;
            }
        }
        if children.is_empty() || emoji_unit(children.start) != *unit {
            break;
        }
        node = children.start;
        if emoji_byte(4, node) & mask != 0 {
            lengths.combine(Lengths::one(i + 1), SetOp::Union);
        }
    }
    lengths
}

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

#[derive(Clone, Copy, Eq, PartialEq)]
enum Decision {
    Unseen,
    Refused,
    First,
    Second,
    Consume(u8),
}

impl Decision {
    fn accepts(self) -> bool {
        matches!(self, Self::First | Self::Second | Self::Consume(_))
    }

    fn code(self) -> u64 {
        match self {
            Self::Unseen => 0,
            Self::Refused => 1,
            Self::First => 2,
            Self::Second => 3,
            Self::Consume(width) => 4 + u64::from(width),
        }
    }
}

/// The fuel for each position of the input, whose row was computed before or not.
const POSITION_COST: u64 = 4;

// The scan assigns row and character numbers from the end of the input. The tables
// only answer membership queries and never supply the order of the scan.
crate::select_build! {
    browser {
        use std::collections::hash_map::Entry;
        type Numbers = std::collections::HashMap<u64, u32>;
    }
    full {
        use std::collections::btree_map::Entry;
        type Numbers = std::collections::BTreeMap<u64, u32>;
    }
}

/// The hash of Fowler, Noll and Vo. Two lists can have one hash, so the caller
/// compares them, and keeps both if they differ.
fn hash(values: impl Iterator<Item = u64>) -> u64 {
    values.fold(0xcbf2_9ce4_8422_2325, |hash, value| {
        (hash ^ value).wrapping_mul(0x100_0000_01b3)
    })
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
    /// The different rows, one after the other.
    decisions: Vec<Decision>,
    /// The number of the row at each position.
    rows: Vec<u32>,
    /// The atoms that match the character of the row that is computed, while
    /// `share_rows` computes one.
    matching: Option<Vec<bool>>,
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
        let mut machine = Self::undecided(node, flags, input, capture_count);
        let classes = machine.program.0.iter().filter_map(|inst| match inst {
            Inst::Atom(Atom::Class { parts, .. }, _) => Some(parts),
            _ => None,
        });
        let class_checks: usize = classes.clone().flatten().map(ClassPart::cost).sum();
        if !classes.flatten().any(ClassPart::contains_strings) {
            machine.share_rows(class_checks as u64, fuel)?;
        } else {
            let row = (4 * machine.program.0.len() + class_checks) as u64;
            fuel.charge(row * (input.len() + 1) as u64)?;
            machine.add_rows();
        }
        Ok(machine)
    }

    fn undecided(node: Node, flags: &'a Flags, input: &'a [u16], capture_count: usize) -> Self {
        let mut program = Program(vec![Inst::Match]);
        let entry = program.link(node, 0);
        Self {
            flags,
            input,
            program,
            decisions: Vec::new(),
            rows: vec![0; input.len() + 1],
            matching: None,
            entry,
            capture_count,
        }
    }

    /// Computes a row for each position.
    fn add_rows(&mut self) {
        for index in (0..=self.input.len()).rev() {
            self.add_row(index);
        }
    }

    /// Finds the row of each position from the later ones, and computes a row
    /// only where no earlier step had the same three causes.
    fn share_rows(&mut self, class_checks: u64, fuel: &mut Fuel) -> Result<()> {
        let width = self.program.0.len();
        let assertions = [Assertion::Start, Assertion::End, Assertion::Word(true)];
        let asserts = self
            .program
            .0
            .iter()
            .any(|inst| matches!(inst, Inst::Assert(..)));
        // Characters that the same atoms match are of one kind.
        let mut kinds: Vec<Vec<bool>> = vec![vec![false; width]];
        let mut characters = Numbers::new();
        let (mut known_kinds, mut known_rows) = (Numbers::new(), Numbers::new());
        let mut steps = Numbers::new();
        for index in (0..=self.input.len()).rev() {
            fuel.charge(POSITION_COST)?;
            let (kind, units) = match self.point(index) {
                None => (0, 0),
                Some((character, units)) => {
                    let kind = match characters.entry(character.into()) {
                        Entry::Occupied(known) => *known.get(),
                        Entry::Vacant(unknown) => {
                            fuel.charge(width as u64 + class_checks)?;
                            let atoms = self.atoms(index, character, units);
                            let new = kinds.len() as u32;
                            let hash = hash(atoms.iter().map(|&atom| atom.into()));
                            let mut kind = *known_kinds.entry(hash).or_insert(new);
                            if kind == new || kinds[kind as usize] != atoms {
                                kinds.push(atoms);
                                kind = new;
                            }
                            *unknown.insert(kind)
                        }
                    };
                    (kind, units)
                }
            };
            let mut holds = units as u64;
            if asserts {
                for assertion in &assertions {
                    holds = holds * 2 + u64::from(self.assert(assertion, index));
                }
            }
            let after = match units {
                0 => 0,
                units => self.rows[index + units],
            };
            // A text has at most 2^20 units, so it has fewer than 2^24 kinds.
            let step = u64::from(after) << 32 | u64::from(kind) << 8 | holds;
            let step = match steps.entry(step) {
                Entry::Occupied(known) => {
                    self.rows[index] = *known.get();
                    continue;
                }
                Entry::Vacant(unknown) => unknown,
            };
            fuel.charge(4 * width as u64)?;
            self.matching = Some(std::mem::take(&mut kinds[kind as usize]));
            self.add_row(index);
            kinds[kind as usize] = self.matching.take().unwrap_or_default();
            let start = self.decisions.len() - width;
            let new = self.rows[index];
            let hash = hash(
                self.decisions[start..]
                    .iter()
                    .map(|decision| decision.code()),
            );
            let row = *known_rows.entry(hash).or_insert(new);
            let place = row as usize * width;
            if row != new && self.decisions[place..place + width] == self.decisions[start..] {
                self.decisions.truncate(start);
                self.rows[index] = row;
            }
            step.insert(self.rows[index]);
        }
        Ok(())
    }

    /// Which instructions are atoms that match the character at `index`.
    fn atoms(&self, index: usize, character: u32, width: usize) -> Vec<bool> {
        let matches = |inst: &Inst| match inst {
            Inst::Atom(atom, _) => self.atom(atom, index, character, width).longest().is_some(),
            _ => false,
        };
        self.program.0.iter().map(matches).collect()
    }

    /// Computes the row at `index`, whose later positions have theirs.
    fn add_row(&mut self, index: usize) {
        let width = self.program.0.len();
        let start = self.decisions.len();
        self.rows[index] = (start / width) as u32;
        self.decisions.resize(start + width, Decision::Unseen);
        for pc in 0..width {
            self.decide(pc, index);
        }
    }

    fn offset(&self, pc: usize, index: usize) -> usize {
        self.rows[index] as usize * self.program.0.len() + pc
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
                let mut choice = Decision::Refused;
                if let Some((character, width)) = self.point(index) {
                    let mut lengths = match &self.matching {
                        Some(matching) if matching[pc] => Lengths::one(width),
                        Some(_) => Lengths::default(),
                        None => self.atom(atom, index, character, width),
                    };
                    while let Some(length) = lengths.longest() {
                        if self.decisions[self.offset(*next, index + length)].accepts() {
                            choice = Decision::Consume(length as u8);
                            break;
                        }
                    }
                }
                choice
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

    fn atom(&self, atom: &Atom, index: usize, character: u32, width: usize) -> Lengths {
        let one = Lengths::one(width);
        match atom {
            Atom::Dot if self.flags.dot_all || !line(character) => one,
            Atom::Character(expected) if self.same(*expected, character) => one,
            Atom::Class { inverted, parts } => {
                let mut lengths = Lengths::default();
                for part in parts {
                    lengths.combine(self.part(part, index, character, one), SetOp::Union);
                }
                if *inverted {
                    lengths.complement(one)
                } else {
                    lengths
                }
            }
            _ => Lengths::default(),
        }
    }

    fn same(&self, expected: u32, character: u32) -> bool {
        expected == character
            || (self.flags.insensitive && self.ascii_lower(character) == self.ascii_lower(expected))
    }

    fn part(&self, part: &ClassPart, index: usize, character: u32, one: Lengths) -> Lengths {
        let folded = self.ascii_lower(character);
        let matches = match part {
            ClassPart::Set(op, parts) => {
                let mut values = parts
                    .iter()
                    .map(|part| self.part(part, index, character, one));
                let mut lengths = values.next().unwrap_or_default();
                if matches!(op, SetOp::Complement) {
                    return lengths.complement(one);
                }
                for value in values {
                    lengths.combine(value, *op);
                }
                return lengths;
            }
            ClassPart::Emoji(mask) => return emoji(&self.input[index..], *mask),
            ClassPart::String(points) => {
                let mut end = index;
                for &expected in points {
                    let Some((point, width)) = self.point(end) else {
                        return Lengths::default();
                    };
                    if !self.same(expected, point) {
                        return Lengths::default();
                    }
                    end += width;
                }
                return Lengths::one(end - index);
            }
            ClassPart::Range(first, last) => {
                let range = *first..=*last;
                let upper = if (97..=122).contains(&folded) {
                    folded - 32
                } else {
                    folded
                };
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
                    Kind::Ascii => character <= 127 || (self.flags.insensitive && folded <= 127),
                    Kind::AsciiHex => matches!(character, 48..=57 | 65..=70 | 97..=102),
                    Kind::Any => true,
                    Kind::WhiteSpace => {
                        character == 0x85
                            || (character != 0xfeff && crate::text::is_whitespace(character))
                    }
                };
                matched != *inverted
            }
        };
        if matches { one } else { Lengths::default() }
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
                    let Decision::Consume(width) = self.decisions[self.offset(pc, index)] else {
                        unreachable!()
                    };
                    index += usize::from(width);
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
                .as_chunks::<2>()
                .0
                .iter()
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

/// The next number of a fixed series, below `limit`.
#[cfg(test)]
fn random(state: &mut u32, limit: u32) -> u32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*state >> 8) % limit
}

/// Writes an expression over a few letters, with every part that can end a
/// shared row: assertions, classes, repetitions, and characters of two units.
#[cfg(test)]
fn expression(state: &mut u32, depth: u32, sets: bool) -> String {
    const ATOMS: [&str; 14] = [
        "a",
        "b",
        "B",
        "\u{1D11E}",
        ".",
        "\\w",
        "\\s",
        "\\W",
        "[ab]",
        "[^a]",
        "[b-c ]",
        "^",
        "$",
        "\\b",
    ];
    // The flag `v` has classes that name whole texts and yet match only single
    // characters.
    const SETS: [&str; 3] = [r"[\w--\q{ab}]", r"[\q{ab|c}&&\w]", r"[[a-c]--[b]]"];
    const REPEATS: [&str; 7] = ["*", "+", "?", "*?", "+?", "{2}", "{1,3}"];
    let kind = if depth == 0 { 0 } else { random(state, 6) };
    if kind == 0 {
        if sets && random(state, 3) == 0 {
            return SETS[random(state, SETS.len() as u32) as usize].into();
        }
        return ATOMS[random(state, ATOMS.len() as u32) as usize].into();
    }
    let first = expression(state, depth - 1, sets);
    match kind {
        1 => format!("({first})"),
        2 => format!("(?:{first}|{})", expression(state, depth - 1, sets)),
        3 => {
            let repeat = REPEATS[random(state, REPEATS.len() as u32) as usize];
            // An empty body cannot repeat, so a letter stands before it.
            format!("(?:c{first}|a){repeat}")
        }
        _ => first + &expression(state, depth - 1, sets),
    }
}

#[test]
fn positions_that_share_a_row_have_the_decisions_of_their_own() {
    const LETTERS: [&str; 9] = ["a", "a", "b", "B", "c", " ", "\n", "\u{1D11E}", "é"];
    let mut state = 7;
    let mut shared = 0;
    for round in 0..4_000 {
        let flags = ["", "i", "m", "s", "u", "iu", "imsu", "v", "iv"][round % 9];
        let source = expression(&mut state, 4, flags.contains('v'));
        let source: Vec<_> = source.encode_utf16().collect();
        let flags: Vec<_> = flags.encode_utf16().collect();
        let Ok((node, flags, names)) = super::parse(&source, &flags) else {
            continue;
        };
        let mut text = String::new();
        for _ in 0..random(&mut state, 60) {
            text += LETTERS[random(&mut state, LETTERS.len() as u32) as usize];
        }
        let mut input: Vec<_> = text.encode_utf16().collect();
        match round % 5 {
            0 => input.push(0xd834),
            1 => input.insert(0, 0xdd1e),
            _ => {}
        }
        let mut own = Machine::undecided(node.clone(), &flags, &input, names.len());
        own.add_rows();
        let fuel = &mut Fuel::new(1 << 24);
        let machine = Machine::new(node, &flags, &input, names.len(), fuel).unwrap();
        let width = machine.program.0.len();
        for index in 0..=input.len() {
            for pc in 0..width {
                assert!(
                    machine.decisions[machine.offset(pc, index)]
                        == own.decisions[own.offset(pc, index)],
                    "{} {text:?} at {index}, instruction {pc}",
                    String::from_utf16_lossy(&source)
                );
            }
        }
        shared += usize::from(machine.decisions.len() < own.decisions.len());
    }
    assert!(shared > 1_000, "{shared}");
}

#[test]
fn every_emoji_sequence_has_its_length_and_property() {
    let mut counts = [0; 6];
    let mut nodes = vec![(0, Vec::new())];
    while let Some((node, units)) = nodes.pop() {
        let property = emoji_byte(4, node);
        for (index, count) in counts.iter_mut().enumerate() {
            let found = property == 1 << index;
            *count += usize::from(found);
            // A shorter sequence can have the same property.
            let longest = emoji(&units, 1 << index).longest();
            assert_eq!(longest == Some(units.len()), found, "{units:x?}");
        }
        let children = emoji_children(node);
        let known: Vec<_> = children.clone().map(emoji_unit).collect();
        // A unit that no child has ends the match. For a node without children,
        // the first of these belongs to a child of another node.
        let near = known.iter().flat_map(|unit| [unit - 1, unit + 1]);
        for unit in near.chain([emoji_unit(children.start)]) {
            if !known.contains(&unit) {
                let longer = [&units[..], &[unit]].concat();
                assert_eq!(
                    emoji(&longer, 63).longest(),
                    emoji(&units, 63).longest(),
                    "{longer:x?}"
                );
            }
        }
        for child in children {
            let mut units = units.clone();
            units.push(emoji_unit(child));
            nodes.push((child, units));
        }
    }
    // The numbers of sequences that Unicode 18.0 lists for each property.
    assert_eq!(counts, [1409, 12, 675, 259, 3, 1614]);
}
