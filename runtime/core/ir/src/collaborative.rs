//! DATA-81–85. Positions and replacement strings use JavaScript code units.
//! Both the sequencer and the browser map exactly the same changes.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub from: u32,
    pub to: u32,
    pub insert: Vec<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Stale,
    Future,
    Limit,
}

/// One version step. Changes are ordered, disjoint and relative to the same input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    len: u32,
    output: u32,
    changes: Vec<Change>,
}

impl Edit {
    pub fn new(len: u32, changes: Vec<Change>) -> Result<Self, Error> {
        let mut output = i64::from(len);
        let mut result: Vec<Change> = Vec::new();
        for change in changes {
            let Change { from, to, insert } = change;
            if to < from || to > len || result.last().is_some_and(|c| c.to > from) {
                return Err(Error::Invalid);
            }
            output += i64::from(u32::try_from(insert.len()).map_err(|_| Error::Limit)?)
                - i64::from(to - from);
            if from == to && insert.is_empty() {
                continue;
            }
            if let Some(last) = result.last_mut()
                && last.to == from
            {
                if from == to && last.from == from {
                    last.insert.extend(insert);
                    continue;
                }
                if last.insert.is_empty() && insert.is_empty() {
                    last.to = to;
                    continue;
                }
            }
            result.push(Change { from, to, insert });
        }
        Ok(Self {
            len,
            output: output.try_into().map_err(|_| Error::Limit)?,
            changes: result,
        })
    }

    pub fn input_len(&self) -> u32 {
        self.len
    }
    pub fn output_len(&self) -> u32 {
        self.output
    }
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Heap storage owned by the changes and their UTF-16 insertions.
    pub fn heap_bytes(&self) -> usize {
        self.changes.capacity() * size_of::<Change>()
            + self
                .changes
                .iter()
                .map(|change| change.insert.capacity() * size_of::<u16>())
                .sum::<usize>()
    }

    pub fn apply(&self, text: &[u16]) -> Result<Vec<u16>, Error> {
        if text.len() != self.len as usize {
            return Err(Error::Invalid);
        }
        let mut out = Vec::with_capacity(self.output as usize);
        let mut at = 0;
        for c in &self.changes {
            out.extend_from_slice(&text[at..c.from as usize]);
            out.extend_from_slice(&c.insert);
            at = c.to as usize;
        }
        out.extend_from_slice(&text[at..]);
        Ok(out)
    }

    /// Maps this edit over a concurrent edit. Set `before` for a committed
    /// remote edit crossing a pending local edit, clear it for the reverse.
    pub fn map(&self, over: &Self, before: bool) -> Result<Self, Error> {
        if self.len != over.len {
            return Err(Error::Invalid);
        }
        let mut mapped = Vec::new();
        let mut others = over.changes.iter().peekable();
        // Track the ends of the last replacement in the two coordinate systems.
        let (mut old, mut new) = (0, 0);
        for a in &self.changes {
            let mut start = None;
            let mut insert = a.insert.clone();
            while let Some(&b) = others.peek() {
                if b.from >= a.to && b.from != a.from {
                    break;
                }
                // Concurrent replacements sort by start, width, then commit order.
                let earlier = (b.from, b.to, false) < (a.from, a.to, !before);
                if !earlier && a.from == a.to {
                    break;
                }
                if !earlier {
                    // Split the deletion around intervening insertions. Text already
                    // deleted by the other edit contributes no length.
                    if b.insert.is_empty() && b.to < a.to {
                        start.get_or_insert(new + a.from.saturating_sub(old));
                    } else {
                        mapped.push(Change {
                            from: start.unwrap_or_else(|| new + a.from.saturating_sub(old)),
                            to: new + (b.from - old),
                            insert: std::mem::take(&mut insert),
                        });
                        start = Some(new + (b.from - old) + b.insert.len() as u32);
                    }
                }
                new += b.from - old + b.insert.len() as u32;
                old = b.to;
                others.next();
                if old >= a.to && old > a.from {
                    break;
                }
            }
            mapped.push(Change {
                from: start.unwrap_or_else(|| new + a.from.saturating_sub(old)),
                to: new + a.to.saturating_sub(old),
                insert,
            });
        }
        Self::new(over.output, mapped)
    }

