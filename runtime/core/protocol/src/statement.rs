//! What a session states with an event: where the pressed control is, and which
//! limits it received with the values that the event carries.
//!
//! The browser's core and the native client write a statement, and the server
//! reads it. The core does not know the numbers of deliveries on a connection.
//! The host of the browser writes that number into the first eight bytes before
//! it signs, and passes the other bytes on.

use commonfabric_core_kernel::{Clause, Confidentiality, Stated};

use crate::payload::{MAX_ITEMS, count, evidence};
use crate::place::Occurrence;
use crate::wire::{Reader, Writer};
use crate::{Error, Result};

/// The feature of a server that reads statements.
pub const FEATURE: &str = "event-provenance";
/// The optional field at the end of an event that holds a [`Statement`], and at
/// the end of a subscription that holds the [`Provenance`] of its tab fields.
pub const FIELD: u8 = 12;

/// The most bytes that the limits of one event may take when each value has its
/// own copy of them. A clause is written once and can be named many times, so
/// without this limit a small message could fill the memory of a server.
pub const MAX_LIMITS: usize = 1024 * 1024;

/// Where a control is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Control {
    /// The subscription that shows the control. A session can show an instance
    /// twice, in different views.
    pub sub_id: u32,
    /// The number of the event binding in its template, depth first.
    pub node: u32,
    pub at: Occurrence,
}

/// What a session states with one event.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Statement {
    /// The number of the delivery that the page showed when the person pressed.
    /// Absent without a page, and when the event is sent again on another
    /// connection, where the numbers start again.
    pub delivery: Option<u64>,
    /// Absent for a call that no control made.
    pub control: Option<Control>,
    pub provenance: Provenance,
}

/// The limits of an event and of the values that it carries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Provenance {
    /// The limits of the fact that the event happened: those of the row and of
    /// the conditions around the control.
    pub trigger: Confidentiality,
    /// One entry for each argument, under its number, in ascending order.
    pub arguments: Vec<(u32, Stated)>,
    /// One entry for each tab field, in the order in which the event has them.
    pub fields: Vec<Stated>,
}

impl Statement {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        w.u64(self.delivery.unwrap_or_default())?;
        w.byte(self.control.is_some() as u8)?;
        if let Some(control) = &self.control {
            w.u32(control.sub_id)?;
            w.u32(control.node)?;
            control.at.write(&mut w)?;
        }
        self.provenance.write(&mut w)?;
        Ok(w.finish())
    }

    /// Reads a statement. The error is [`Error::Limit`] if the limits take more
    /// than [`MAX_LIMITS`].
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::payload(bytes);
        let delivery = Some(r.u64()?).filter(|number| *number != 0);
        let control = match r.byte()? {
            0 => None,
            1 => Some(Control {
                sub_id: r.u32()?,
                node: r.u32()?,
                at: Occurrence::read(&mut r).map_err(|_| Error::Encoding)?,
            }),
            _ => return Err(Error::Encoding),
        };
        let provenance = Provenance::read(&mut r)?;
        r.finish()?;
        Ok(Self {
            delivery,
            control,
            provenance,
        })
    }
}

