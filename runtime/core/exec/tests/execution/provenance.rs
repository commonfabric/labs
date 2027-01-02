//! Checks what the page states about an event (CLIENT-140).

use super::*;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{Clause, IntegrityAtom, Stated};
use commonfabric_core_store::schema::Value as Stored;

fn only(people: &[&str]) -> Clause {
    people.iter().map(|&name| Atom::User(name.into())).collect()
}

/// A page with one card that only its reader knows of. Ben may read its number
/// too. Returns what the page states when the person presses the button.
fn press_private_card(plan: &ExecutablePlan, value: Stored, list: bool) -> (Provenance, u32) {
    let mut first = new_baseline::view(plan, 1, &[(1, 7)]);
    first.rows[0].row.fields = [(KEY.0, value)].into();
    first.rows[0].row.labels.existence = 1;
    first.rows[0].row.field_labels.insert(KEY.0, 2);
    let label = |people: &[&str]| Label {
        confidentiality: vec![only(people)],
        ..Default::default()
    };
    let classes = vec![(1, label(&["reader"])), (2, label(&["ben", "reader"]))];
    let mut core = BrowserCore::default();
    core.first_with_labels(first, classes).unwrap();
    let paint = core.tick(0.).unwrap();
    let button = if list {
        InstanceRef::Explicit(hole(&paint, 7))
    } else {
        new_baseline::opened(&paint)
    };
    let mut mount = &button;
    while let InstanceRef::Region(outer, _) = mount {
        mount = outer;
    }
    let InstanceRef::Explicit(mount) = *mount else {
        unreachable!()
    };
    let event = core.submit(click_on(button), 0.).unwrap().event.unwrap();
    (event.provenance, mount)
}

#[test]
fn a_press_states_its_control_and_the_limits_of_what_it_sends() {
    let (card, number) = (only(&["reader"]), only(&["ben", "reader"]));
    let list = new_baseline::cards(true);
    let part = new_baseline::open_card();
    for (plan, value, in_list) in [
        (list, Stored::Int(7), true),
        (part, Stored::Bool(true), false),
    ] {
        let (stated, mount) = press_private_card(&plan, value, in_list);
        let control = stated.control.unwrap();
        assert_eq!((control.subscription, control.node), (1, 0));
        assert_eq!((control.mount, control.template), (mount, TemplateId(1)));
        assert_eq!((control.space, control.instance), (vec![1], vec![2]));
        assert_eq!(control.plan, executable_hash(&plan).unwrap());
        assert_eq!(control.row, Some(Id::from_bytes([1; 32])));
        assert!(control.path.is_empty());
        let [(field, argument)] = &stated.arguments[..] else {
            panic!("the button sends one value")
        };
        assert_eq!(
            (*field, argument.from, argument.typed),
            (KEY.0, Some(KEY.0), false)
        );
        assert!(argument.limits.contains(&number));
        assert!(stated.trigger.contains(&card));
        // The button in the part is there only because of the value.
        assert_eq!(stated.trigger.contains(&number), !in_list);
    }
}

