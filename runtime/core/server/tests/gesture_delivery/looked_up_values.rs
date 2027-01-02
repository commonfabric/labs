//! Presses on a page that shows values of other instances.

use super::{given_inputs::Made, *};

/// A list of notes, each with an instance of its own.
const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, type InstanceRef, isUnavailable, pattern, type PatternState,
  UI, type Verb,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface Card { title: TITLE; rename: Verb<void> }
const rename = handler<void, { title: TITLE }>((_, s) => { s.title = "Second"; });
export const Note = pattern((s: PatternState<{ title: TITLE }>) => ({
  title: s.title, rename: rename(s), [UI]: <b>{s.title}</b>,
}));
interface Line { card: InstanceRef<Card>; liked: Default<boolean, false> }
interface State { lines: Default<Line[], []>; picked: Default<{ card: InstanceRef<Card> }[], []> }
const make = handler<void, State>((_, s) => {
  const card: InstanceRef<Card> = Note({ title: "First" });
  s.lines.push({ card });
});
const like = handler<{ line: Line }, State>(({ line }) => { line.liked = !line.liked; });
const turn = handler<{ line: Line }, State>(({ line }) => { line.card.rename(); });
const pick = handler<{ line: Line }, State>(({ line }, s) => { s.picked.push({ card: line.card }); });
PATTERNS
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={make(s)}>Make</button>
  {s.lines.map((line) => <p>LINE{line.liked ? "!" : ""}
    <button onClick={() => like(s)({ line })}>Like</button>
    <button onClick={() => turn(s)({ line })}>Rename</button>
    <button onClick={() => pick(s)({ line })}>Pick</button>
  </p>)}
  {s.picked.map((one) => <i>{isUnavailable(one.card.title) ? "" : one.card.title}</i>)}
</main> }));"#;

/// Opens the page for two people: as the main page of the space, and as the page
/// of another instance. Its rows name instances, so the directory evaluates it.
async fn pages(title: &str, line: &str) -> [Harness; 2] {
    pages_with("", title, line).await
}

/// As [`pages`], with `patterns` that the page can show.
async fn pages_with(patterns: &str, title: &str, line: &str) -> [Harness; 2] {
    pages_of(PAGE, patterns, title, line).await
}

/// As [`pages_with`], for another `page`.
async fn pages_of(page: &str, patterns: &str, title: &str, line: &str) -> [Harness; 2] {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let source = page.replace("PATTERNS", patterns).replace("TITLE", title);
    let source = source.replace("LINE", line);
    let source = source.replace("OWNER", &owner);
    let plan = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), &source, &plan);
    installed::writer(dir.path(), gesture::SPACE, 2);
    let main = Harness::start(dir, plan, &[1, 2]).await;
    [main, Made::of(&source, &[]).await.app]
}

async fn press(app: &mut Harness, button: &str) {
    let answer = app.fire(0, click(button)).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
}

/// The texts of the elements `tag` without those of their buttons.
fn shown(app: &Harness, person: usize, tag: &str) -> Vec<String> {
    let texts = texts(app.view(person), tag);
    let texts = texts.iter().map(|text| text.replace("LikeRenamePick", ""));
    texts.collect()
}

#[tokio::test]
async fn a_press_changes_a_line_with_a_field_of_an_instance_at_once() {
    for mut app in pages("string", "{line.card.title}").await {
        press(&mut app, "Make").await;
        let liked = app.submit(0, click("Like"));
        assert_eq!(shown(&app, 0, "p"), ["First!"]);
        app.settle(liked).await;
        for person in [0, 1] {
            assert_eq!(shown(&app, person, "p"), ["First!"]);
        }
        press(&mut app, "Rename").await;
        for person in [0, 1] {
            app.wait(person, |view| texts(view, "p")[0].starts_with("Second!"))
                .await;
        }
        let liked = app.submit(1, click("Like"));
        assert_eq!(shown(&app, 1, "p"), ["Second"]);
        app.settle(liked).await;
        for person in [0, 1] {
            assert_eq!(shown(&app, person, "p"), ["Second"]);
        }
        app.shutdown().await;
    }
}

