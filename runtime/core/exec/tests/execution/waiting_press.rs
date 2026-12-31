//! Checks which presses wait for the answer to an earlier one, and what they
//! send afterwards (CLIENT-141).

use super::session_draft::{draft, session_change, typed};
use super::*;

const TOPICS: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Topic = { title: string };
type List = {
  topics: Default<Topic[], []>;
  title: PerSession<Default<string, "">>;
  note: PerSession<Default<string, "">>;
  short: PerSession<Default<boolean, false>>;
};
type Edit = { detail: { value: string } };
function listed(title: string) {
  const names: string[] = [];
  names.push(title);
  return names.join(", ");
}
const type = handler<Edit, List>(({ detail }, s) => { s.title = detail.value; });
const file = handler<{ title: string }, List>(({ title }, s) => {
  if (s.topics.length >= 20) return;
  s.topics.push({ title });
  s.title = "";
});
const pick = handler<void, List>((_, s) => {
  s.title = s.topics.length === 0 ? "first" : "next";
});
const use = handler<void, List>((_, s) => { s.topics.push({ title: s.title }); });
export const ListView = pattern((s: PatternState<List>) => {
  const filed = file(s);
  return { [UI]: <div>
    <cf-input value={s.title} oncf-input={type(s)} />
    <button onClick={() => filed({ title: s.title })}>1</button>
    <button onClick={() => filed({ title: s.title.trim() })}>2</button>
    <button onClick={() => filed({ title: s.note })}>3</button>
    <button onClick={() => filed({ title: "fixed" })}>4</button>
    <button onClick={() => filed({ title: s.short ? s.title : s.note })}>5</button>
    <button onClick={() => filed({ title: s.short ? s.note : "x" })}>6</button>
    <button onClick={() => filed({ title: listed(s.title) })}>7</button>
    <button onClick={pick(s)}>8</button>
    <button onClick={use(s)}>9</button>
  </div> };
});
"#;
const FILE: u32 = 1;
const FIXED: u32 = 4;
const PICK: u32 = 8;
const USE: u32 = 9;

struct Page {
    core: BrowserCore,
    plan: ExecutablePlan,
    instance: u32,
    sequence: u64,
    now: f64,
}

impl Page {
    /// Opens the page of a person who has typed "Milk".
    fn open() -> Self {
        Self::with_source(TOPICS)
    }

    fn with_source(source: &str) -> Self {
        let (first, compiled) = draft(source, |_| {});
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let sequence = first.sequence;
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let mounted = core.tick(1.).unwrap();
        let instance = mounted.changes.iter().find_map(|change| match change {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        });
        let mut page = Self {
            core,
            plan,
            instance: instance.unwrap(),
            sequence,
            now: 1.,
        };
        page.types("Milk");
        page
    }

    fn types(&mut self, text: &str) {
        self.now += 1.;
        let gesture = typed(self.instance, text);
        assert!(self.core.submit(gesture, self.now).unwrap().event.is_none());
    }

    /// Presses a button. `waited` is the number of a press that has waited.
    fn press(&mut self, binding: u32, waited: u32) -> Submission {
        self.now += 1.;
        let gesture = Gesture {
            binding,
            ..click(self.instance)
        };
        let mode = GestureMode::Commit { behind: 0, waited };
        self.core.gesture_with(gesture, self.now, mode, Ok).unwrap()
    }

    /// Delivers the answer to `event`, which leaves `title` in the tab.
    fn answer(&mut self, event: Event, title: &str) {
        self.sequence += 1;
        let labels = LabelDictionary::new();
        let mut frame = settled(self.sequence, event.id.clone(), Outcome::Committed);
        let text = Value::Text("Milk".into());
        let typed = (event.session_values.fields.iter())
            .find(|(_, value)| *value.value == text)
            .map(|(slot, _)| slot.clone());
        let (key, field) = typed.unwrap_or_else(Self::title);
        let value = Datum::new(Value::Text(title.into()), labels.public());
        let ty = &self.plan.relations[&key.relation].fields[&field].ty;
        let packed = views::Field::pack(&self.plan, ty, &value, &labels).unwrap();
        let slot = FieldUse {
            relation: key.relation,
            field,
        };
        frame
            .deltas
            .push(session_change(self.sequence, &event, slot, packed));
        self.core.frame(frame).unwrap();
        self.now += 1.;
        self.core.tick(self.now).unwrap();
    }

    /// The field that holds the typed text, as an event states it.
    fn title() -> (RowKey, FieldId) {
        let event = Self::open().press(USE, 0).event.unwrap();
        event.session_values.fields.into_keys().next().unwrap()
    }
}

/// The texts of the tab that an event states.
fn stated(event: &Event) -> Vec<Value> {
    (event.session_values.fields.values())
        .map(|datum| (*datum.value).clone())
        .collect()
}

#[test]
fn a_press_waits_if_its_argument_comes_from_a_field_that_can_change() {
    for (button, waits) in [
        (FILE, true),
        (2, true),
        (3, false),
        (FIXED, false),
        (5, true),
        (6, false),
        // The function changes an array of its own.
        (7, true),
    ] {
        let mut page = Page::open();
        let first = page.press(FILE, 0);
        assert!(first.event.is_some() && first.wait.is_none(), "{button}");
        let second = page.press(button, 0);
        assert_eq!(second.wait.is_some(), waits, "{button}");
        assert_eq!(second.event.is_none(), waits, "{button}");
        if let Some(wait) = second.wait {
            assert_eq!(wait.earlier, [first.event.unwrap().id], "{button}");
            assert_eq!(wait.repeats, button == FILE, "{button}");
        }
    }
}