const CARDS: &str = r#"
import {
  type Default, handler, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
interface State {
  cards: { text: string }[];
  saved: Default<string, "">;
  done: Default<boolean, false>;
}
const save = handler<{ value: string }, State>(({ value }, s) => {
  s.saved = value;
});
const check = handler<{ checked: boolean }, State>(({ checked }, s) => {
  s.done = checked;
});
export const ListView = pattern((s: PatternState<State>) => {
  const keep = save(s);
  return {
    [UI]: <main>
      {s.cards.map((card) => (
        <section>
          <input value={card.text} onChange={save(s)} />
          <cf-checkbox title={card.text} oncf-change={check(s)} />
          <input onChange={save(s)} />
          <button onClick={() => keep({ value: card.text })}>Copy</button>
        </section>
      ))}
    </main>,
  };
});
"#;

/// The page that shows [`CARDS`] with one text of Ben, which only he and the
/// reader may read.
struct Card {
    core: BrowserCore,
    instance: u32,
    row: ConfirmedRow,
    /// The stored field with the text, and the column that shows it.
    text: u32,
    column: u32,
}

impl Card {
    fn new() -> Self {
        Self::show(CARDS, "Milk")
    }

    fn show(source: &str, initial: &str) -> Self {
        let (mut first, compiled) = session_draft::draft(source, |_| {});
        let lock = &compiled.updated_lock;
        let relation = lock.relations.active["entry#ListView.cards"];
        let text = lock.fields[&relation].active["text"];
        let mut row = confirmed(1, 1);
        row.relation = RelationId(relation);
        row.row.occurrence = Some(1u64.to_be_bytes().to_vec());
        row.row.fields = [(text, Stored::text(&initial.into()))].into();
        row.row.field_labels.insert(text, 1);
        first.rows.push(row.clone());
        let label = Label {
            confidentiality: vec![only(&["ben", "reader"])],
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: "ben".into(),
                message_id: None,
            }],
        };
        let mut core = BrowserCore::default();
        core.first_with_labels(first, vec![(1, label)]).unwrap();
        let paint = core.tick(1.).unwrap();
        let mut shown = paint.changes.iter().filter_map(|change| match change {
            Change::SetHole {
                instance: InstanceRef::Explicit(id),
                hole,
                value,
            } if *value.value == Value::Text(initial.into()) => Some((*id, *hole)),
            _ => None,
        });
        let (instance, hole) = shown.next().unwrap();
        let mut mounts = paint.changes.iter().filter_map(|change| match change {
            Change::Mount {
                instance: id,
                template,
                ..
            } if *id == instance => Some(*template),
            _ => None,
        });
        let template = mounts.next().unwrap();
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let column = plan.templates[&template].holes[&hole].field.0;
        Self {
            core,
            instance,
            row,
            text,
            column,
        }
    }

    fn sends(&mut self, binding: u32, event: &str, value: Option<Literal>) -> Stated {
        let name = match value {
            Some(Literal::Bool { .. }) => "checked",
            _ => "value",
        };
        let value = value.map(|value| (name.into(), GesturePayload::Literal(value)));
        let gesture = Gesture {
            binding,
            event_type: event.into(),
            payload: value.into_iter().collect(),
            ..click(self.instance)
        };
        let event = self.core.submit(gesture, 2.).unwrap().event.unwrap();
        let [(_, stated)] = &event.provenance.arguments[..] else {
            panic!("the control sends one value")
        };
        stated.clone()
    }

    fn enters(&mut self, text: &str) -> Stated {
        let value = Literal::String { value: text.into() };
        self.sends(0, "change", Some(value))
    }
}

