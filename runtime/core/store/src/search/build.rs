//! Builds a text index between the commits of a space (SEARCH-17).
//!
//! The open store holds the progress, so a commit of any of its writers knows
//! which rows the index has taken. A crash loses the progress and nothing
//! else: the entries start again, and the entry numbers (SEARCH-46) go on from
//! the block that the first start reserved.

use std::{
    collections::BTreeMap,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use commonfabric_core_ir::plan::PlanHash;
use rusqlite::params;

use super::{Index, RowKey};
use crate::binding::{Database, Error, Result, Row, Store, Writer};
use crate::schema::RelationKey;

/// The builds of a store by the number of their index.
pub(crate) type Builds = Arc<BTreeMap<u32, Build>>;

/// A text index whose rows are added in turns.
#[derive(Clone, Debug)]
pub struct Build {
    pub index: Index,
    pub definition: Arc<[u8]>,
    pub relation: RelationKey,
    phase: Phase,
    /// The rows of the next transaction.
    rows: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// The storage of an interrupted build has to go first.
    Clear,
    /// The rows up to this identifier have an entry number.
    Number { after: Vec<u8>, end: i64 },
    /// The rows up to this entry number have entries. Those of the rows above
    /// `end` come from the commits that add them.
    Fill { through: i64, end: i64 },
}

/// How far the rows of a list have their numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum Numbered {
    /// All rows up to this identifier.
    Through(Vec<u8>),
    Done,
    /// The list has more rows than numbers were reserved. A commit without the
    /// index's hook can add rows, and so can a server of an earlier version.
    Short,
}

/// Who writes the entries of a row that a commit changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    /// The commit. The index has the row, or takes it from this commit.
    Commit,
    /// A build, which reads the row later as the commit leaves it.
    Build,
}

impl Build {
    const FIRST_ROWS: usize = 64;

    /// How long a transaction may hold the space. The size of the next one
    /// follows from the time of the last one.
    const HOLD: Duration = Duration::from_millis(20);

    /// Whether the index is for the searches of this plan.
    pub fn serves(&self, plan: PlanHash) -> bool {
        self.definition.get(32..64) == Some(&plan.0[..])
    }

    fn covers(&self, number: Option<i64>) -> Coverage {
        let (through, end) = match self.phase {
            Phase::Clear => return Coverage::Build,
            Phase::Number { end, .. } => (0, end),
            Phase::Fill { through, end } => (through, end),
        };
        match number {
            Some(n) if n <= through || n > end => Coverage::Commit,
            _ => Coverage::Build,
        }
    }

    fn resize(&mut self, elapsed: Duration) {
        self.rows = if elapsed > Self::HOLD {
            (self.rows / 2).max(1)
        } else if elapsed < Self::HOLD / 3 {
            (self.rows * 2).min(4096)
        } else {
            self.rows
        };
    }
}

/// The key of the entry numbers that a build reserved and has yet to give out.
fn reserved(relation: RelationKey) -> String {
    use std::fmt::Write;
    let mut key = String::from("text_numbers/");
    for byte in relation.lineage.0 {
        write!(key, "{byte:02x}").unwrap();
    }
    write!(key, "/{}", relation.relation.0).unwrap();
    key
}

fn keep(db: &Database, relation: RelationKey, numbers: &Range<i64>) -> Result<()> {
    let block = [numbers.start.to_le_bytes(), numbers.end.to_le_bytes()].concat();
    db.execute(
        "INSERT OR REPLACE INTO meta(k,v) VALUES (?,?)",
        params![reserved(relation), block],
    )?;
    Ok(())
}

/// The first and the last entry number of a relation's rows.
pub(crate) fn number_range(db: &Database, relation: RelationKey) -> Result<Option<(i64, i64)>> {
    let range = db.query(
        "SELECT min(n), max(n) FROM search_rows WHERE relation = ?",
        [relation.relation.0],
        |raw| Ok(raw.get::<_, Option<i64>>(0)?.zip(raw.get(1)?)),
    )?;
    Ok(range.into_iter().flatten().next())
}

