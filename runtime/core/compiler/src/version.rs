//! The compiler's version, which the source record of each plan names
//! (PLAN-96). It is no part of a plan or its hash.

/// One line for each change after which the compiler can give another plan for
/// the same source. Add the line for a change at the end. Two changes that are
/// written at the same time then conflict in git, so each gets a version of
/// its own.
///
/// When in doubt, add a line. That the plans of the patterns in this repository
/// stay the same does not show that every plan does. Without the line, a server
/// takes what the compiler loosened for a change of the source, and refuses it.
pub const PLAN_CHANGES: &[&str] = &["The compiler has a version."];

/// The compiler's version. A server compares it with the one that a source
/// record names, to tell that an installed plan is from an older compiler.
pub const VERSION: u32 = PLAN_CHANGES.len() as u32;

/// Reads the version that a source record names. Returns `None` where it names
/// no version of this compiler, as for a plan that came with a release.
pub fn recorded_version(record: &str) -> Option<u32> {
    match record {
        // Records of plans from before the compiler had a version.
        "0.0.0" => Some(0),
        _ => record.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_without_a_version_is_older_than_this_compiler() {
        assert_eq!(recorded_version(&VERSION.to_string()), Some(VERSION));
        assert!(recorded_version("0.0.0") < Some(VERSION));
        for record in ["release", "", "1.0"] {
            assert_eq!(recorded_version(record), None);
        }
    }
}