/// The server draws an instance, and a pattern that reads a field of one. It does
/// so too for a page behind a router, which passes on none of what a browser can do.
#[tokio::test]
async fn a_page_shows_an_instance_and_a_pattern_with_a_field_of_it() {
    let shower = r#"const Shower = pattern((s: PatternState<{ card: InstanceRef<Card> }>) => ({
  [UI]: <em>{s.card.title}</em>,
}));"#;
    for (patterns, line) in [
        ("", "{line.card}"),
        (shower, "<Shower card={line.card}/>"),
        (shower, "{line.card}<Shower card={line.card}/>"),
    ] {
        for older in [false, true] {
            for mut app in pages_with(patterns, "string", line).await {
                if older {
                    app.reopen_older().await;
                }
                for (button, title, rest) in [
                    ("Make", "First", ""),
                    ("Like", "First", "!"),
                    ("Rename", "Second", "!"),
                ] {
                    press(&mut app, button).await;
                    let times = line.matches("card}").count();
                    let text = title.repeat(times) + rest + "LikeRenamePick";
                    for person in 0..2 {
                        app.wait(person, |view| texts(view, "p") == [text.as_str()])
                            .await;
                    }
                }
                app.shutdown().await;
            }
        }
    }
}

#[tokio::test]
async fn a_new_line_shows_at_once_a_field_that_the_page_has() {
    for mut app in pages("string", "{line.card.title}").await {
        press(&mut app, "Make").await;
        let picked = app.submit(0, click("Pick"));
        assert_eq!(shown(&app, 0, "i"), ["First"]);
        app.settle(picked).await;
        for person in [0, 1] {
            assert_eq!(shown(&app, person, "i"), ["First"]);
        }
        app.shutdown().await;
    }
}

/// The lines do not show the title, so the page does not have it.
#[tokio::test]
async fn a_new_line_waits_for_a_field_that_the_page_lacks() {
    for mut app in pages("string", "A line").await {
        press(&mut app, "Make").await;
        let picked = app.submit(0, click("Pick"));
        assert!(shown(&app, 0, "i").is_empty());
        assert_eq!(shown(&app, 0, "p"), ["A line"]);
        app.settle(picked).await;
        for person in [0, 1] {
            assert_eq!(shown(&app, person, "i"), ["First"]);
        }
        app.shutdown().await;
    }
}

/// The page with a button that copies the title of an instance.
fn copying() -> String {
    let card = "picked: Default<{ card: InstanceRef<Card> }[], []>";
    let shown = r#"isUnavailable(one.card.title) ? "" : one.card.title"#;
    PAGE.replace(card, "picked: Default<{ text: string }[], []>")
        .replace("{ card: line.card }", "{ text: line.card.title }")
        .replace(shown, "one.text")
}

#[tokio::test]
async fn a_press_copies_at_once_a_field_that_the_page_has() {
    for (line, early) in [("{line.card.title}", vec!["First"]), ("A line", vec![])] {
        for mut app in pages_of(&copying(), "", "string", line).await {
            press(&mut app, "Make").await;
            let copied = app.submit(0, click("Pick"));
            assert_eq!(shown(&app, 0, "i"), early);
            app.settle(copied).await;
            for person in [0, 1] {
                assert_eq!(shown(&app, person, "i"), ["First"]);
            }
            app.shutdown().await;
        }
    }
}

/// As in the tests above, but a row can lack the instance. So can, in the second
/// page, the line from which the press takes it.
#[tokio::test]
async fn a_row_with_an_optional_instance_shows_a_field_once_the_page_has_it() {
    let optional = PAGE
        .replace(
            "{ card: InstanceRef<Card> }[]",
            "{ card?: InstanceRef<Card> }[]",
        )
        .replace(
            "isUnavailable(one.card.title) ? \"\" : one.card.title",
            "one.card?.title ?? \"none\"",
        );
    let both = optional
        .replace("interface Line { card:", "interface Line { card?:")
        .replace(
            "line.card.rename();",
            "const card = line.card; if (card) card.rename();",
        );
    for source in [optional, both] {
        for mut app in pages_of(&source, "", "string", "A line").await {
            press(&mut app, "Make").await;
            let picked = app.submit(0, click("Pick"));
            assert!(shown(&app, 0, "i").is_empty());
            app.settle(picked).await;
            for person in [0, 1] {
                assert_eq!(shown(&app, person, "i"), ["First"]);
            }
            let again = app.submit(0, click("Pick"));
            assert_eq!(shown(&app, 0, "i"), ["First", "First"]);
            app.settle(again).await;
            app.shutdown().await;
        }
    }
}

