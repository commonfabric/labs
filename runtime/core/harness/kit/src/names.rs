//! The table of HTEST-16: each tool name of this design that today's harness
//! writes another way.
//!
//! A scenario names tools as this design does. Where a harness under test
//! writes another name, its driver gives the kit a table, and the kit
//! writes the harness's name into each scripted reply and reads this
//! design's name out of each recorded request.

/// One row of the table: a tool's name in this design, and the name the
/// harness under test uses for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Renamed {
    /// The name in this design.
    pub design: &'static str,
    /// The name the harness under test uses.
    pub harness: &'static str,
    /// The requirement that states the design's name.
    pub requirement: &'static str,
}

/// The names that changed between today's harness and this design.
///
/// AGENT-16 names the loop's four tools. Today's harness names two of them
/// as this design does, `submit_result` and `report_progress`, so they have
/// no row. The tools of the sandbox provider and of the web provider are
/// `bash`, `read_file`, `write_file`, `edit_file`, `view_image` (TOOL-21),
/// and `web_fetch` (TOOL-27), the names today's harness uses, so they have
/// no row either.
pub const TODAY: &[Renamed] = &[
    Renamed {
        design: "finish",
        harness: "finish_task",
        requirement: "AGENT-16",
    },
    Renamed {
        design: "delegate",
        harness: "delegate_task",
        requirement: "AGENT-16",
    },
];

/// A table of names for one harness under test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NameTable {
    rows: &'static [Renamed],
}

impl NameTable {
    /// The table for a harness that names every tool as this design does.
    pub const fn same() -> Self {
        Self { rows: &[] }
    }

    /// The table for today's harness.
    pub const fn today() -> Self {
        Self { rows: TODAY }
    }

    /// The table's rows.
    pub fn rows(&self) -> &'static [Renamed] {
        self.rows
    }

    /// The name the harness under test uses for the tool this design names
    /// `design`.
    pub fn to_harness<'a>(&self, design: &'a str) -> &'a str {
        self.rows
            .iter()
            .find(|row| row.design == design)
            .map_or(design, |row| row.harness)
    }

    /// The name this design gives the tool the harness under test names
    /// `harness`.
    pub fn to_design<'a>(&self, harness: &'a str) -> &'a str {
        self.rows
            .iter()
            .find(|row| row.harness == harness)
            .map_or(harness, |row| row.design)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todays_table_maps_each_changed_name_both_ways() {
        let table = NameTable::today();
        assert_eq!(table.to_harness("finish"), "finish_task");
        assert_eq!(table.to_design("finish_task"), "finish");
        assert_eq!(table.to_harness("delegate"), "delegate_task");
        assert_eq!(table.to_design("delegate_task"), "delegate");
    }

    #[test]
    fn a_name_with_no_row_is_unchanged() {
        let table = NameTable::today();
        assert_eq!(table.to_harness("submit_result"), "submit_result");
        assert_eq!(table.to_design("read_file"), "read_file");
        assert_eq!(NameTable::same().to_harness("finish"), "finish");
    }

    #[test]
    fn no_name_appears_in_two_rows() {
        for (index, row) in TODAY.iter().enumerate() {
            for other in &TODAY[index + 1..] {
                assert_ne!(row.design, other.design);
                assert_ne!(row.harness, other.harness);
            }
            assert_ne!(row.design, row.harness);
        }
    }
}
