//! The compiler's version, which the source record of each plan names
//! (PLAN-96). It is no part of a plan or its hash.

/// The changes of plans that have no file in `plan-changes/`. This list is
/// closed. A new change adds a file there, as the folder's `README.md` says, so
/// that two changes written at the same time do not conflict in git.
///
/// No line is ever removed or changed. Stored plans name these versions, and a
/// lower count would give a version out a second time.
///
/// A server compiles the source of a refused plan again only if its compiler has
/// a higher version than the one that made the plan (LIFE-99).
const PLAN_CHANGES: &[&str] = &[
    "The compiler has a version.",
    "A tuple has a type of its own beside a record with the same types.",
    "A freshness interval of less than one minute is refused.",
    "A private field can be exported under its own name.",
    "`isSyncing` accepts a member of a referenced instance.",
    "Dates are read and written by a module that also holds `Temporal`.",
    "A lock keeps its number for the input of a response.",
    "A derived value can read the start of a period with `time`.",
    "A function in a pattern body takes only the context values that it uses.",
    "A child cannot take a list whose rows have no fields and no `interface`.",
    "A handler can hold each form of loop, with `break` and `continue`.",
    "A row repeats nothing for a check that the rows of its list share.",
    "A match has the groups of its regular expression, and a condition takes operands of any type.",
    "`src` takes only a stored file.",
    "The lock names requests and applied references by what holds them.",
    "A handler takes no state field that it does not use.",
    "A private value is refused for a component property that takes public data only.",
    "A search over a filtered or mapped collection can read an index.",
    "An editor can be bound to a private text.",
    "A request or an event on a page can read a whole list and a wished input.",
    "A `switch` takes a plain string or number, and any statement can return.",
    "Each call of a generic function has the types of its own type arguments.",
    "The lock names searches, required integrity and the instances of a handler.",
    "A row can use more shared values than a function has parameters.",
    "A function in a handler can create an instance.",
    "The lock names the `fetch` calls of a handler.",
    "A request that only a function with a parameter reads has a query of its own. [refused]",
    "Local arrays are changed in place, and arrays and records are read by index and with a rest.",
    "Names in a contract's shape are quoted as JSON.",
    "Casing follows Unicode 18.",
    "A name in the lock keeps every character of an identifier.",
    "A handler can add to one list in several places.",
    "A plan states the names of the arguments of its verbs and of the verbs it calls.",
    "A handler can `push` to a list that it takes from its state by name.",
    "A function can end with an assignment, and with a call that gives no value.",
    "An event arrow passes values that the event sends by their own names. [refused]",
]; // Closed. Add a file to `plan-changes/` instead.

const _: () = assert!(
    PLAN_CHANGES.len() == 36,
    "`PLAN_CHANGES` is closed. Move your line to a file of its own, \
     `runtime/core/compiler/plan-changes/<pull request number>.txt`."
);

/// The compiler's version: the number of changes in `PLAN_CHANGES` and in
/// `plan-changes/`. A higher one is a later compiler.
pub const VERSION: u32 = PLAN_CHANGES.len() as u32 + FILES;

/// How many files `plan-changes/` holds, which `build.rs` counts.
const FILES: u32 = match u32::from_str_radix(env!("PLAN_CHANGE_FILES"), 10) {
    Ok(files) => files,
    Err(_) => panic!("build.rs gives a number"),
};

/// Reads the version of a source record as a number. Returns `None` where it
/// names no version of this compiler, as for a plan that came with a release.
/// Compare two versions with [`is_older`] and not with `<`, which would call
/// `None` lower than every number.
pub fn recorded_version(version: &str) -> Option<u32> {
    match version {
        // Written by every compiler from before the list.
        "0.0.0" => Some(0),
        _ => version.parse().ok(),
    }
}

/// Returns true if both name a version and the first is from an older compiler.
/// A record without a version is neither older nor newer than another.
pub fn is_older(version: &str, than: &str) -> bool {
    recorded_version(version)
        .zip(recorded_version(than))
        .is_some_and(|(version, than)| version < than)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_from_before_the_list_is_older_than_this_compiler() {
        let current = VERSION.to_string();
        assert_eq!(recorded_version(&current), Some(VERSION));
        assert_eq!(recorded_version("0.0.0"), Some(0));
        assert!(is_older("0.0.0", &current));
        assert!(!is_older(&current, "0.0.0"));
        assert!(!is_older(&current, &current));
        assert!(is_older("9", "10"));
    }

    #[test]
    fn a_record_without_a_version_is_neither_older_nor_newer() {
        for version in ["release", "", "1.0"] {
            assert_eq!(recorded_version(version), None);
            assert!(!is_older(version, &VERSION.to_string()));
            assert!(!is_older("0.0.0", version));
        }
    }
}
