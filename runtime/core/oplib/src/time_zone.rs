//! The offset of a named time zone from UTC at an instant.
//!
//! `time-zones.bin` holds every zone and every change of its offset in one
//! release of the IANA database, which `generate-time-zones.py` names. It
//! starts with the byte length of each column.

use std::sync::OnceLock;

use super::{Fault, Fuel, text::Text};

const TABLE: &[u8] = include_bytes!("../time-zones.bin");
const DAY: i64 = 86_400;

/// The instants of `Date` and `Temporal` lie within this many milliseconds of
/// the start of 1970.
const LIMIT_MS: f64 = 8.64e15;

/// The work of a search among the names and among the changes of one zone. It
/// does not depend on the zone, because the table is part of the profile.
const SEARCH: u64 = 512;

struct Zone {
    first: i64,
    /// Each instant at which the offset changes, with the offset after it.
    changes: Vec<(i64, i64)>,
    rule: usize,
}

struct Zones {
    /// Every name with the index of its zone, sorted without regard to case.
    names: Vec<(String, usize)>,
    zones: Vec<Zone>,
    /// What decides the offset after the last change of a zone. It is empty
    /// where the offset stays, and otherwise holds the standard offset, the
    /// time added to it, and the month, week, weekday, and second of the day
    /// at which the added time starts and at which it ends.
    rules: Vec<Vec<i64>>,
}

struct Column(&'static [u8]);

impl Column {
    fn byte(&mut self) -> u8 {
        let (&byte, rest) = self.0.split_first().expect("time zone table");
        self.0 = rest;
        byte
    }

    /// Reads an integer that keeps its sign in the lowest bit.
    fn integer(&mut self) -> i64 {
        let (mut value, mut shift) = (0, 0);
        loop {
            let byte = self.byte();
            value |= i64::from(byte & 127) << shift;
            shift += 7;
            if byte < 128 {
                return value >> 1 ^ -(value & 1);
            }
        }
    }

    /// Reads seconds, which the lowest bit says are counted by the quarter hour.
    fn duration(&mut self) -> i64 {
        let value = self.integer();
        (value >> 1) * if value & 1 == 0 { 900 } else { 1 }
    }
}

fn zones() -> &'static Zones {
    static ZONES: OnceLock<Zones> = OnceLock::new();
    ZONES.get_or_init(|| {
        let mut sizes = TABLE.chunks_exact(4);
        let mut data = &TABLE[9 * 4..];
        let [
            mut counts,
            mut uses,
            mut offsets,
            mut days,
            mut times,
            mut shared,
            mut rest,
            mut indexes,
            mut rules,
        ] = std::array::from_fn(|_| {
            let size = sizes.next().expect("nine columns");
            let size = u32::from_le_bytes(size.try_into().expect("four bytes"));
            let (column, after) = data.split_at(size as usize);
            data = after;
            Column(column)
        });

        let mut zones = Vec::new();
        while !counts.0.is_empty() {
            let first = offsets.duration();
            let (mut offset, mut day) = (first, 0);
            let changes = (0..counts.integer())
                .map(|_| {
                    day += days.integer();
                    let instant = day * DAY + times.duration() - offset;
                    offset += offsets.duration();
                    (instant, offset)
                })
                .collect();
            zones.push(Zone {
                first,
                changes,
                rule: uses.integer() as usize,
            });
        }

        let (mut names, mut name) = (Vec::new(), String::new());
        while !shared.0.is_empty() {
            name.truncate(shared.byte().into());
            loop {
                match rest.byte() {
                    b'\n' => break,
                    letter => name.push(letter.into()),
                }
            }
            names.push((name.clone(), indexes.integer() as usize));
        }

        let mut rule = Vec::new();
        while !rules.0.is_empty() {
            rule.push((0..rules.integer()).map(|_| rules.integer()).collect());
        }
        Zones {
            names,
            zones,
            rules: rule,
        }
    })
}

/// Finds a name of the database, in any case, as `Temporal` does.
fn find(name: &str) -> Option<&'static (String, usize)> {
    let names = &zones().names;
    let key = |name: &'static str| name.bytes().map(|byte| byte.to_ascii_lowercase());
    let at = names.binary_search_by(|(other, _)| {
        key(other).cmp(name.bytes().map(|byte| byte.to_ascii_lowercase()))
    });
    at.ok().map(|at| &names[at])
}

/// Charges for a search and returns a name that can be one of a zone.
fn admit<'a>(name: &'a Text, fuel: &mut Fuel) -> Result<Option<&'a str>, Fault> {
    fuel.charge(name.index_key().len() as u64 + SEARCH)?;
    Ok(std::str::from_utf8(name.index_key()).ok())
}

/// Reads a zone written as an offset: `+01`, `+0130`, or `+01:30`.
fn fixed(name: &str) -> Option<i64> {
    let (sign, digits) = match name.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    let (hours, minutes) = match digits.len() {
        2 => (digits, "00"),
        4 => digits.split_at_checked(2)?,
        5 => digits
            .split_once(':')
            .filter(|(hours, _)| hours.len() == 2)?,
        _ => return None,
    };
    let number = |digits: &str, limit| {
        let value = digits.bytes().try_fold(0, |value, digit| {
            digit
                .is_ascii_digit()
                .then(|| value * 10 + i64::from(digit - b'0'))
        })?;
        (value < limit).then_some(value)
    };
    Some(sign * (number(hours, 24)? * 60 + number(minutes, 60)?) * 60)
}