#[test]
fn a_text_has_the_limits_of_every_text_that_its_field_was_given() {
    check_history(Card::new(), "Milk", "Milk and eggs", "");
    for kind in ["unknown", "range"] {
        let source = CARDS.replace("<input value=", &format!(r#"<input type="{kind}" value="#));
        check_history(Card::show(&source, "10"), "10", "20", "30");
    }
}

fn check_history(mut card: Card, original: &str, change: &str, public: &str) {
    let limits = vec![only(&["ben", "reader"])];
    let copied = Stated {
        limits: limits.clone(),
        from: Some(card.column),
        typed: false,
    };
    let edited = Stated {
        limits,
        ..Default::default()
    };
    assert_eq!(card.enters(original), copied);
    assert_eq!(card.enters(change), edited);

    // Everybody may read the next text, but the person has read the first one.
    let mut row = card.row.clone();
    row.row.version = 2;
    row.row.fields = [(card.text, Stored::text(&public.into()))].into();
    row.row.field_labels.clear();
    let mut frame = delta(2, vec![RowEdit::Put(Box::new(row))]);
    frame.deltas[0].policy = None;
    card.core.frame(frame).unwrap();
    card.core.tick(3.).unwrap();
    assert_eq!(card.enters(original), edited);
}

/// The label names Ben as the author, so the button sends his text, although
/// the person has entered the same one.
#[test]
fn a_copied_text_of_somebody_else_is_not_typed_if_the_person_entered_the_same() {
    let mut card = Card::new();
    let note = Literal::String {
        value: "Milk".into(),
    };
    assert!(card.sends(2, "change", Some(note)).typed);
    let copied = card.sends(3, "click", None);
    assert!(!copied.typed && copied.from.is_some());
    assert_eq!(copied.limits, [only(&["ben", "reader"])]);
}

#[test]
fn a_value_from_a_component_has_the_limits_of_all_that_the_component_shows() {
    let checked = Literal::Bool { value: true };
    let stated = Card::new().sends(1, "cf-change", Some(checked));
    let expected = Stated {
        limits: vec![only(&["ben", "reader"])],
        ..Default::default()
    };
    assert_eq!(stated, expected);
}

const NOTE: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Draft = { draft: PerSession<Default<string, "">> };
type Note = Draft & { saved: Default<string, ""> };
const edit = handler<{ detail: { value: string } }, Draft>(({ detail }, s) => {
    s.draft = detail.value;
});
const suggest = handler<void, Draft>((_, s) => { s.draft = "Milk"; });
const enter = handler<{ detail: { value: string } }, Note>(({ detail }, s) => {
    s.saved = detail.value;
});
const save = handler<{ text: string }, Note>(({ text }, s) => { s.saved = text; });
const store = handler<void, Note>((_, s) => { s.saved = s.draft; });
export const ListView = pattern((s: PatternState<Note>) => {
    const keep = save(s);
    return {
        [UI]: <div>
            <cf-input
                value={s.draft}
                oncf-input={edit(s)}
                oncf-submit={enter(s)}
            />
            <button onClick={() => keep({ text: s.draft })}>Save</button>
            <button onClick={suggest(s)}>Suggest</button>
            <button onClick={store(s)}>Store</button>
        </div>,
    };
});
"#;

/// The page that shows a [`NOTE`].
struct Page {
    core: BrowserCore,
    instance: u32,
    now: f64,
}

impl Page {
    fn new() -> Self {
        let (core, instance) = session_draft::mount_draft(NOTE, |_| {});
        Self {
            core,
            instance,
            now: 1.,
        }
    }

    /// Makes an event and returns what the page states about its one argument.
    fn event(&mut self, binding: u32, event_type: &str, text: Option<&str>) -> Option<Stated> {
        let text = text.map(|text| Literal::String { value: text.into() });
        // The compiler decides which of the two names a handler reads.
        let payload = ["detail", "value"]
            .into_iter()
            .zip(text.into_iter().cycle());
        let gesture = Gesture {
            binding,
            event_type: event_type.into(),
            payload: payload
                .map(|(name, text)| (name.into(), GesturePayload::Literal(text)))
                .collect(),
            ..click(self.instance)
        };
        self.now += 1.;
        let event = self.core.submit(gesture, self.now).unwrap().event?;
        let control = event.provenance.control.unwrap();
        assert_eq!(control.node, binding);
        let [(_, stated)] = &event.provenance.arguments[..] else {
            panic!("the note has one text")
        };
        assert!(stated.limits.is_empty());
        Some(stated.clone())
    }

    fn types(&mut self, text: &str) {
        assert_eq!(self.event(0, "cf-input", Some(text)), None);
    }

    /// Presses Enter in the field, and then the button. Returns what the page
    /// states about each text.
    fn saves(&mut self, text: &str) -> [Stated; 2] {
        let entered = self.event(1, "cf-submit", Some(text)).unwrap();
        [entered, self.event(2, "click", None).unwrap()]
    }

    fn presses_suggest(&mut self) {
        assert_eq!(self.event(3, "click", None), None);
    }
}

#[test]
fn only_a_text_input_can_state_that_a_value_was_typed() {
    let source = r#"
import {handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { saved: string };
const save = handler<{value: string}, State>(({value}, s) => { s.saved = value; });
export const ListView = pattern((s: PatternState<State>) => ({
    [UI]: <div>
        <input type="text" onChange={save(s)} />
        <input type="range" onChange={save(s)} />
        <input type="unknown" onChange={save(s)} />
    </div>
}));
"#;
    let (core, instance) = session_draft::mount_draft(source, |_| {});
    let mut page = Page {
        core,
        instance,
        now: 1.,
    };
    assert!(page.event(0, "change", Some("10")).unwrap().typed);
    assert!(!page.event(1, "change", Some("10")).unwrap().typed);
    assert!(page.event(2, "change", Some("10")).unwrap().typed);
}

#[test]
fn a_submit_input_distinguishes_fresh_text_from_a_literal() {
    let source = r#"
import {handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { saved: string };
const save = handler<{value: string}, State>(({value}, s) => { s.saved = value; });
export const ListView = pattern((s: PatternState<State>) => ({
    [UI]: <div>
        <cf-submit-input onSubmit={save(s)} />
        <cf-submit-input value="Milk" onSubmit={save(s)} />
    </div>
}));
"#;
    let (core, instance) = session_draft::mount_draft(source, |_| {});
    let mut page = Page {
        core,
        instance,
        now: 1.,
    };
    assert!(page.event(0, "submit", Some("Milk")).unwrap().typed);
    assert!(!page.event(1, "submit", Some("Milk")).unwrap().typed);
    assert!(!page.event(1, "submit", Some("Milk!")).unwrap().typed);
}

#[test]
fn a_text_is_typed_only_if_the_person_entered_all_of_it() {
    let typed = Stated {
        typed: true,
        ..Default::default()
    };
    let mut page = Page::new();
    page.types("Eg");
    page.types("Eggs");
    // The field is given the same text back, and it stays the person's own.
    assert_eq!(page.saves("Eggs"), [typed.clone(), typed.clone()]);
    page.types("");
    page.types("Bread");
    assert_eq!(page.saves("Bread"), [typed.clone(), typed]);

    page.presses_suggest();
    // The field and the button each send the column that the pattern filled.
    let copies = page.saves("Milk");
    assert!(copies.iter().all(|text| !text.typed && text.from.is_some()));
    // The person changed the text of somebody else, and nobody knows which part
    // they wrote.
    page.types("Milk!");
    assert_eq!(page.saves("Milk!"), copies);
    // The field has not been given this text yet.
    let [_, copied] = copies;
    assert_eq!(page.saves("Milk!!"), [Stated::default(), copied]);
}

#[test]
fn a_text_is_not_typed_if_the_field_had_another_one_before() {
    let mut page = Page::new();
    page.presses_suggest();
    page.types("");
    // The field is empty, but the pattern gave it a text before.
    page.types("Eggs");
    let [entered, copied] = page.saves("Eggs");
    assert!(!entered.typed && !copied.typed);
}

/// The server has no copy of the draft, so the event carries it.
#[test]
fn a_tab_field_that_an_event_carries_is_stated_too() {
    let mut page = Page::new();
    let stored = |page: &mut Page| {
        page.now += 1.;
        let press = Gesture {
            binding: 4,
            ..click(page.instance)
        };
        let event = page.core.submit(press, page.now).unwrap().event.unwrap();
        assert_eq!(event.provenance.arguments, []);
        assert_eq!(event.session_values.fields.len(), 1);
        let [stated] = &event.provenance.fields[..] else {
            panic!("the draft is the only tab field")
        };
        (
            stated.typed,
            page.core.stated_fields(&event.session_values.fields),
        )
    };
    page.types("Eggs");
    let (typed, again) = stored(&mut page);
    assert!(typed);
    // A new connection states the same for the value that it brings back.
    assert!(again[0].typed);
    page.presses_suggest();
    assert!(!stored(&mut page).0);
}

const PRIVATE_DRAFT: &str = r#"
import {
  type Confidential, type CurrentPrincipal, type Default, handler, pattern, type PatternState,
  type PerSession, UI,
} from "@commonfabric/pattern-language";
type Me = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface State {
  cards: { text: Confidential<string, Me> }[];
  draft: PerSession<Confidential<Default<string, "">, Me>>;
}
const take = handler<{ text: string }, State>(({ text }, s) => { s.draft = text; });
const store = handler<void, State>((_, s) => {
  const card = s.cards[0];
  if (card) card.text = s.draft;
});
export const ListView = pattern((s: PatternState<State>) => {
  const edit = take(s);
  return {
    [UI]: <main>
      <button onClick={store(s)}>Store</button>
      {s.cards.map((card) => (
        <button onClick={() => edit({ text: card.text })}>Edit</button>
      ))}
    </main>,
  };
});
"#;

/// The page can send this draft only from its own run of the handler. It
/// states the limits that the copied text brought into the draft.
#[test]
fn a_draft_has_the_limits_of_a_private_text_that_the_page_copied_into_it() {
    let (mut first, compiled) = session_draft::draft(PRIVATE_DRAFT, |_| {});
    for class in first.policy.bindings.values_mut() {
        *class = 1;
    }
    let lock = &compiled.updated_lock;
    let relation = lock.relations.active["entry#ListView.cards"];
    let text = lock.fields[&relation].active["text"];
    let mut row = confirmed(1, 1);
    row.relation = RelationId(relation);
    row.row.occurrence = Some(1u64.to_be_bytes().to_vec());
    row.row.fields = [(text, Stored::text(&"Milk".into()))].into();
    row.row.field_labels.insert(text, 1);
    first.rows.push(row);
    let own = Label {
        confidentiality: vec![only(&["reader"])],
        ..Default::default()
    };
    let mut core = BrowserCore::default();
    core.first_with_labels(first, vec![(1, own)]).unwrap();
    let paint = core.tick(1.).unwrap();
    let mounts: Vec<_> = (paint.changes.iter())
        .filter_map(|change| match change {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        })
        .collect();
    let [page, card] = mounts[..] else {
        panic!("the page shows one card: {mounts:?}")
    };
    assert!(core.submit(click(card), 2.).unwrap().event.is_none());
    let event = core.submit(click(page), 3.).unwrap().event.unwrap();
    let sent: Vec<_> = (event.session_values.fields.values())
        .map(|value| (*value.value).clone())
        .collect();
    assert_eq!(sent, [Value::Text("Milk".into())]);
    let expected = Stated {
        limits: vec![only(&["reader"])],
        ..Default::default()
    };
    assert_eq!(event.provenance.fields, [expected]);
}

/// CLIENT-143. The zone belongs to a different card from the one that the
/// person dragged. The source's reference and label travel together.
#[test]
fn a_drop_carries_the_shown_row_and_its_label_into_the_zone() {
    use commonfabric_core_exec::Reference;

    let source = r#"
import { handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Card { text: string }
interface State { cards: Card[] }
const move = handler<INPUT, State>((e, s) => { ROW.text = "Moved"; });
export const ListView = pattern((s: PatternState<State>) => ({
  [UI]: <main>{s.cards.map(card => <section>
    <cf-drag-source $cell={card}>{card.text}</cf-drag-source>
    <cf-drop-zone oncf-drop={move(s)}>{card.text}</cf-drop-zone>
  </section>)}</main>,
}));"#;
    for (input, access, nested) in [
        ("{ sourceCell: Card }", "e.sourceCell", false),
        (
            "{ detail: { sourceCell: Card } }",
            "e.detail.sourceCell",
            true,
        ),
    ] {
        let pattern = source.replace("INPUT", input).replace("ROW", access);
        let (mut first, compiled) = session_draft::draft(&pattern, |_| {});
        let lock = &compiled.updated_lock;
        let relation = lock.relations.active["entry#ListView.cards"];
        let text = lock.fields[&relation].active["text"];
        for (id, name) in [(1, "Milk"), (2, "Bread")] {
            let mut row = confirmed(id, 1);
            row.relation = RelationId(relation);
            row.row.occurrence = Some(u64::from(id).to_be_bytes().to_vec());
            row.row.fields = [(text, Stored::text(&name.into()))].into();
            if nested && id == 1 {
                row.row.labels.existence = 1;
            }
            first.rows.push(row);
        }
        let label = Label {
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: "ben".into(),
                message_id: None,
            }],
            ..Default::default()
        };
        let mut core = BrowserCore::default();
        core.first_with_labels(first, vec![(1, label)]).unwrap();
        let paint = core.tick(1.).unwrap();
        let row = |id| {
            Reference::Row(RowKey {
                relation: RelationId(relation),
                id: Id::from_bytes([id; 32]),
            })
        };
        let shown = |id| {
            paint
                .changes
                .iter()
                .find_map(|change| match change {
                    Change::SetHole {
                        instance, value, ..
                    } if *value.value == Value::Reference(row(id)) => {
                        Some((instance.clone(), value))
                    }
                    _ => None,
                })
                .expect("the drag source shows the row")
        };
        let (_, dragged) = shown(1);
        let (zone, _) = shown(2);
        let drop_on_zone = |reference| Gesture {
            event_type: "cf-drop".into(),
            handles: [("sourceCell".into(), reference)].into(),
            ..click_on(zone.clone())
        };
        assert!(matches!(
            core.submit(drop_on_zone(row(3)), 2.),
            Err(Refusal::Unavailable)
        ));
        let event = core
            .submit(drop_on_zone(row(1)), 3.)
            .unwrap()
            .event
            .unwrap();
        let argument = &event.arguments[&0];
        assert_eq!(argument.label, dragged.label);
        let cell = if nested {
            let Value::Record(detail) = &*argument.value else {
                panic!("the drop sends a detail record");
            };
            &detail[&0]
        } else {
            argument
        };
        assert_eq!(*cell.value, Value::Reference(row(1)));
        assert_eq!(cell.label, dragged.label);

        // The server finds the same row in either form of the argument.
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let ty = plan.handlers[&event.handler].argument_row_type;
        let args = Datum::new(
            Value::Record(event.arguments.clone()),
            argument.label.clone(),
        );
        assert_eq!(
            event_relations(&plan, ty, &args),
            Some([RelationId(relation)].into())
        );
        let mut rows = Vec::new();
        visit_event_rows(&plan, ty, &args, |key| {
            rows.push(Reference::Row(key.clone()))
        })
        .unwrap();
        assert_eq!(rows, [row(1)]);
    }
}