/// Only the first person may read the title. The others see that they may not.
#[tokio::test]
async fn a_page_gets_no_field_that_its_reader_may_not_read() {
    let line = r#"{isUnavailable(line.card.title) ? "Hidden" : line.card.title}"#;
    for mut app in pages("Confidential<string, Owner>", line).await {
        press(&mut app, "Make").await;
        app.wait(1, |view| !texts(view, "p").is_empty()).await;
        assert_eq!(shown(&app, 1, "p"), ["Hidden"]);
        assert!(!app.received(1, "First"));
        for (person, text) in [(0, "First"), (1, "Hidden")] {
            let liked = app.submit(person, click("Like"));
            if person == 0 {
                assert_eq!(shown(&app, 0, "p"), ["First!"]);
            }
            app.settle(liked).await;
            let mark = if person == 0 { "!" } else { "" };
            assert_eq!(shown(&app, person, "p"), [format!("{text}{mark}")]);
        }
        app.shutdown().await;
    }
}

/// An older page does not know the looked-up values.
#[tokio::test]
async fn an_older_page_gets_finished_lines() {
    for mut app in pages("string", "{line.card.title}").await {
        app.reopen_with(&["base", "computed-views", "computed-links"])
            .await;
        press(&mut app, "Make").await;
        let liked = app.submit(0, click("Like"));
        assert_eq!(shown(&app, 0, "p"), ["First"]);
        app.settle(liked).await;
        for person in [0, 1] {
            assert_eq!(shown(&app, person, "p"), ["First!"]);
        }
        app.shutdown().await;
    }
}

/// Greets each person with the name from their Home.
const GREETING: &str = r#"
import {
  type Default, handler, pattern, type PatternState, UI, type Wish,
} from "@commonfabric/pattern-language";
interface State { name?: Wish<string, "home", "title">; count: Default<number, 0> }
const more = handler<void, State>((_, s) => { s.count = s.count + 1; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={more(s)}>More</button><p>{s.name ?? "nobody"} {s.count}</p>
</main> }));"#;

/// Opens the page for two people, evaluated by the engine and, with a list of
/// instances, by the directory. Only the first person has a Home. Each page comes
/// with the root of that Home.
async fn greetings(source: &str, home: &str) -> [(Harness, [u8; 32]); 2] {
    let (page, compiled) = (compile(source), compile(home));
    let (main, other) = (Harness::seed(&page, &[1, 2]), tempfile::tempdir().unwrap());
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let [first, second] = [&main, &other].map(|dir| {
        install_source_in(dir.path(), 1, home, &compiled);
        installed::root(dir.path(), 1, &socket::key(1), &plan)
    });
    let main = Harness::start(main, page, &[1, 2]).await;
    let other = Made::beside(other, &[1, 2], &with_instances(source), &[]).await;
    [(main, first), (other.app, second)]
}

/// The page with a list of other instances. The directory evaluates it.
pub(super) fn with_instances(source: &str) -> String {
    source
        .replace("handler,", "handler, type InstanceRef,")
        .replace(
            "interface State {",
            "interface State { cards: Default<{ card: InstanceRef<{ title: string }> }[], []>;",
        )
        .replace(
            "[UI]: <main>",
            "[UI]: <main><ol>{s.cards.map((c) => <li>{c.card}</li>)}</ol>",
        )
}

#[tokio::test]
async fn a_press_changes_a_text_with_a_name_from_home_at_once() {
    for (mut app, _) in greetings(GREETING, HOME).await {
        for (person, before, after) in [(0, "Ada 0", "Ada 1"), (1, "nobody 1", "nobody 2")] {
            app.wait(person, |view| view.one("p").text == before).await;
            let more = app.submit(person, click("More"));
            assert_eq!(shown(&app, person, "p"), [after]);
            app.settle(more).await;
            assert_eq!(shown(&app, person, "p"), [after]);
        }
        app.shutdown().await;
    }
}

/// Adds a line with the name of the person, which no view shows.
const SIGNING: &str = r#"
import {
  type Default, handler, pattern, type PatternState, UI, type Wish,
} from "@commonfabric/pattern-language";
interface State { name?: Wish<string, "home", "title">; lines: Default<{ text: string }[], []> }
const sign = handler<void, State>((_, s) => { s.lines.push({ text: s.name ?? "nobody" }); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={sign(s)}>Sign</button>{s.lines.map((line) => <p>{line.text}</p>)}
</main> }));"#;