/// Returns a zone's name as the database or the ISO 8601 form writes it, or
/// nothing if there is no such zone. A link keeps its own name.
pub fn identifier(name: &Text, fuel: &mut Fuel) -> Result<Option<String>, Fault> {
    let Some(name) = admit(name, fuel)? else {
        return Ok(None);
    };
    Ok(match fixed(name) {
        Some(offset) => {
            let minutes = offset.abs() / 60;
            let sign = if offset < 0 { '-' } else { '+' };
            Some(format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60))
        }
        None => find(name).map(|(name, _)| name.clone()),
    })
}

/// Returns the seconds by which local time in the zone is ahead of UTC, or
/// nothing if there is no such zone or no such instant.
pub fn offset(name: &Text, milliseconds: f64, fuel: &mut Fuel) -> Result<Option<i64>, Fault> {
    let name = admit(name, fuel)?;
    // A comparison with a value that is not a number is false.
    let valid = milliseconds.abs() <= LIMIT_MS;
    let instant = (milliseconds / 1000.0).floor() as i64;
    Ok(name.filter(|_| valid).and_then(|name| at(name, instant)))
}

/// Returns the instant at which clocks in the zone show a local time, or
/// nothing if there is no such zone or no such instant. Both are milliseconds,
/// and local time counts them as if the zone were UTC.
///
/// Of a local time that occurs twice, it returns the first. A local time that
/// the clocks skip gives the instant as much later as they skip, or, with
/// `start`, the instant at which they skip it. `Temporal` calls the first way
/// `compatible` and finds the start of a day in the second.
pub fn instant(
    name: &Text,
    local: f64,
    start: bool,
    fuel: &mut Fuel,
) -> Result<Option<f64>, Fault> {
    let name = admit(name, fuel)?;
    fuel.charge(20 * SEARCH)?;
    let valid = local.abs() <= LIMIT_MS + DAY as f64 * 1000.0;
    Ok(name
        .filter(|_| valid)
        .and_then(|name| {
            let second = (local / 1000.0).floor() as i64;
            // No zone changes its offset twice within two days.
            let before = at(name, second - DAY)?;
            let after = at(name, second + DAY)?;
            let occurs = |offset| at(name, second - offset) == Some(offset);
            let offset = if occurs(before) || !(start || occurs(after)) {
                before
            } else if occurs(after) {
                after
            } else {
                let (mut early, mut late) = (second - after, second - before);
                while early < late {
                    let middle = early + (late - early) / 2;
                    if at(name, middle) == Some(after) {
                        late = middle;
                    } else {
                        early = middle + 1;
                    }
                }
                return Some(late as f64 * 1000.0);
            };
            Some(local - offset as f64 * 1000.0)
        })
        .filter(|instant| instant.abs() <= LIMIT_MS))
}

fn at(name: &str, instant: i64) -> Option<i64> {
    if let Some(offset) = fixed(name) {
        return Some(offset);
    }
    let zones = zones();
    let zone = &zones.zones[find(name)?.1];
    let after = zone.changes.partition_point(|(at, _)| *at <= instant);
    if after == zone.changes.len()
        && let [standard, added, start @ .., _, _, _, _] = &zones.rules[zone.rule][..]
        && let [.., month, week, weekday, second] = &zones.rules[zone.rule][..]
    {
        let year = year(instant + standard);
        let starts = change(year, start) - standard;
        let ends = change(year, &[*month, *week, *weekday, *second]) - standard - added;
        // South of the equator the added time spans the new year.
        let summer = if starts < ends {
            (starts..ends).contains(&instant)
        } else {
            !(ends..starts).contains(&instant)
        };
        return Some(standard + if summer { *added } else { 0 });
    }
    Some(match after {
        0 => zone.first,
        after => zone.changes[after - 1].1,
    })
}

/// The local second of a yearly change: a second of the day, on a weekday in a
/// week of a month. The fifth week is the last.
fn change(year: i64, rule: &[i64]) -> i64 {
    let first = days(year, rule[0]);
    let mut day = first + (rule[2] - (first + 4)).rem_euclid(7) + (rule[1] - 1) * 7;
    if day >= days(year, rule[0] + 1) {
        day -= 7;
    }
    day * DAY + rule[3]
}

/// Days from the start of 1970 to a month, counted from March of year zero so
/// that a leap day ends its year.
fn days(year: i64, month: i64) -> i64 {
    let year = year * 12 + month - 3;
    let (year, month) = (year.div_euclid(12), year.rem_euclid(12));
    year * 365 + year.div_euclid(4) - year.div_euclid(100)
        + year.div_euclid(400)
        + (153 * month + 2) / 5
        - 719_468
}

fn year(second: i64) -> i64 {
    let day = second.div_euclid(DAY);
    // An average year finds the year or one beside it.
    let year = 1970 + (day * 400).div_euclid(146_097);
    year + i64::from(day >= days(year + 1, 1)) - i64::from(day < days(year, 1))
}