    /// A left-associated position stays before inserted text. Both ends of a
    /// half-open highlight use it, including the start and excluding the end.
    pub fn position(&self, offset: u32, right: bool) -> Result<u32, Error> {
        if offset > self.len {
            return Err(Error::Invalid);
        }
        let (mut old, mut new) = (0, 0);
        for c in &self.changes {
            if c.from > offset {
                break;
            }
            new += c.from - old;
            if offset < c.to || (offset == c.from && !right) {
                return Ok(new);
            }
            new += c.insert.len() as u32;
            old = c.to;
        }
        Ok(new + (offset - old))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn change(from: u32, to: u32, insert: &str) -> Change {
        Change {
            from,
            to,
            insert: insert.encode_utf16().collect(),
        }
    }

    #[test]
    fn t_data_23_all_commit_orders_keep_three_pending_insertions() {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut text = "ab".encode_utf16().collect::<Vec<_>>();
            let mut clients = vec![text.clone(); 3];
            let mut log = Vec::new();
            let mut expected = "a".to_owned();
            for client in order {
                let chunk = ["😀", "x", "z"][client];
                let mut edit = Edit::new(2, vec![change(1, 1, chunk)]).unwrap();
                for committed in &log {
                    edit = edit.map(committed, false).unwrap();
                }
                text = edit.apply(&text).unwrap();
                expected.push_str(chunk);
                assert_eq!(String::from_utf16_lossy(&text), format!("{expected}b"));
                for replica in &mut clients {
                    *replica = edit.apply(replica).unwrap();
                    assert_eq!(*replica, text);
                }
                log.push(edit);
            }
        }
    }

    #[test]
    fn every_pair_of_replacements_converges_and_preserves_interior_insertions() {
        let start = [97, 98, 99, 100];
        let edits = |s| {
            (0..=4).flat_map(move |from| {
                (from..=4).map(move |to| Edit::new(4, vec![change(from, to, s)]).unwrap())
            })
        };
        for a in edits("X").chain(edits("")) {
            for b in edits("Y").chain(edits("")) {
                assert_eq!(
                    a.map(&b, true).unwrap().apply(&b.apply(&start).unwrap()),
                    b.map(&a, false).unwrap().apply(&a.apply(&start).unwrap())
                );
            }
        }
        let delete = Edit::new(4, vec![change(0, 4, "")]).unwrap();
        let inside = Edit::new(4, vec![change(1, 2, "!")]).unwrap();
        assert_eq!(
            inside.map(&delete, false).unwrap().apply(&[]).unwrap(),
            [33]
        );
    }

    #[test]
    fn ranges_include_the_start_exclude_the_end_and_collapse_on_delete() {
        let edit = Edit::new(
            6,
            vec![
                change(0, 0, "😀"),
                change(1, 1, "<"),
                change(3, 3, "."),
                change(5, 5, ">"),
            ],
        )
        .unwrap();
        let range = |edit: &Edit, a, b| {
            (
                edit.position(a, false).unwrap(),
                edit.position(b, false).unwrap(),
            )
        };
        assert_eq!(range(&edit, 1, 5), (3, 9));
        assert_eq!(edit.position(1, true), Ok(4));
        let delete = Edit::new(11, vec![change(2, 10, "")]).unwrap();
        assert_eq!(range(&delete, 3, 9), (2, 2));
        assert_eq!(Edit::new(1, vec![change(0, 2, "")]), Err(Error::Invalid));
        assert_eq!(
            Edit::new(3, vec![change(0, 2, ""), change(1, 3, "")]),
            Err(Error::Invalid)
        );
    }
}