#[tokio::test]
async fn a_press_writes_at_once_a_name_from_home() {
    for (mut app, _) in greetings(SIGNING, HOME).await {
        for (person, lines) in [(0, vec!["Ada"]), (1, vec!["Ada", "nobody"])] {
            let signed = app.submit(person, click("Sign"));
            assert_eq!(shown(&app, person, "p"), lines);
            app.settle(signed).await;
            for person in [0, 1] {
                assert_eq!(shown(&app, person, "p"), lines);
            }
        }
        app.shutdown().await;
    }
}

/// An older page does not know the looked-up values.
#[tokio::test]
async fn an_older_page_waits_for_a_name_from_home() {
    for (mut app, _) in greetings(SIGNING, HOME).await {
        app.reopen_with(&["base", "computed-views", "computed-links"])
            .await;
        let signed = app.submit(0, click("Sign"));
        assert!(shown(&app, 0, "p").is_empty());
        app.settle(signed).await;
        assert_eq!(shown(&app, 0, "p"), ["Ada"]);
        app.shutdown().await;
    }
}

/// A Home whose name only the person in `ONLY` may read. It can offer another
/// name instead, which everybody may read.
const PRIVATE_HOME: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type Only = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: ONLY }];
interface State { title?: Confidential<string, Only>; open: Default<boolean, false> }
const name = handler<void, State>((_, s) => { s.title = "Ada"; });
const turn = handler<void, State>((_, s) => { s.open = !s.open; });
export default pattern((s: PatternState<State>) => ({
  title: s.open ? "Bea" : s.title, [UI]: <div>
  <button onClick={name(s)}>Name</button><button onClick={turn(s)}>Turn</button></div>,
}));"#;

/// The page with a private Home, and the Home, each opened by its two people or
/// by its owner.
async fn private_greetings() -> Vec<(Harness, Harness)> {
    let source = GREETING
        .replace("handler,", "handler, isUnavailable,")
        .replace(
            r#"s.name ?? "nobody""#,
            r#"isUnavailable(s.name) ? "hidden" : s.name ?? "nobody""#,
        );
    beside_private_home(&source).await
}

/// The pages of `source`, each with the private Home of the first person.
async fn beside_private_home(source: &str) -> Vec<(Harness, Harness)> {
    let second = format!("{:?}", socket::key(2).did().to_string());
    let home = PRIVATE_HOME.replace("ONLY", &second);
    let view = compile(&home);
    let view = view.updated_lock.views.active[&format!("{}.[UI]", view.root)];
    let mut pages = vec![];
    for (app, root) in greetings(source, &home).await {
        let owner = Harness::visit(app.addr, &[((installed::id(1), root), view, 1)]).await;
        pages.push((app, owner));
    }
    pages
}

/// The first person may not read the name that the first list shows, so its view
/// comes finished. Its rows take no room from those of the other list.
#[tokio::test]
async fn a_list_without_its_name_takes_no_room_from_another_list() {
    let second = format!("{:?}", socket::key(2).did().to_string());
    let home = PRIVATE_HOME.replace("ONLY", &second);
    let source = GREETING
        .replace("handler,", "handler, isUnavailable,")
        .replace("count: Default<number, 0> }", "count: Default<number, 0>;
  names: Default<{ text: string }[], []>; rows: Default<{ text: string }[], []> }")
        .replace("export default", r#"const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 30; i++) { s.names.push({ text: "n" }); s.rows.push({ text: "r" }); }
});
const mark = handler<void, State>((_, s) => { s.rows.push({ text: "marked" }); });
export default"#)
        .replace("<p>{s.name ?? \"nobody\"} {s.count}</p>", r#"<button onClick={fill(s)}>Fill</button>
  <button onClick={mark(s)}>Mark</button>
  {s.names.map((one) => <i>{isUnavailable(s.name) ? "hidden" : s.name}{one.text}</i>)}{s.rows.map((one) => <b>{one.text}</b>)}"#);
    for (mut app, _) in greetings(&source, &home).await {
        press(&mut app, "Fill").await;
        assert_eq!(shown(&app, 0, "i")[0], "hiddenn");
        let marked = app.submit(0, click("Mark"));
        assert_eq!(shown(&app, 0, "b").last().unwrap(), "marked");
        app.settle(marked).await;
        app.shutdown().await;
    }
}