/// A bad count is a malformed statement. Only expanding a clause can exhaust
/// the event's byte allowance.
fn entries<T>(
    r: &mut Reader<'_>,
    minimum: usize,
    mut read: impl FnMut(&mut Reader<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let count = r.count(MAX_ITEMS, minimum).map_err(|_| Error::Encoding)?;
    let mut items = Vec::new();
    for _ in 0..count {
        items.push(read(r)?);
    }
    Ok(items)
}

const TYPED: u8 = 1;
const FROM: u8 = 2;
const LIMITS: u8 = 4;

impl Provenance {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        self.write(&mut w)?;
        Ok(w.finish())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::payload(bytes);
        let result = Self::read(&mut r)?;
        r.finish()?;
        Ok(result)
    }

    /// Gives each argument the number that `number` returns for its present one,
    /// so that its entry stays with it when the server moves it. An argument
    /// without a new number has no entry afterwards.
    pub fn renumber(&mut self, number: impl Fn(u32) -> Option<u32>) {
        self.arguments
            .retain_mut(|(id, _)| number(*id).map(|new| *id = new).is_some());
        self.arguments.sort_by_key(|(id, _)| *id);
    }

    /// Every clause once. The encoding refers to a clause by its place here.
    fn clauses(&self) -> Vec<&Clause> {
        let mut clauses: Vec<&Clause> = Vec::new();
        let values = self.arguments.iter().map(|(_, value)| value);
        let values = values.chain(&self.fields).map(|value| &value.limits);
        for clause in std::iter::once(&self.trigger).chain(values).flatten() {
            if !clauses.contains(&clause) {
                clauses.push(clause);
            }
        }
        clauses
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        let clauses = self.clauses();
        count(w, clauses.len())?;
        for clause in &clauses {
            evidence::encode(w, *clause)?;
        }
        write_limits(w, &clauses, &self.trigger)?;
        count(w, self.arguments.len())?;
        for (id, stated) in &self.arguments {
            w.u32(*id)?;
            write_stated(w, &clauses, stated)?;
        }
        count(w, self.fields.len())?;
        for stated in &self.fields {
            write_stated(w, &clauses, stated)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader) -> Result<Self> {
        let clauses = entries(r, 8, |r| {
            let before = r.remaining().len();
            let clause: Clause = evidence::decode(r).map_err(|_| Error::Encoding)?;
            commonfabric_core_kernel::validate_clauses(std::slice::from_ref(&clause))
                .map_err(|_| Error::Encoding)?;
            Ok((clause, before - r.remaining().len()))
        })?;
        let mut clauses = Clauses {
            known: clauses,
            room: MAX_LIMITS,
        };
        let trigger = clauses.limits(r)?;
        let arguments = entries(r, 5, |r| Ok((r.u32()?, clauses.stated(r)?)))?;
        if !arguments.is_sorted_by(|(a, _), (b, _)| a < b) {
            return Err(Error::Encoding);
        }
        let fields = entries(r, 1, |r| clauses.stated(r))?;
        Ok(Self {
            trigger,
            arguments,
            fields,
        })
    }
}

fn write_limits(w: &mut Writer, clauses: &[&Clause], limits: &Confidentiality) -> Result<()> {
    count(w, limits.len())?;
    for clause in limits {
        let place = clauses.iter().position(|known| *known == clause);
        w.len(place.ok_or(Error::Encoding)?)?;
    }
    Ok(())
}

/// The clauses of a statement, each with the number of bytes that it takes.
struct Clauses {
    known: Vec<(Clause, usize)>,
    /// How many bytes of clauses the values may still name.
    room: usize,
}

impl Clauses {
    fn limits(&mut self, r: &mut Reader) -> Result<Confidentiality> {
        entries(r, 4, |r| {
            let place = r.u32()? as usize;
            let (clause, size) = self.known.get(place).ok_or(Error::Encoding)?;
            self.room = self.room.checked_sub(*size).ok_or(Error::Limit)?;
            Ok(clause.clone())
        })
    }

    fn stated(&mut self, r: &mut Reader) -> Result<Stated> {
        let flags = r.byte()?;
        if flags & !(TYPED | FROM | LIMITS) != 0 {
            return Err(Error::Encoding);
        }
        let from = match flags & FROM {
            0 => None,
            _ => Some(r.u32()?),
        };
        let limits = match flags & LIMITS {
            0 => Vec::new(),
            _ => self.limits(r)?,
        };
        Ok(Stated {
            typed: flags & TYPED != 0,
            limits,
            from,
        })
    }
}

fn write_stated(w: &mut Writer, clauses: &[&Clause], stated: &Stated) -> Result<()> {
    let mut flags = 0;
    for (flag, set) in [
        (TYPED, stated.typed),
        (FROM, stated.from.is_some()),
        (LIMITS, !stated.limits.is_empty()),
    ] {
        if set {
            flags |= flag;
        }
    }
    w.byte(flags)?;
    if let Some(column) = stated.from {
        w.u32(column)?;
    }
    if !stated.limits.is_empty() {
        write_limits(w, clauses, &stated.limits)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::Atom;

    fn only(person: &str) -> Clause {
        vec![Atom::User(person.into())]
    }

    fn statement() -> Statement {
        Statement {
            delivery: Some(7),
            control: Some(Control {
                sub_id: 1,
                node: 2,
                at: Occurrence {
                    space: [3; 32],
                    instance: [4; 32],
                    path: vec![],
                    plan: [5; 32],
                    template: 6,
                    row: Some([7; 32]),
                    mount: 8,
                },
            }),
            provenance: Provenance {
                trigger: vec![only("ada")],
                arguments: vec![
                    (
                        1,
                        Stated {
                            typed: true,
                            limits: vec![only("ada"), only("ben")],
                            from: None,
                        },
                    ),
                    (
                        4,
                        Stated {
                            from: Some(9),
                            ..Default::default()
                        },
                    ),
                ],
                fields: vec![Stated::default()],
            },
        }
    }

    #[test]
    fn a_statement_survives_its_encoding() {
        for statement in [statement(), Statement::default()] {
            let bytes = statement.encode().unwrap();
            assert_eq!(Statement::decode(&bytes).unwrap(), statement);
            assert!(Statement::decode(&[bytes, vec![0]].concat()).is_err());
        }
    }

    #[test]
    fn a_value_without_limits_adds_one_byte_to_its_number() {
        let size = |count| {
            let provenance = Provenance {
                arguments: (0..count).map(|id| (id, Stated::default())).collect(),
                ..Default::default()
            };
            provenance.encode().unwrap().len()
        };
        assert_eq!(size(3) - size(2), 5);
    }

    #[test]
    fn the_delivery_number_is_in_the_first_eight_bytes() {
        let mut bytes = statement().encode().unwrap();
        for (number, delivery) in [(0u64, None), (258, Some(258))] {
            bytes[..8].copy_from_slice(&number.to_le_bytes());
            let expected = Statement {
                delivery,
                ..statement()
            };
            assert_eq!(Statement::decode(&bytes).unwrap(), expected);
        }
    }

    #[test]
    fn the_limits_of_an_argument_move_with_its_number() {
        let mut provenance = statement().provenance;
        let [limited, copied] = [1, 4].map(|id| {
            let mut entries = provenance.arguments.iter();
            entries.find(|(known, _)| *known == id).unwrap().1.clone()
        });
        // An update has exchanged the numbers of two arguments.
        provenance.renumber(|id| Some(5 - id));
        assert_eq!(provenance.arguments, [(1, copied), (4, limited.clone())]);
        provenance.renumber(|id| (id == 4).then_some(id));
        assert_eq!(provenance.arguments, [(4, limited)]);
    }

    #[test]
    fn a_stated_caveat_cannot_be_an_alternative_to_a_reader() {
        let mut value = statement();
        let risk = Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap();
        value.provenance.trigger.push(vec![risk]);
        assert_eq!(Statement::decode(&value.encode().unwrap()).unwrap(), value);
        value.provenance.trigger[1].extend(only("ada"));
        assert!(matches!(
            Statement::decode(&value.encode().unwrap()),
            Err(Error::Encoding)
        ));
    }

    #[test]
    fn a_reference_to_an_unknown_clause_is_malformed() {
        // No clause, a trigger with one reference, no argument and no field.
        let bytes: Vec<u8> = [0u32, 1, 0, 0, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert!(Provenance::decode(&bytes).is_err());
    }

    #[test]
    fn an_invalid_count_is_distinct_from_the_clause_budget() {
        let mut bytes = Statement::default().encode().unwrap();
        // Delivery and control flag precede the first list.
        bytes[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(Statement::decode(&bytes), Err(Error::Encoding)));
        let mut bytes = statement().encode().unwrap();
        // The control starts with two numbers and two identifiers.
        let path = 9 + 8 + 64;
        bytes[path..path + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(Statement::decode(&bytes), Err(Error::Encoding)));
    }

    #[test]
    fn a_clause_that_many_values_name_does_not_fill_the_memory() {
        let limited = |count| Provenance {
            fields: vec![
                Stated {
                    limits: vec![only(&"a".repeat(1000))],
                    ..Default::default()
                };
                count
            ],
            ..Default::default()
        };
        let read = |count| Provenance::decode(&limited(count).encode().unwrap());
        assert_eq!(read(500).unwrap(), limited(500));
        assert!(matches!(read(600), Err(Error::Limit)));
    }
}