fn last_number(db: &Database) -> Result<i64> {
    Ok(db
        .query(
            "SELECT seq FROM sqlite_sequence WHERE name='search_rows'",
            [],
            |r| r.get(0),
        )?
        .pop()
        .unwrap_or(0))
}

impl Store {
    /// Starts to build `index` in turns. A build that goes on already is left
    /// as it is. From here on every reader sees that the index is not ready.
    pub fn build_text_index(
        &mut self,
        index: Index,
        definition: &[u8],
        relation: RelationKey,
    ) -> Result<()> {
        if self.text_builds.contains_key(&index.id) {
            return Ok(());
        }
        let mut build = Build {
            index,
            definition: definition.into(),
            relation,
            phase: Phase::Clear,
            rows: Build::FIRST_ROWS,
        };
        build.phase = self.clear_text_build(&build)?;
        Arc::make_mut(&mut self.text_builds).insert(index.id, build);
        Ok(())
    }

    /// The indexes that are being built.
    pub fn text_builds(&self) -> impl Iterator<Item = &Build> {
        self.text_builds.values()
    }

    /// Ends the build of an index that no plan searches any more. Its storage
    /// is cleared like that of a retired index.
    pub fn stop_text_build(&mut self, id: u32) -> Result<()> {
        if Arc::make_mut(&mut self.text_builds).remove(&id).is_some() {
            self.text_build_ended = true;
            self.write(|w| w.start_text_reset(Index { id, fields: 1 }))?;
        }
        Ok(())
    }

    /// Whether a build has ended, or was stopped, since the last call. The
    /// searches that waited for it have another answer now.
    pub fn take_ended_text_build(&mut self) -> bool {
        std::mem::take(&mut self.text_build_ended)
    }

    /// The build whose turn it is.
    pub fn next_text_build(&mut self) -> Option<Build> {
        let builds = &self.text_builds;
        let next = builds.range(self.next_text_build..).next();
        let (&id, build) = next.or_else(|| builds.first_key_value())?;
        self.next_text_build = id.wrapping_add(1);
        Some(build.clone())
    }