/// The server computes the text, because its view also reads a name that the person
/// may not read. Only the tab has the list, and the page has the other name for the
/// lines. So the page puts the text together.
#[tokio::test]
async fn a_page_joins_a_name_with_a_list_of_the_tab_in_a_view_of_the_server() {
    let second = format!("{:?}", socket::key(2).did().to_string());
    let home = PRIVATE_HOME.replace("ONLY", &second).replace(
        r#"title: s.open ? "Bea" : s.title"#,
        r#"title: "Ada", secret: s.title"#,
    );
    let source = GREETING
        .replace("handler,", "handler, isUnavailable, type PerSession,")
        .replace(
            "count: Default<number, 0> }",
            r#"count: Default<number, 0>;
  secret?: Wish<string, "home", "secret">; lines: Default<{ text: string }[], []>;
  drafts: PerSession<Default<{ text: string }[], []>> }"#,
        )
        .replace(
            "export default",
            r#"const line = handler<void, State>((_, s) => { s.lines.push({ text: "!" }); });
const draft = handler<void, State>((_, s) => { s.drafts.push({ text: "" }); });
export default"#,
        )
        .replace(
            r#"<p>{s.name ?? "nobody"} {s.count}</p>"#,
            r#"<button onClick={line(s)}>Line</button>
  <button onClick={draft(s)}>Draft</button>
  <p>{`${s.name ?? "nobody"} ${s.drafts.length}`}</p>
  <b>{isUnavailable(s.secret) ? "hidden" : "open"}</b>
  {s.lines.map((one) => <i>{s.name}{one.text}</i>)}"#,
        );
    for (mut app, _) in greetings(&source, &home).await {
        press(&mut app, "Line").await;
        assert_eq!(
            [shown(&app, 0, "i"), shown(&app, 0, "b")],
            [["Ada!"], ["hidden"]]
        );
        assert_eq!(shown(&app, 0, "p"), ["Ada 0"]);
        app.submit(0, click("Draft"));
        assert_eq!(shown(&app, 0, "p"), ["Ada 1"]);
        app.shutdown().await;
    }
}

/// Presses the button that counts, as the first person. The page shows `early`
/// before the answer and `late` after it.
async fn count(app: &mut Harness, early: &str, late: &str) {
    let more = app.submit(0, click("More"));
    assert_eq!(shown(app, 0, "p"), [early]);
    app.settle(more).await;
    app.wait(0, |view| view.one("p").text == late).await;
}

#[tokio::test]
async fn a_name_that_the_person_may_no_longer_read_leaves_the_page() {
    for (mut app, mut owner) in private_greetings().await {
        press(&mut owner, "Name").await;
        for n in [0, 2] {
            press(&mut owner, "Turn").await;
            app.wait(0, |view| view.one("p").text == format!("Bea {n}"))
                .await;
            let counted = format!("Bea {}", n + 1);
            count(&mut app, &counted, &counted).await;
            press(&mut owner, "Turn").await;
            let hidden = [n + 1, n + 2].map(|n| format!("hidden {n}"));
            app.wait(0, |view| view.one("p").text == hidden[0]).await;
            count(&mut app, &hidden[0], &hidden[1]).await;
        }
        assert!(!app.received(0, "Ada"));
        app.shutdown().await;
    }
}

/// The Home of the first person offers a name that this person may not read. That
/// is not the same as a Home without a name.
#[tokio::test]
async fn a_name_that_the_person_may_not_read_does_not_look_missing() {
    for (mut app, mut owner) in private_greetings().await {
        press(&mut owner, "Name").await;
        app.wait(0, |view| view.one("p").text.starts_with("hidden"))
            .await;
        for (person, name) in [(0, "hidden"), (1, "nobody")] {
            press(&mut app, "More").await;
            let count = format!("{name} {}", person + 1);
            app.wait(person, |view| view.one("p").text == count).await;
        }
        assert!(!app.received(0, "Ada"));
        app.shutdown().await;
    }
}

