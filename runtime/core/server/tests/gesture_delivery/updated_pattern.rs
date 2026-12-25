//! Updates of a pattern while pages that show it hold text that nobody has
//! saved yet (CLIENT-7, CLIENT-26).

use super::*;
use commonfabric_core_compiler::PlanLock;

/// Opens the pages of a pattern whose source is saved. Only such a pattern can
/// be updated. Returns the revision of the source and its lock as well.
async fn open_saved(source: &str, signers: &[u8]) -> (Harness, PlanLock, u64) {
    let compiled = compile(source);
    let lock = compiled.updated_lock.clone();
    let app = Harness::install(compiled, signers).await;
    let space = super::installed::id(7);
    let (revision, lock) = socket::save_pattern(app.addr, space, &lock, 1, source).await;
    let app = app.restart(compile(source), signers).await;
    (app, lock, revision)
}

/// Replaces a part of the source that exists.
fn with(source: &str, old: &str, new: &str) -> String {
    let changed = source.replace(old, new);
    assert_ne!(changed, source);
    changed
}

/// Checks a text field and the text that the server computes from it.
fn shows(app: &Harness, draft: &str) {
    assert_eq!(app.view(0).one("cf-input").value, draft);
    assert_eq!(app.view(0).one("span").text, draft);
}

fn assert_committed(delivery: &Delivery) {
    let outcome = &delivery.outcome;
    let committed = matches!(outcome, Some(Outcome::Committed { .. }));
    assert!(committed, "{outcome:?}");
}

/// The person goes on with the draft in the new version, whether the page kept
/// its connection during the update or not.
#[tokio::test]
async fn a_typed_text_stays_in_the_next_version() {
    for source in draft_pages() {
        for connection in [true, false] {
            let (mut app, lock, revision) = open_saved(&source, &[1]).await;
            app.fire(0, edit("Bread")).await;
            shows(&app, "Bread");
            let next = with(&source, "<section>", r#"<section title="Next">"#);
            app.update(&next, lock, revision, connection).await;
            assert_eq!(app.view(0).one("section").attributes["title"], "Next");
            shows(&app, "Bread");

            app.fire(0, edit("Rolls")).await;
            shows(&app, "Rolls");
            assert_committed(&app.fire(0, click("Save draft")).await);
            assert_eq!(app.view(0).one("p").text, "Rolls");
            shows(&app, "");
            app.shutdown().await;
        }
    }
}

/// Only the text of the field that the new version no longer has goes away.
#[tokio::test]
async fn a_removed_field_takes_no_other_text_with_it() {
    for next in draft_pages() {
        let source = with(
            &with(
                &next,
                "type State = {",
                "type State = {\n  note: PerSession<string | undefined>;",
            ),
            "const save =",
            "const write = handler<{ detail: { value: string } }, Pick<State, \"note\">>(({ detail }, s) => {
  s.note = detail.value;
});

const save =",
        );
        let source = with(
            &source,
            "<p>",
            r#"<cf-input value={s.note ?? ""} oncf-input={write(s)} /><i>{s.note ?? ""}</i><p>"#,
        );
        for connection in [true, false] {
            let (mut app, lock, revision) = open_saved(&source, &[1]).await;
            app.fire(0, edit("Bread").nth(0)).await;
            app.fire(0, edit("With seeds").nth(1)).await;
            assert_eq!(app.view(0).one("span").text, "Bread");
            assert_eq!(app.view(0).one("i").text, "With seeds");
            app.update(&next, lock, revision, connection).await;
            shows(&app, "Bread");
            app.shutdown().await;
        }
    }
}