    /// Takes one step of a build. `project` writes the entries of a row.
    /// Returns whether the build has ended.
    pub fn advance_text_build(
        &mut self,
        build: Build,
        mut project: impl FnMut(&Writer<'_>, &Row) -> Result<()>,
    ) -> Result<bool> {
        let start = Instant::now();
        let step = match &build.phase {
            Phase::Clear => self.clear_text_build(&build).map(Some),
            Phase::Number { after, end } => self.write(|w| {
                let (relation, end) = (build.relation, *end);
                let numbered =
                    w.number_text_rows(relation, after, Some(end), build.index, build.rows)?;
                Ok(Some(match numbered {
                    Numbered::Through(after) => Phase::Number { after, end },
                    // The numbers of all relations are one sequence.
                    Numbered::Done => Phase::Fill {
                        through: w
                            .write_op(|db| number_range(db, relation))?
                            .map_or(end, |(first, _)| first - 1),
                        end,
                    },
                    // The commits so far count on `end`, so the build starts
                    // again with a block for all rows.
                    Numbered::Short => Phase::Clear,
                }))
            }),
            &Phase::Fill { through, end } => {
                self.fill_text_build(&build, through, end, &mut project)
            }
        };
        let id = build.index.id;
        let builds = Arc::make_mut(&mut self.text_builds);
        match step {
            Ok(Some(phase)) => {
                let build = builds.get_mut(&id).expect("only a step ends a build");
                // Another phase costs something else for each row.
                if std::mem::discriminant(&build.phase) == std::mem::discriminant(&phase) {
                    build.resize(start.elapsed());
                } else {
                    build.rows = Build::FIRST_ROWS;
                }
                build.phase = phase;
                Ok(false)
            }
            Ok(None) => {
                builds.remove(&id);
                self.text_build_ended = true;
                Ok(true)
            }
            Err(Error::WalBudgetExceeded) if build.rows > 1 => {
                builds.get_mut(&id).expect("the build goes on").rows = build.rows / 2;
                Ok(false)
            }
            // One document exceeds even the ceiling of a commit. A search
            // reads the rows for good, as it does after a retirement.
            Err(Error::WalBudgetExceeded | Error::TextIndexRetired) => {
                builds.remove(&id);
                self.text_build_ended = true;
                self.write(|w| w.unpublish_text_site(build.index))?;
                Ok(true)
            }
            Err(error) => Err(error),
        }
    }

    /// Clears what an interrupted build left, and then reserves the numbers of
    /// the rows that the list holds now.
    fn clear_text_build(&mut self, build: &Build) -> Result<Phase> {
        if !self.reset_text_site(build.index.id)? {
            return Ok(Phase::Clear);
        }
        self.write(|w| {
            w.prepare_text_site(build.index, &build.definition)?;
            let end = w.reserve_text_numbers(build.relation)?;
            Ok(Phase::Number { after: vec![], end })
        })
    }

    fn fill_text_build(
        &mut self,
        build: &Build,
        through: i64,
        end: i64,
        project: &mut impl FnMut(&Writer<'_>, &Row) -> Result<()>,
    ) -> Result<Option<Phase>> {
        let batch = self.read(|s| s.text_backfill(build.relation, through, end, build.rows))?;
        let Some((through, rows)) = batch else {
            return self.write(|w| {
                w.publish_text_site(build.index, &build.definition)?;
                Ok(None)
            });
        };
        let fill = |w: &Writer<'_>| {
            rows.iter().try_for_each(|row| project(w, row))?;
            Ok(Some(Phase::Fill { through, end }))
        };
        // A row that does not fit an ordinary transaction gets the room of a commit.
        if build.rows == 1 {
            self.write_batch(fill)
        } else {
            self.write(fill)
        }
    }

    /// Resets an index that is not in use, and returns whether its storage is
    /// gone. The maintenance queue erases it in turns, so ask again until it is.
    pub fn reset_text_site(&mut self, id: u32) -> Result<bool> {
        let Some(reset) = self.read(|s| s.text_site_reset(id))? else {
            return Ok(true);
        };
        if !reset {
            self.write(|w| w.start_text_reset(Index { id, fields: 1 }))?;
        }
        if self.text_maintenance_holds(id) {
            return Ok(false);
        }
        self.finish_text_reset(id)?;
        Ok(true)
    }

    /// Starts the builds of these indexes again, after a commit that did not
    /// write their entries.
    pub(crate) fn restart_text_builds(&mut self, ids: impl IntoIterator<Item = u32>) {
        for id in ids {
            if self.text_builds.contains_key(&id) {
                let build = Arc::make_mut(&mut self.text_builds).get_mut(&id).unwrap();
                build.phase = Phase::Clear;
            }
        }
    }
}

impl Writer<'_> {
    /// Records that a commit takes its changes to this index.
    pub fn visit_text_site(&self, index: Index) {
        self.text_visits.borrow_mut().insert(index.id);
    }

    /// Tells who writes the entries of a row. A row that is new gets its number
    /// here if the index is being built.
    pub fn text_coverage(&self, index: Index, key: &RowKey, new: bool) -> Result<Coverage> {
        let Some(build) = self.text_builds.get(&index.id) else {
            // The storage of an interrupted build is of no use to anybody.
            let unfinished = self.write_op(|db| {
                db.query(
                    "SELECT ready IN (0,-2) FROM search_formats WHERE idx=?",
                    [index.id],
                    |r| r.get::<_, bool>(0),
                )
            })?;
            return Ok(if unfinished == [true] {
                Coverage::Build
            } else {
                Coverage::Commit
            });
        };
        // Before the first build of a list reserves its numbers, a new row is one
        // of those that it will number. A later build finds them numbered.
        if new && (build.phase != Phase::Clear || self.numbers_text_rows(build.relation)?) {
            self.change_text_number(key, true)?;
        }
        let number = self.write_op(|db| {
            Ok(db
                .query(
                    "SELECT n FROM search_rows WHERE relation=? AND id=?",
                    params![key.relation, key.id],
                    |r| r.get(0),
                )?
                .pop())
        })?;
        Ok(build.covers(number))
    }

