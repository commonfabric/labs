//! Notices for the places in a view that show no rows of a list of the tab.

use super::*;

const PAGE: &str = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
interface Guest { name: string }
interface Topic { title: string }
interface Friend { name: string }
interface State {
  heading: Default<string, "">;
  chosen: PerSession<Default<string, "">>;
  topics: Default<Topic[], []>;
  mine: PerUser<Default<Friend[], []>>;
  people: PerSession<Default<Guest[], []>>;
}
const Names = pattern((s: PatternState<{ list: Guest[] }>) => ({
  [UI]: <p>{s.list.map((guest) => <i>{guest.name}</i>)}</p>,
}));
const Friends = pattern((s: PatternState<{ list: Friend[] }>) => ({
  [UI]: <p>{s.list.map((friend) => <i>{friend.name}</i>)}</p>,
}));
export default pattern((s: PatternState<State>) => ({ [UI]: <main>SHOWN</main> }));"#;

/// The messages for `shown`.
fn notices(shown: &str) -> Vec<String> {
    let response = compile_in_process(&request(&PAGE.replace("SHOWN", shown)));
    let CompileResponse::Analyzed { diagnostics, .. } = response else {
        panic!("{response:?}")
    };
    diagnostics
        .into_iter()
        .filter(|d| d.rule == "CLIENT-142")
        .inspect(|d| assert_eq!(d.severity, Severity::Notice))
        .map(|d| d.message)
        .collect()
}

/// The server computes these rows and does not have the list.
#[test]
fn a_view_that_cannot_show_a_list_of_the_tab_has_a_notice() {
    for shown in [
        "{s.topics.map((topic) => <b>{topic.title} {s.people.length}</b>)}",
        "{s.people.map((guest) => <b>{guest.name} {s.heading}</b>)}",
        "{s.people.filter((guest) => s.topics.some((topic) => topic.title === guest.name)).map((guest) => <b>{guest.name}</b>)}",
        "<Names list={s.people} />",
    ] {
        let found = notices(shown);
        let [message] = &found[..] else {
            panic!("{shown}: {found:?}")
        };
        assert!(message.contains("`PerSession` list `people`"), "{message}");
    }
}

/// The page computes these from what the tab has.
#[test]
fn a_view_that_shows_a_list_of_the_tab_has_no_notice() {
    for shown in [
        "{s.people.map((guest) => <b>{guest.name} {s.chosen}</b>)}",
        "{s.people.length} {s.topics.length}",
        "{s.topics.map((topic) => <b>{topic.title} {s.mine.length}</b>)}",
        "<Friends list={s.mine} />",
    ] {
        assert_eq!(notices(shown), [""; 0], "{shown}");
    }
}