/// A handler cannot tell a name that the person may not read from no name. The page
/// does not get such a name, and the press waits.
#[tokio::test]
async fn a_press_waits_for_a_name_that_the_person_may_not_read() {
    let source = SIGNING.replace("handler,", "handler, isUnavailable,");
    let shown_name = r#"<i>{isUnavailable(s.name) ? "hidden" : s.name}</i></main>"#;
    let source = source.replace("</main>", shown_name);
    for (mut app, mut owner) in beside_private_home(&source).await {
        press(&mut owner, "Name").await;
        let mut lines = vec![];
        for (name, offered) in [("nobody", "hidden"), ("Bea", "Bea"), ("nobody", "hidden")] {
            app.wait(0, |view| view.one("i").text == offered).await;
            let signed = app.submit(0, click("Sign"));
            let early = shown(&app, 0, "p");
            if name == "nobody" {
                assert_eq!(early, lines);
            }
            app.settle(signed).await;
            lines.push(name);
            assert_eq!(shown(&app, 0, "p"), lines);
            press(&mut owner, "Turn").await;
        }
        assert!(!app.received(0, "Ada"));
        app.shutdown().await;
    }
}

/// A Home with a list of names.
const NAMES: &str = r#"
import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface State { names: Default<{ name: string }[], []> }
const add = handler<void, State>((_, s) => { s.names.push({ name: "Ada" }); });
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 50; i++) s.names.push({ name: "Bo" });
});
export default pattern((s: PatternState<State>) => ({
  names: s.names.map((n) => ({ name: n.name })), [UI]: <div>
  <button onClick={add(s)}>Add</button><button onClick={fill(s)}>Fill</button></div>,
}));"#;