    /// Starts the builds over changed relations again that the hook of this
    /// commit did not visit.
    pub(crate) fn check_text_builds(&self, changed: impl IntoIterator<Item = RelationKey>) {
        for relation in changed {
            for build in self.text_builds.values().filter(|b| b.relation == relation) {
                if !self.text_visits.borrow().contains(&build.index.id) {
                    self.restart_text_build(build.index.id);
                }
            }
        }
    }

    pub(crate) fn restart_text_build(&self, id: u32) {
        self.text_restarts.borrow_mut().insert(id);
    }

    /// The builds over `lineage`, with their definitions after the lineage.
    pub(crate) fn text_builds_of(&self, lineage: [u8; 32]) -> Vec<(Vec<u8>, u32)> {
        let of = |build: &&Build| build.definition.starts_with(&lineage);
        let site = |build: &Build| (build.definition[32..].to_vec(), build.index.id);
        self.text_builds.values().filter(of).map(site).collect()
    }

    /// Reserves a number for every row of the list and returns the last number
    /// that a row which is there already can have. A row that is added later
    /// gets a number above it.
    fn reserve_text_numbers(&self, relation: RelationKey) -> Result<i64> {
        let table = self.text_rows_table(relation)?;
        self.write_op(|db| {
            let last = last_number(db)?;
            let key = reserved(relation);
            let begun = db.query("SELECT 1 FROM meta WHERE k=?", [&key], |_| Ok(()))?;
            if !begun.is_empty() {
                return Ok(last);
            }
            let rows: i64 = db
                .query(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?
                .pop()
                .unwrap_or(0);
            let end = last + rows;
            if db.execute(
                "UPDATE sqlite_sequence SET seq=? WHERE name='search_rows'",
                [end],
            )? == 0
            {
                db.execute(
                    "INSERT INTO sqlite_sequence(name,seq) VALUES ('search_rows',?)",
                    [end],
                )?;
            }
            keep(db, relation, &(last + 1..end + 1))?;
            Ok(end)
        })
    }

    /// Whether a build has begun to number the rows of this list.
    fn numbers_text_rows(&self, relation: RelationKey) -> Result<bool> {
        if self.reserved_text_numbers(relation)?.is_some() {
            return Ok(true);
        }
        self.write_op(|db| {
            let any = db.query(
                "SELECT 1 FROM search_rows WHERE relation=? LIMIT 1",
                [relation.relation.0],
                |_| Ok(()),
            )?;
            Ok(!any.is_empty())
        })
    }

    /// The reserved numbers that no row has yet.
    pub(crate) fn reserved_text_numbers(
        &self,
        relation: RelationKey,
    ) -> Result<Option<Range<i64>>> {
        self.write_op(|db| {
            let block = db.query("SELECT v FROM meta WHERE k=?", [reserved(relation)], |r| {
                r.get::<_, [u8; 16]>(0)
            })?;
            Ok(block.first().map(|block| {
                let (start, end) = block.split_at(8);
                let number = |b: &[u8]| i64::from_le_bytes(b.try_into().unwrap());
                number(start)..number(end)
            }))
        })
    }

    /// Stores what is left of the reserved numbers, or forgets them after the
    /// last row.
    pub(crate) fn keep_text_numbers(
        &self,
        db: &Database,
        relation: RelationKey,
        numbers: Option<Range<i64>>,
        done: bool,
    ) -> Result<()> {
        match numbers {
            Some(_) if done => {
                db.execute("DELETE FROM meta WHERE k=?", [reserved(relation)])?;
                Ok(())
            }
            Some(numbers) => keep(db, relation, &numbers),
            None => Ok(()),
        }
    }
}