/// Without a limit on the list the browser can already show the empty field.
/// A second press then sends that value if the server confirms it.
#[test]
fn a_press_can_send_the_value_that_a_prediction_showed() {
    let source = TOPICS.replace("if (s.topics.length >= 20) return;", "");
    let mut page = Page::with_source(&source);
    let first = page.press(FILE, 0).event.unwrap();
    let wait = page.press(FILE, 0).wait.unwrap();
    assert!(!wait.repeats);
    page.answer(first, "");
    let event = page.press(FILE, wait.number).event.unwrap();
    assert_eq!(event.id, wait.id);
    let title = event.arguments.values().next().unwrap();
    assert_eq!(*title.value, Value::Text("".into()));
}

#[test]
fn a_press_whose_argument_changed_sends_nothing() {
    let mut page = Page::open();
    let first = page.press(FILE, 0).event.unwrap();
    let wait = page.press(FILE, 0).wait.unwrap();
    page.answer(first, "");
    let again = page.press(FILE, wait.number);
    assert!(again.event.is_none() && again.wait.is_none());
    assert_eq!(again.render.changes, [Change::Outdated]);

    // The next press is a new one.
    page.types("Eggs");
    let next = page.press(FILE, 0).event.unwrap();
    assert_ne!(next.id, wait.id);
}

#[test]
fn a_lost_tab_result_cannot_send_the_same_title_twice() {
    let mut page = Page::open();
    let first = page.press(FILE, 0).event.unwrap();
    let wait = page.press(FILE, 0).wait.unwrap();
    let frame = settled(page.sequence + 1, first.id.clone(), Outcome::Committed);
    page.core
        .frame_from_host(frame, vec![], Default::default(), Some(&[true]))
        .unwrap();
    let paint = page.core.tick(page.now).unwrap();
    assert!(
        paint
            .changes
            .contains(&Change::Unreturned { event: first.id })
    );
    let again = page.press(FILE, wait.number);
    assert!(again.event.is_none() && again.wait.is_none());
    assert_eq!(again.render.changes, [Change::Outdated]);
}

#[test]
fn a_waiting_press_cannot_reach_another_button_in_the_same_region() {
    let page = TOPICS.replace(
        "</div>",
        r#"{s.title === "Milk" ? <button onClick={use(s)}>Use</button> : <button onClick={pick(s)}>Pick</button>}</div>"#,
    );
    let mut page = Page::with_source(&page);
    page.core.tick(page.now).unwrap();
    let region = InstanceRef::Region(Box::new(InstanceRef::Explicit(page.instance)), 0);
    let first = page.press(PICK, 0).event.unwrap();
    page.now += 1.;
    let press = page
        .core
        .submit(click_on(region.clone()), page.now)
        .unwrap();
    let wait = press.wait.unwrap();
    page.answer(first, "first");
    let retry = GestureMode::Commit {
        behind: 0,
        waited: wait.number,
    };
    let again = page
        .core
        .gesture_with(click_on(region), page.now + 1., retry, Ok)
        .unwrap();
    assert!(again.event.is_none() && again.wait.is_none());
    assert_eq!(again.render.changes, [Change::Outdated]);
}

#[test]
fn a_press_sends_the_value_that_the_earlier_one_left() {
    for typed_since in [false, true] {
        let mut page = Page::open();
        let first = page.press(PICK, 0).event.unwrap();
        let wait = page.press(USE, 0).wait.unwrap();
        assert!(!wait.repeats);
        if typed_since {
            page.types("Eggs");
        }
        page.answer(first, "next");
        let event = page.press(USE, wait.number).event.unwrap();
        assert_eq!(event.id, wait.id);
        assert_eq!(stated(&event), [Value::Text("next".into())]);
    }
}

#[test]
fn a_text_typed_after_a_press_cannot_be_the_source_of_its_argument() {
    let page = TOPICS.replace(
        "s.topics.push({ title });",
        "s.topics.push({ title: s.title + title });",
    );
    let mut page = Page::with_source(&page);
    let first = page.press(PICK, 0).event.unwrap();
    let wait = page.press(FIXED, 0).wait.unwrap();
    page.types("fixed");
    page.answer(first, "first");
    let event = page.press(FIXED, wait.number).event.unwrap();
    assert!(!event.provenance.arguments[0].1.typed);
}

#[test]
fn a_text_typed_before_the_press_is_the_one_that_it_sends() {
    let mut page = Page::open();
    page.press(PICK, 0);
    page.types("Eggs");
    let second = page.press(USE, 0);
    assert_eq!(stated(&second.event.unwrap()), [Value::Text("Eggs".into())]);
}

/// The host can give up a press, for example with its view.
#[test]
fn a_press_that_the_host_gave_up_holds_nothing_back() {
    let mut page = Page::open();
    let first = page.press(PICK, 0).event.unwrap();
    let second = page.press(USE, 0).wait.unwrap();
    let third = page.press(USE, 0).wait.unwrap();
    assert!(third.earlier.contains(&second.id));
    page.answer(first, "next");
    let event = page.press(USE, third.number).event.unwrap();
    assert_eq!(event.id, third.id);
}

#[test]
fn a_later_press_stays_behind_only_if_it_uses_the_same_values() {
    let mut page = Page::open();
    let first = page.press(PICK, 0).event.unwrap();
    let second = page.press(USE, 0).wait.unwrap();
    // It empties the field that the second press uses.
    let third = page.press(FIXED, 0).wait.unwrap();
    assert_eq!(third.earlier, [second.id]);
    page.answer(first, "next");
    page.press(USE, second.number).event.unwrap();
    assert!(page.press(FIXED, third.number).event.is_some());
}