/// The items of a list from elsewhere count like rows.
#[tokio::test]
async fn a_page_gets_no_long_list_of_another_instance() {
    let wish = r#"names?: Wish<{ name: string }[], "home", "names">"#;
    let source = GREETING
        .replace(r#"name?: Wish<string, "home", "title">"#, wish)
        .replace(r#"s.name ?? "nobody""#, "s.names?.length ?? 0");
    let view = compile(NAMES);
    let view = view.updated_lock.views.active[&format!("{}.[UI]", view.root)];
    for (mut app, root) in greetings(&source, NAMES).await {
        let mut owner = Harness::visit(app.addr, &[((installed::id(1), root), view, 1)]).await;
        for (before, button, names, early) in [(0, "Add", 1, 1), (1, "Fill", 51, 1)] {
            press(&mut owner, button).await;
            app.wait(0, |view| view.one("p").text == format!("{names} {before}"))
                .await;
            let [early, late] = [early, before + 1].map(|count| format!("{names} {count}"));
            count(&mut app, &early, &late).await;
        }
        app.shutdown().await;
    }
}

/// The second person is a profile of the first one. Its Home offers a name of
/// its own and no color.
#[tokio::test]
async fn a_page_of_a_profile_shows_the_name_of_the_profile() {
    let source = GREETING
        .replace(
            "interface State {",
            r#"interface State { color?: Wish<string, "home", "color">;"#,
        )
        .replace(
            r#"s.name ?? "nobody""#,
            r#"s.name ?? "nobody"} {s.color ?? "no color""#,
        );
    let person = HOME.replace(r#"title: "Ada""#, r#"title: "Ada", color: "blue""#);
    let profile = HOME.replace("Ada", "Ada at work");
    let (dir, people) = (tempfile::tempdir().unwrap(), [(1, person), (2, profile)]);
    for (number, home) in people {
        let home = decode_executable(&compile(&home).plan_bytes).unwrap();
        installed::root(dir.path(), number, &socket::key(number), &home);
    }
    let source = with_instances(&source);
    let mut app = Made::beside(dir, &[1], &source, &[]).await.app;
    let profile = app.watch_as_profile("made", 2).await;
    assert_eq!(shown(&app, 0, "p"), ["Ada blue 0"]);
    assert_eq!(shown(&app, profile, "p"), ["Ada at work blue 0"]);
    let more = app.submit(profile, click("More"));
    assert_eq!(shown(&app, profile, "p"), ["Ada at work blue 1"]);
    app.settle(more).await;
    assert_eq!(shown(&app, profile, "p"), ["Ada at work blue 1"]);
    app.shutdown().await;
}

/// A Home with a button that makes a profile.
const PROFILE: &str = r#"
import {
  type Default, handler, type InstanceRef, pattern, type PatternState, UI, type Verb,
} from "@commonfabric/pattern-language";
interface Me { title: string; rename: Verb<void> }
const rename = handler<void, { title: string }>((_, s) => { s.title = "Bea"; });
export const Profile = pattern((s: PatternState<{ title: string }>) => ({
  title: s.title, rename: rename(s), [UI]: <b>{s.title}</b>,
}));
interface State { made: Default<{ me: InstanceRef<Me> }[], []> }
const make = handler<void, State>((_, s) => {
  const me: InstanceRef<Me> = Profile({ title: "Ada" });
  s.made.push({ me });
});
const turn = handler<void, State>((_, s) => { for (const { me } of s.made) me.rename(); });
export default pattern((s: PatternState<State>) => ({
  profile: s.made.at(0)?.me,
  [UI]: <div><button onClick={make(s)}>Make</button><button onClick={turn(s)}>Rename</button></div>,
}));"#;

#[tokio::test]
async fn a_page_shows_a_field_of_a_profile_at_once() {
    let wish = r#"who?: Wish<InstanceRef<{ title: string }>, "home", "profile">"#;
    let name = r#"s.who === undefined || isUnavailable(s.who.title) ? "nobody" : s.who.title"#;
    let source = GREETING
        .replace("handler,", "handler, type InstanceRef, isUnavailable,")
        .replace(r#"name?: Wish<string, "home", "title">"#, wish)
        .replace(r#"s.name ?? "nobody""#, name);
    let (page, home) = (compile(&source), compile(PROFILE));
    let dir = Harness::seed(&page, &[1, 2]);
    install_source_in(dir.path(), 1, PROFILE, &home);
    let plan = decode_executable(&home.plan_bytes).unwrap();
    let root = installed::root(dir.path(), 1, &socket::key(1), &plan);
    let view = home.updated_lock.views.active[&format!("{}.[UI]", home.root)];
    let mut app = Harness::start(dir, page, &[1, 2]).await;
    let mut home = Harness::visit(app.addr, &[((installed::id(1), root), view, 1)]).await;
    for (button, name) in [("Make", "Ada"), ("Rename", "Bea")] {
        press(&mut home, button).await;
        app.wait(0, |view| view.one("p").text.starts_with(name))
            .await;
        let count: u32 = if name == "Ada" { 0 } else { 2 };
        for (person, name) in [(0, name), (1, "nobody")] {
            let count = count + person as u32;
            app.wait(person, |view| {
                view.one("p").text == format!("{name} {count}")
            })
            .await;
            let more = app.submit(person, click("More"));
            assert_eq!(shown(&app, person, "p"), [format!("{name} {}", count + 1)]);
            app.settle(more).await;
            // The server can show no name while it is busy with the Home.
            app.wait(person, |view| {
                view.one("p").text == format!("{name} {}", count + 1)
            })
            .await;
        }
    }
    app.shutdown().await;
}

/// A press can change what the page looks up in its own space.
#[tokio::test]
async fn a_text_with_a_value_of_the_page_itself_waits() {
    let source = GREETING
        .replace(r#""home", "title""#, r#""space", "title""#)
        .replace(
            "({ [UI]:",
            "({ title: s.count > 0 ? \"some\" : \"none\", [UI]:",
        );
    let mut app = Harness::install(compile(&source), &[1]).await;
    shows_an_own_value_with_the_answer(&mut app).await;
    app.shutdown().await;
}

/// The Home reads a name that it offers itself. It also shows instances, so the
/// directory evaluates its page.
#[tokio::test]
async fn a_home_that_looks_up_its_own_value_waits() {
    let named = r#"({ title: s.count > 0 ? "some" : "none", [UI]:"#;
    let source = with_instances(&GREETING.replace("({ [UI]:", named));
    let (home, other) = (compile(&source), compile(GREETING));
    let dir = Harness::seed(&other, &[1]);
    install_source_in(dir.path(), 1, &source, &home);
    let plan = decode_executable(&home.plan_bytes).unwrap();
    let root = installed::root(dir.path(), 1, &socket::key(1), &plan);
    let view = home.updated_lock.views.active[&format!("{}.[UI]", home.root)];
    let server = Harness::start(dir, other, &[]).await;
    let mut home = Harness::visit(server.addr, &[((installed::id(1), root), view, 1)]).await;
    shows_an_own_value_with_the_answer(&mut home).await;
    server.shutdown().await;
}

async fn shows_an_own_value_with_the_answer(app: &mut Harness) {
    assert_eq!(shown(app, 0, "p"), ["none 0"]);
    let more = app.submit(0, click("More"));
    assert_eq!(shown(app, 0, "p"), ["none 0"]);
    app.settle(more).await;
    app.wait(0, |view| view.one("p").text == "some 1").await;
}
