//! Checks what happens to the text in a tab when a new version of the pattern
//! replaces the one that the page shows (CLIENT-26).

use super::session_draft::{page, typed};
use super::*;
use commonfabric_core_compiler::CompiledPlan;

const NOTES: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Draft = { draft: PerSession<Default<string, "">> };
type List = Draft & { saved: Default<string, ""> };
const edit = handler<{ detail: { value: string } }, Draft>(({ detail }, s) => {
    s.draft = detail.value;
});
const save = handler<void, List>((_, s) => { s.saved = s.draft; s.draft = ""; });
export const ListView = pattern((s: PatternState<List>) => ({
    [UI]: <div title="First">
        <cf-input value={s.draft} oncf-input={edit(s)} />
        <button onClick={save(s)}>Save</button>
    </div>
}));
"#;

/// The same list without a field of the tab.
const WITHOUT_DRAFT: &str = r#"
import {
  type Default, handler, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type List = { saved: Default<string, ""> };
const save = handler<void, List>((_, s) => { s.saved = "Kept"; });
export const ListView = pattern((s: PatternState<List>) => ({
    [UI]: <div title="First"><button onClick={save(s)}>Save</button></div>
}));
"#;

/// Replaces a part of the source that exists.
fn with(source: &str, old: &str, new: &str) -> String {
    let changed = source.replace(old, new);
    assert_ne!(changed, source);
    changed
}

fn next_version(of: &CompiledPlan, source: &str) -> Box<CompiledPlan> {
    let next = compile_version(source, Some(of.updated_lock.clone())).unwrap();
    assert_ne!(next.plan_hash, of.plan_hash);
    next
}

/// A page, and the texts that it shows in the holes of its mounted template.
struct Page {
    core: BrowserCore,
    instance: u32,
    texts: BTreeMap<HoleId, String>,
    /// How often the page said that a typed text is gone.
    lost: usize,
    now: f64,
}

impl Page {
    fn open(first: First) -> Self {
        let mut page = Self {
            core: BrowserCore::default(),
            instance: 0,
            texts: BTreeMap::new(),
            lost: 0,
            now: 0.,
        };
        page.deliver(first);
        page
    }

    fn deliver(&mut self, first: First) {
        self.core.first(first).unwrap();
        self.tick();
    }

    fn tick(&mut self) {
        self.now += 1.;
        let changes = self.core.tick(self.now).unwrap().changes;
        self.paint(&changes);
    }

    fn paint(&mut self, changes: &[Change]) {
        for change in changes {
            match change {
                Change::Mount { instance, .. } => {
                    self.instance = *instance;
                    self.texts.clear();
                }
                Change::SetHole {
                    instance: InstanceRef::Explicit(id),
                    hole,
                    value,
                } if *id == self.instance => {
                    if let Value::Text(text) = &*value.value {
                        let text = String::from_utf8(text.index_key().to_vec());
                        self.texts.insert(*hole, text.unwrap());
                    }
                }
                Change::TextLost => self.lost += 1,
                _ => {}
            }
        }
    }

    fn submit(&mut self, gesture: Gesture) -> Option<Event> {
        self.now += 1.;
        let submission = self.core.submit(gesture, self.now).unwrap();
        self.paint(&submission.render.changes);
        submission.event
    }

    fn types(&mut self, text: &str) {
        assert!(self.submit(typed(self.instance, text)).is_none());
        assert_eq!(self.texts(), [text]);
    }

    fn saves(&mut self) -> Event {
        let press = Gesture {
            binding: 1,
            ..click(self.instance)
        };
        self.submit(press).expect("the server saves the text")
    }

    /// Delivers the answer to `event`, which a page of `version` sent. The
    /// answer to a committed event has the emptied field.
    fn answer(&mut self, version: &CompiledPlan, event: Event, outcome: Outcome) {
        let mut frame = settled(3, event.id.clone(), outcome.clone());
        if outcome == Outcome::Committed {
            let plan = decode_executable(&version.plan_bytes).unwrap();
            let labels = LabelDictionary::new();
            let (key, field) = event.session_values.fields.keys().next().unwrap();
            let ty = &plan.relations[&key.relation].fields[field].ty;
            let empty = Datum::new(Value::Text("".into()), labels.public());
            let slot = FieldUse {
                relation: key.relation,
                field: *field,
            };
            frame.deltas.push(ConfirmedDelta {
                session: vec![SessionResult {
                    event: event.id,
                    called: None,
                    plan: event.plan,
                    changes: commonfabric_core_exec::client::TabChanges {
                        fields: Some(vec![(
                            slot,
                            views::Field::pack(&plan, ty, &empty, &labels).unwrap(),
                        )]),
                        ..Default::default()
                    },
                }],
                window: None,
                subscription: 1,
                space_position: 2,
                user_position: None,
                request_id: None,
                policy: None,
                edits: vec![],
            });
        }
        self.core.frame(frame).unwrap();
        self.tick();
    }

    fn texts(&self) -> Vec<&str> {
        self.texts.values().map(String::as_str).collect()
    }
}

/// The baseline that the server sends for the new version of the page's pattern.
fn replacement(next: &CompiledPlan) -> First {
    let mut first = page(next, |_| {});
    first.sequence = 2;
    first.request_id = 2;
    first
}

#[test]
fn typed_text_stays_when_the_pattern_changes_around_it() {
    let first = compile_pattern(NOTES);
    let heading = with(NOTES, "First", "Second");
    let another_field = with(
        &with(
            NOTES,
            "type Draft = {",
            r#"type Draft = { note: PerSession<Default<string, "New">>;"#,
        ),
        "<cf-input",
        "<p>{s.note}</p><cf-input",
    );
    let another_default = with(
        NOTES,
        r#"Default<string, "">> };"#,
        r#"Default<string, "Eggs">> };"#,
    );
    for (source, shown) in [
        (heading, vec!["Milk"]),
        (another_field, vec!["Milk", "New"]),
        (another_default, vec!["Milk"]),
    ] {
        let mut page = Page::open(page(&first, |_| {}));
        page.types("Milk");
        page.deliver(replacement(&next_version(&first, &source)));
        let mut texts = page.texts();
        texts.sort();
        assert_eq!(texts, shown, "{source}");
        assert_eq!(page.lost, 0);

        // The next press sends the text that the page shows.
        let sent = page.saves().session_values.fields.into_values();
        let sent: Vec<_> = sent.map(|value| value.value).collect();
        assert!(
            sent.contains(&Value::Text("Milk".into()).into()),
            "{sent:?}"
        );
    }
}

#[test]
fn a_field_that_nobody_typed_into_shows_the_default_of_the_new_version() {
    let first = compile_pattern(NOTES);
    let source = with(
        NOTES,
        r#"Default<string, "">> };"#,
        r#"Default<string, "Eggs">> };"#,
    );
    let mut page = Page::open(page(&first, |_| {}));
    page.deliver(replacement(&next_version(&first, &source)));
    assert_eq!(page.texts(), ["Eggs"]);
}

/// The text belongs to the number of its field. The lock gives a removed number
/// to no other field.
#[test]
fn text_of_a_removed_field_reaches_no_other_field() {
    let first = compile_pattern(NOTES);
    let without = next_version(&first, WITHOUT_DRAFT);
    let another = next_version(&without, &with(NOTES, "draft", "title"));
    for (text, lost) in [("Milk", 1), ("", 0)] {
        let mut page = Page::open(page(&first, |_| {}));
        page.types("Milk");
        page.types(text);
        page.deliver(replacement(&another));
        assert_eq!(page.texts(), [""]);
        assert_eq!(page.lost, lost);

        // The person reads it once.
        let removed = next_version(&another, WITHOUT_DRAFT);
        let mut again = replacement(&next_version(&removed, &with(NOTES, "draft", "name")));
        again.sequence = 3;
        again.request_id = 3;
        page.deliver(again);
        assert_eq!(page.lost, lost);
    }
}

/// Every kind of text field counts, and so does a field without a default.
#[test]
fn a_person_learns_that_the_text_of_a_removed_field_is_gone() {
    let native = with(
        &with(
            NOTES,
            "<cf-input value={s.draft} oncf-input=",
            "<textarea value={s.draft} onInput=",
        ),
        "{ detail: { value: string } }, Draft>(({ detail }",
        "{ value: string }, Draft>((detail",
    );
    let optional = with(
        &with(
            NOTES,
            r#"draft: PerSession<Default<string, "">>"#,
            "draft?: PerSession<string>",
        ),
        r#"s.saved = s.draft; s.draft = "";"#,
        r#"s.saved = s.draft ?? ""; s.draft = undefined;"#,
    );
    for (source, event, member) in [
        (&native, "input", "value"),
        (&optional, "cf-input", "detail"),
    ] {
        let first = compile_pattern(source);
        let mut page = Page::open(page(&first, |_| {}));
        let gesture = typed(page.instance, "Milk");
        let payload = gesture
            .payload
            .into_values()
            .map(|value| (member.into(), value));
        page.submit(Gesture {
            event_type: event.into(),
            payload: payload.collect(),
            ..gesture
        });
        page.deliver(replacement(&next_version(&first, WITHOUT_DRAFT)));
        assert_eq!(page.lost, 1, "{source}");
    }
}

/// The next version takes no text in the field, but it takes the empty field.
#[test]
fn text_that_the_person_removed_is_not_called_lost() {
    let source = with(
        &with(
            &with(
                NOTES,
                r#"draft: PerSession<Default<string, "">>"#,
                "draft?: PerSession<string>",
            ),
            r#"s.saved = s.draft; s.draft = "";"#,
            r#"s.saved = `${s.draft ?? ""}`; s.draft = undefined;"#,
        ),
        "s.draft = detail.value;",
        r#"s.draft = detail.value === "" ? undefined : detail.value;"#,
    );
    let number = with(
        &with(
            &with(&source, "PerSession<string>", "PerSession<number>"),
            r#""" ? undefined : detail.value"#,
            r#""" ? undefined : detail.value.length"#,
        ),
        "value={s.draft}",
        r#"value={`${s.draft ?? ""}`}"#,
    )
    .replace(r#"s.draft ?? """#, "s.draft ?? 0");
    let first = compile_pattern(&source);
    let next = next_version(&first, &number);
    for (texts, lost) in [(&["Milk"][..], 1), (&["Milk", ""], 0)] {
        let mut page = Page::open(page(&first, |_| {}));
        for text in texts {
            assert!(page.submit(typed(page.instance, text)).is_none());
        }
        page.deliver(replacement(&next));
        assert_eq!(page.lost, lost, "{texts:?}");
    }
}

/// The answer to the press tells whether the text was saved.
#[test]
fn text_that_a_press_has_sent_is_not_called_lost() {
    let first = compile_pattern(NOTES);
    let mut page = Page::open(page(&first, |_| {}));
    page.types("Milk");
    page.saves();
    page.deliver(replacement(&next_version(&first, WITHOUT_DRAFT)));
    assert_eq!(page.lost, 0);
}

/// The answer to a press reaches a page that already shows the next version.
#[test]
fn a_press_that_ends_after_the_update_empties_or_keeps_the_text() {
    let first = compile_pattern(NOTES);
    let next = next_version(&first, &with(NOTES, "First", "Second"));
    for (answer, outcome, shown) in [
        ("committed", Outcome::Committed, ""),
        ("refused", refusal_outcome(), "Milk"),
        ("of an older version", Outcome::PlanChanged, "Milk"),
    ] {
        let mut page = Page::open(page(&first, |_| {}));
        page.types("Milk");
        let event = page.saves();
        page.deliver(replacement(&next));
        page.answer(&first, event, outcome);
        assert_eq!(page.texts(), [shown], "{answer}");
    }
}

/// Text that the person types into the new version is newer than the press.
#[test]
fn an_answer_to_an_older_press_does_not_empty_text_typed_after_the_update() {
    let first = compile_pattern(NOTES);
    let next = next_version(&first, &with(NOTES, "First", "Second"));
    let mut page = Page::open(page(&first, |_| {}));
    page.types("Milk");
    let event = page.saves();
    page.deliver(replacement(&next));
    page.types("Eggs");
    page.answer(&first, event, Outcome::Committed);
    assert_eq!(page.texts(), ["Eggs"]);
}

/// Two patterns can number their fields alike.
#[test]
fn text_reaches_neither_another_pattern_nor_another_instance() {
    let first = compile_pattern(NOTES);
    let next = next_version(&first, &with(NOTES, "First", "Second"));
    let mut opened = Page::open(page(&first, |_| {}));
    opened.types("Milk");
    let mut stranger = page(&next, |plan| {
        plan.header.lineage = LineageId([9; 32]);
    });
    stranger.sequence = 2;
    stranger.request_id = 2;
    opened.deliver(stranger);
    assert_eq!(opened.texts(), [""]);

    let mut opened = Page::open(page(&first, |_| {}));
    opened.types("Milk");
    let mut neighbor = page(&next, |_| {});
    neighbor.sequence = 2;
    neighbor.subscription.id = 2;
    neighbor.subscription.instance = vec![8; 32];
    opened.deliver(neighbor);
    // The page now shows both. The last mount is the neighbor.
    assert_eq!(opened.texts(), [""]);
}