/// The server does not run a press of the older version any more. The text is
/// still there for the next press.
#[tokio::test]
async fn a_press_that_the_update_refuses_keeps_the_text() {
    for source in draft_pages() {
        let (mut app, lock, revision) = open_saved(&source, &[1]).await;
        app.fire(0, edit("Bread")).await;
        let save = app.submit(0, click("Save draft"));
        let next = with(&source, "<section>", r#"<section title="Next">"#);
        app.update(&next, lock, revision, true).await;
        let refused = app.settle(save).await.outcome;
        assert!(
            matches!(refused, Some(Outcome::Refused { .. })),
            "{refused:?}"
        );
        assert_eq!(app.view(0).one("cf-input").value, "Bread");
        assert_committed(&app.fire(0, click("Save draft")).await);
        assert_eq!(app.view(0).one("p").text, "Bread");
        shows(&app, "");
        app.shutdown().await;
    }
}

/// The server saved the text before the update, but its reply was lost.
#[tokio::test]
async fn a_text_that_was_saved_before_the_update_does_not_come_back() {
    for source in draft_pages() {
        let (mut app, lock, revision) = open_saved(&source, &[1]).await;
        app.fire(0, edit("Bread")).await;
        let save = app.submit(0, click("Save draft"));
        app.miss_reply(&save).await;
        let next = with(&source, "<section>", r#"<section title="Next">"#);
        app.update(&next, lock, revision, false).await;
        assert_committed(&app.settle(save).await);
        assert_eq!(app.view(0).one("p").text, "Bread");
        shows(&app, "");
        app.shutdown().await;
    }
}

/// The page of the author keeps a draft that only the author may read. It
/// reaches neither the server nor another person.
#[tokio::test]
async fn a_private_text_stays_in_the_page_of_its_author() {
    let (mut app, lock, revision) = open_saved(POLL, &[1, 2]).await;
    app.fire(0, edit("Noodles")).await;
    let next = with(
        POLL,
        "return { [UI]: <div>",
        r#"return { [UI]: <div title="Next">"#,
    );
    let brought = app.update(&next, lock, revision, true).await;
    assert_eq!(app.view(0).one("cf-input").value, "Noodles");
    assert_eq!(app.view(1).one("cf-input").value, "");
    let text: Vec<_> = "Noodles"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for values in brought {
        assert!(!values.windows(text.len()).any(|part| part == text));
    }
    for signer in [1, 2] {
        assert!(!app.receives(signer, "Noodles").await);
    }
    app.shutdown().await;
}

/// Encodes a list of values as a `subscribe` states them. Each one has its row,
/// its field, and a tag before its content.
fn stated(values: &[&[u8]]) -> Vec<u8> {
    let count = u32::try_from(values.len()).unwrap();
    [&count.to_le_bytes()[..], &values.concat()].concat()
}

/// The server cannot trust a page to state only values of its own fields. It
/// leaves out each other value, and takes the ones that have a place.
#[tokio::test]
async fn a_stated_value_needs_a_field_of_the_tab_in_this_instance() {
    // The server computes the second text of this page.
    let [_, source] = draft_pages();
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, edit("Bread")).await;
    let own = app.resumed_values(0).unwrap().split_off(4);
    // A text has its tag, its number of units, and two bytes for each.
    let field = own.len() - (1 + 4 + "Bread".len() * 2) - 4;
    let mut unknown = own.clone();
    unknown[field..field + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut elsewhere = own.clone();
    // The identifier of the row stands before the field, and depends on
    // the instance.
    elsewhere[field - 1] ^= 1;
    let boolean = [&own[..field + 4], &[1, 1]].concat();

    for foreign in [&unknown, &elsewhere, &boolean] {
        app.reconnect_stating(0, stated(&[foreign])).await;
        assert_eq!(app.view(0).one("span").text, "");
    }
    app.reconnect_stating(0, stated(&[&unknown, &own, &elsewhere]))
        .await;
    assert_eq!(app.view(0).one("span").text, "Bread");
    app.shutdown().await;
}

/// The page keeps a `Private` text back. A page that states one all the same
/// shows it to its own person only, as if the person had typed it there.
#[tokio::test]
async fn a_stated_private_text_reaches_nobody_else() {
    let private = &POLL[POLL.find("Confidential<Default").unwrap()..];
    let private = &private[..private.find("}]>>").unwrap() + 3];
    let public = with(POLL, private, r#"Default<string, "">"#);
    let mut twin = Harness::install(compile(&public), &[1]).await;
    twin.fire(0, edit("Noodles")).await;
    let values = twin.resumed_values(0).unwrap();
    assert!(!values.is_empty());
    twin.shutdown().await;

    let mut app = Harness::install(compile(POLL), &[1, 2]).await;
    app.reconnect_stating(0, values).await;
    assert_eq!(app.view(0).one("cf-input").value, "Noodles");
    app.fire(1, click("Claim")).await;
    assert_eq!(app.view(1).one("cf-input").value, "");
    for signer in [1, 2] {
        assert!(!app.receives(signer, "Noodles").await);
    }
    app.shutdown().await;
}
