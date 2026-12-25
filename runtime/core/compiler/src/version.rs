//! The compiler's version, which the source record of each plan names
//! (PLAN-96). It is no part of a plan or its hash.

/// One line for each change after which the compiler can give another plan for
/// the same source or refuse it, or the verifier can refuse an installed plan.
/// Add the line for a change at the end. Two changes that are written at the
/// same time then conflict in git, so each gets a version of its own.
///
/// Lines are only ever added. A revert keeps the line of the change it takes
/// back and adds one, because stored plans can already name that version.
///
/// A server compiles the source of a refused plan again only if its compiler has
/// a higher version than the one that made the plan (LIFE-99).
///
/// `deno task compare-row-plans` asks for a line where a pattern in this
/// repository shows the change. That their plans stay the same does not show
/// that every plan does, so when in doubt, add a line. Where a pattern shows a
/// looser label, other writers, a retired number, a refusal or a plan that only
/// one compiler makes, the line names these effects at its end, as in
/// `[integrity relaxed, writers]`.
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
];

/// The changes that installed patterns get without a save (LIFE-90). Each is a
/// line of the list above, with what a plan from before it lacks.
///
/// A server compiles the source of a running plan again if its compiler is
/// older than the last of these lines (LIFE-99). That is one compile for each
/// such pattern, and a page that is open loads again if its plan changes. So
/// add a line here only if installed patterns show a wrong result without it,
/// or if you measured on installed patterns that it saves enough work.
const INSTALLED_FIXES: &[(&str, &str)] = &[(
    "The compiler has a version.",
    "Each row of a list repeats work whose result all rows share.",
)];

/// The compiler's version. A higher one is a later compiler.
pub const VERSION: u32 = PLAN_CHANGES.len() as u32;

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

/// The first version whose plans have every fix in `INSTALLED_FIXES`.
pub fn last_installed_fix() -> u32 {
    let is_fix = |line: &&str| INSTALLED_FIXES.iter().any(|(fix, _)| fix == line);
    let last = PLAN_CHANGES.iter().rposition(is_fix);
    last.map_or(0, |line| line as u32 + 1)
}

/// Returns true if an installed plan of this version lacks one of the fixes. A
/// record without a version does not say so.
pub fn lacks_installed_fix(version: &str) -> bool {
    recorded_version(version).is_some_and(|version| version < last_installed_fix())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_fix_for_installed_patterns_is_a_line_of_the_list() {
        for (line, lacks) in INSTALLED_FIXES {
            assert!(PLAN_CHANGES.contains(line), "{line}");
            assert!(!lacks.is_empty(), "{line}");
        }
    }

    #[test]
    fn only_a_plan_from_before_the_last_fix_lacks_one() {
        let fix = last_installed_fix();
        assert!((1..=VERSION).contains(&fix));
        assert!(lacks_installed_fix("0.0.0"));
        assert!(lacks_installed_fix(&(fix - 1).to_string()));
        assert!(!lacks_installed_fix(&fix.to_string()));
        assert!(!lacks_installed_fix("release"));
    }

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
