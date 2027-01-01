//! States what the page knows about the origin of the values in an event: where
//! the control is, and which labels limit what the event tells the server.

use super::*;
use crate::render::{Given, Mounted, SlotRef, Typed, text_hash, text_payloads};
use commonfabric_core_kernel::{Confidentiality, IntegrityAtom, Stated};

/// What the page states about an event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provenance {
    /// Absent if the page no longer shows the control.
    pub control: Option<Control>,
    /// The limits of the rows and of the conditions around the control. They
    /// limit the fact that the event happened.
    pub trigger: Confidentiality,
    /// One entry for each argument, under its number.
    pub arguments: Vec<(u32, Stated)>,
    /// One entry for each tab field, in the order of [`Event::session_values`].
    pub fields: Vec<Stated>,
}

/// The place of a control on the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub subscription: u32,
    /// The number of the event binding in its template.
    pub node: u32,
    /// The number of the mounted element that contains the control.
    pub mount: u32,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub path: Vec<Step>,
    pub plan: PlanHash,
    pub template: TemplateId,
    pub row: Option<Id>,
}

/// A child that the page shows in a slot of the page or of another child.
pub(super) struct Part<'a> {
    pub in_page: bool,
    pub slot: SlotRef,
    pub root: &'a Mounted,
}

/// The mounts of one subscription, each under the number that its own renderer
/// gave it.
pub(super) struct Shown<'a> {
    pub page: Option<&'a Mounted>,
    pub parts: Vec<Part<'a>>,
}

impl<'a> Shown<'a> {
    fn roots(&self, in_page: bool) -> impl Iterator<Item = &'a Mounted> {
        let parts = self.parts.iter().map(|part| part.root);
        let page = self.page.filter(|_| in_page);
        page.into_iter().chain(parts.filter(move |_| !in_page))
    }

    /// The templates around `instance`, which is the last one of the first list.
    fn around(&self, mut in_page: bool, mut instance: InstanceRef) -> Vec<&'a Mounted> {
        let mut around = Vec::new();
        loop {
            let mut trail = Vec::new();
            let mut roots = self.roots(in_page);
            let root = roots.find(|root| root.trail(&instance, &mut trail));
            trail.append(&mut around);
            around = trail;
            let part = self.parts.iter().find(|part| {
                !in_page && root.is_some_and(|root| root.instance == part.root.instance)
            });
            let Some(part) = part else { return around };
            (in_page, instance) = (part.in_page, part.slot.instance.clone());
        }
    }

    /// Adds the labels of all that `root` and the children in it show.
    fn everything(&self, in_page: bool, root: &'a Mounted, labels: &mut Vec<TimedLabel>) {
        let mut nodes = Vec::new();
        root.collect_nodes(&mut nodes);
        for (instance, node) in nodes {
            labels.extend(node.presence().cloned());
            node.values().for_each(|value| nested(value, labels));
            self.children(in_page, instance, None, labels);
        }
    }

    /// Adds what the children in one slot of a template show, or in all of them.
    fn children(
        &self,
        in_page: bool,
        instance: &InstanceRef,
        slot: Option<u32>,
        labels: &mut Vec<TimedLabel>,
    ) {
        for part in &self.parts {
            if part.in_page == in_page
                && part.slot.instance == *instance
                && slot.is_none_or(|slot| slot == part.slot.slot)
            {
                self.everything(false, part.root, labels);
            }
        }
    }
}

fn nested(value: &Datum, labels: &mut Vec<TimedLabel>) {
    if !labels.contains(&value.label) {
        labels.push(value.label.clone());
    }
    for child in value.children() {
        nested(child, labels);
    }
}

/// Finds the element of an event binding, and what the page shows in it.
struct Element<'a, 'b> {
    shown: &'b Shown<'a>,
    in_page: bool,
    mount: &'a Mounted,
    /// How many event bindings come before the one that is looked for.
    before: Option<usize>,
    inside: bool,
    /// How many regions, lists and slots of the template have been passed.
    passed: (usize, usize, u32),
    labels: Vec<TimedLabel>,
    /// The tag and the source of the text that the control shows.
    tag: Option<(Text, Option<Attribute>)>,

    input_type: Option<Attribute>,
}

impl Element<'_, '_> {
    fn hole(&mut self, hole: HoleId) {
        if self.inside
            && let Some(value) = self.mount.shown(hole)
        {
            nested(value, &mut self.labels);
        }
    }

    /// Whether one of these event bindings is the one that is looked for.
    fn events(&mut self, count: usize) -> bool {
        let Some(before) = self.before else {
            return false;
        };
        self.before = before.checked_sub(count);
        self.before.is_none()
    }

    fn visit(&mut self, node: &TemplateNode) {
        match node {
            TemplateNode::Element {
                tag,
                attributes,
                events,
                children,
            }
            | TemplateNode::Component {
                component: tag,
                properties: attributes,
                events,
                children,
            } => {
                let found = self.events(events.len());
                if found {
                    let value = attributes.get(&Text::from("value"));
                    self.tag = Some((tag.clone(), value.cloned()));
                    self.input_type = attributes.get(&Text::from("type")).cloned();
                }
                let outer = self.inside;
                self.inside |= found;
                for hole in attributes.values().filter_map(|value| value.hole()) {
                    self.hole(hole);
                }
                children.iter().for_each(|child| self.visit(child));
                self.inside = outer;
            }
            TemplateNode::Fragment { children } => {
                children.iter().for_each(|child| self.visit(child));
            }
            TemplateNode::Guest { frame, events } => {
                let found = self.events(events.len());
                let outer = self.inside;
                self.inside |= found;
                for hole in frame.bindings.iter().filter_map(|binding| binding.hole) {
                    self.hole(hole);
                }
                self.inside = outer;
            }
            TemplateNode::Hole { hole } => self.hole(*hole),
            TemplateNode::Region { selector, .. } => {
                self.hole(*selector);
                let region = self.mount.region(self.passed.0);
                self.passed.0 += 1;
                self.whole(region);
            }
            TemplateNode::List { .. } => {
                let items = self.mount.items(self.passed.1);
                self.passed.1 += 1;
                items.for_each(|item| self.whole(Some(item)));
            }
            TemplateNode::Application { .. } | TemplateNode::MemberView { .. } => {
                if let TemplateNode::MemberView { member, .. } = node {
                    self.hole(*member);
                }
                let slot = self.passed.2;
                self.passed.2 += 1;
                if self.inside {
                    let (shown, mount) = (self.shown, self.mount);
                    shown.children(self.in_page, &mount.instance, Some(slot), &mut self.labels);
                }
            }
            TemplateNode::Text { .. } => {}
        }
    }

    fn whole(&mut self, mount: Option<&Mounted>) {
        if self.inside
            && let Some(mount) = mount
        {
            self.shown.everything(self.in_page, mount, &mut self.labels);
        }
    }
}

/// A pressed control, and what the page showed there.
pub(super) struct Pressed {
    control: Control,
    around: Vec<TimedLabel>,
    /// What the element of the control shows.
    element: Vec<TimedLabel>,
    text: Option<TextField>,
}

/// The text field to which a control belongs.
struct TextField {
    /// The names under which its events send the text.
    payloads: &'static [&'static [u8]],
    /// The control accepts text that the person types.
    accepts_text: bool,
    /// The pattern supplied a nonempty constant instead of a hole.
    prefilled: bool,
    /// The values supplied through a hole.
    given: Option<Given>,
    /// The column of the text that the field has from the pattern now.
    column: Option<FieldId>,
    now: Option<Datum>,
}

impl BrowserCore {
    /// Describes the control of a gesture as the page showed it at `made`
    /// baselines.
    pub(super) fn pressed(&self, gesture: &Gesture, made: u32) -> Option<Pressed> {
        let place = self.occurrence(&gesture.instance, made)?;
        let id = place.subscription;
        let (page, trees) = self.page(id, made)?;
        let (shown, in_page, instance) = trees.shown(id, page.root(id), &gesture.instance)?;
        let around = shown.around(in_page, instance);
        let mount = *around.last()?;
        let plan = self.plans.get(&place.plan)?.verified();
        let template = &plan.templates[&place.template];
        let mut element = Element {
            shown: &shown,
            in_page,
            mount,
            before: Some(gesture.binding as usize),
            inside: false,
            passed: (0, 0, 0),
            labels: Vec::new(),
            tag: None,
            input_type: None,
        };
        element.visit(&template.root);
        let text = element.tag.and_then(|(tag, value)| {
            let payloads = text_payloads(&tag)?;
            // Even a control that cannot claim a typed value keeps the limits
            // of everything that the page has shown in it.
            let kind = element.input_type.as_ref().and_then(|kind| match kind {
                Attribute::Constant { value } => match plan.constants.get(value.0 as usize)? {
                    Constant::Value {
                        value: Literal::String { value },
                        ..
                    } => Some(value),
                    _ => None,
                },
                _ => shown_text(mount.shown(kind.hole()?)?),
            });
            let accepts_text = tag.index_key() != b"input" || kind.is_none_or(text_input);
            let hole = value.as_ref().and_then(Attribute::hole);
            let prefilled = matches!(value, Some(Attribute::Constant { value })
                if matches!(plan.constants.get(value.0 as usize),
                    Some(Constant::Value { value: Literal::String { value }, .. })
                        if !value.index_key().is_empty()));
            Some(TextField {
                payloads,
                accepts_text,
                prefilled,
                given: hole.and_then(|hole| mount.given(hole)).cloned(),
                column: hole.map(|hole| template.holes[&hole].field),
                now: hole.and_then(|hole| mount.shown(hole)).cloned(),
            })
        });
        let mut painted = gesture.instance.clone();
        let location = self.location(&place)?;
        Some(Pressed {
            control: Control {
                subscription: id,
                node: gesture.binding,
                mount: *slots::explicit(&mut painted),
                space: location.space.to_vec(),
                instance: location.instance.to_vec(),
                path: location
                    .path
                    .iter()
                    .map(|step| Step {
                        row: self.confirmed_id(step.row),
                        ..*step
                    })
                    .collect(),
                plan: location.plan,
                template: location.template,
                row: location.row.map(|id| self.confirmed_id(id)),
            },
            around: around
                .iter()
                .flat_map(|mount| mount.presence().cloned())
                .collect(),
            element: element.labels,
            text,
        })
    }

    /// Remembers a text that the person entered. The field, or another one, can
    /// be given the same text back.
    pub(super) fn remember_typed(&self, gesture: &Gesture, pressed: &Pressed) {
        let typed = self.subscriptions.typed();
        for (name, value) in &gesture.payload {
            if let (Some(field), GesturePayload::Literal(Literal::String { value })) =
                (pressed.text_field(name), value)
                && self.sources().entered(field)
            {
                typed.borrow_mut().insert(text_hash(value));
            }
        }
    }

    fn sources(&self) -> Sources<'_> {
        Sources {
            labels: &self.labels,
            person: self
                .session
                .as_ref()
                .map(|session| session.principal.as_str()),
            typed: self.subscriptions.typed(),
        }
    }

    /// States the origin of tab fields that go to the server.
    pub fn stated_fields(&self, values: &SessionFields) -> Vec<Stated> {
        let sources = self.sources();
        values
            .values()
            .map(|value| sources.stated(value, None))
            .collect()
    }

    /// States the origin of an event and of its values.
    pub(super) fn provenance(
        &self,
        pressed: Option<Pressed>,
        gesture: &Gesture,
        binding: &EventBinding,
        row: Option<&OutputRow>,
        arguments: &PlanTable<u32, Datum>,
        fields: &SessionFields,
    ) -> Provenance {
        let sources = self.sources();
        let columns = row.and_then(|row| row.fields().ok());
        let stated = |argument: &EventArgument, value: &Datum| match argument {
            EventArgument::Column { field } => sources.stated(value, Some(field.0)),
            EventArgument::Handle { .. } => {
                let mut columns = columns.into_iter().flatten();
                let column = columns.find(|(_, column)| *column == value);
                sources.stated(value, column.map(|(field, _)| *field))
            }
            EventArgument::Compute { .. } | EventArgument::Constant { .. } => {
                sources.stated(value, None)
            }
            EventArgument::Payload { name } | EventArgument::GuestRow { name, .. } => {
                match (&pressed, gesture.payload.get(name)) {
                    (_, Some(GesturePayload::Files(_))) => Stated {
                        typed: true,
                        ..Default::default()
                    },
                    (Some(pressed), payload) => match (pressed.text_field(name), payload) {
                        (Some(field), Some(GesturePayload::Literal(text))) => {
                            let mut stated = sources.text(field, text);
                            if !field.accepts_text {
                                stated.limit(&sources.limited(&pressed.element).limits);
                            }
                            stated
                        }
                        _ => sources.limited(&pressed.element),
                    },
                    (None, _) => Stated::default(),
                }
            }
        };
        let arguments = binding.arguments.iter().filter_map(|(field, argument)| {
            Some((field.0, stated(argument, arguments.get(&field.0)?)))
        });
        let arguments = arguments.collect();
        let trigger = pressed
            .as_ref()
            .map(|pressed| sources.limited(&pressed.around).limits);
        Provenance {
            arguments,
            trigger: trigger.unwrap_or_default(),
            fields: self.stated_fields(fields),
            control: pressed.map(|pressed| pressed.control),
        }
    }
}

impl Pressed {
    /// The text field, if its events send the text under this name.
    fn text_field(&self, payload: &Text) -> Option<&TextField> {
        let field = self.text.as_ref();
        field.filter(|field| field.payloads.contains(&payload.index_key()))
    }
}

/// What the page needs to tell where a value is from.
struct Sources<'a> {
    labels: &'a LabelDictionary,
    person: Option<&'a str>,
    typed: &'a Typed,
}

impl Sources<'_> {
    /// Adds the clauses of labels. Those that the server delivers have no
    /// exchange units (`views::portable`).
    fn limited<'a>(&self, labels: impl IntoIterator<Item = &'a TimedLabel>) -> Stated {
        let mut stated = Stated::default();
        for label in labels {
            if let Ok(label) = self.labels.resolve(label) {
                stated.limit(label.confidentiality());
            }
        }
        stated
    }

    /// Whether a label names somebody else as the author. A draft names nobody,
    /// because the handler that stored it read other values too.
    fn others(&self, label: &TimedLabel) -> bool {
        self.labels.resolve(label).is_ok_and(|label| {
            label.integrity().iter().any(|atom| {
                matches!(atom, IntegrityAtom::AuthoredBy { sender, .. }
                    if Some(sender.as_str()) != self.person)
            })
        })
    }

    /// Whether the person entered every part of what is now in a text field.
    fn entered(&self, field: &TextField) -> bool {
        field.accepts_text
            && !field.prefilled
            && field.given.as_ref().is_none_or(|given| {
                let mut labels = given.labels.iter();
                given.entered && !labels.any(|(label, text)| *text && self.others(label))
            })
    }

    /// States the origin of the text that a text field sends.
    fn text(&self, field: &TextField, text: &Literal) -> Stated {
        let given = field.given.iter().flat_map(|given| &given.labels);
        let mut stated = self.limited(given.map(|(label, _)| label));
        stated.typed = self.entered(field);
        // The field still has the text that the pattern gave it.
        let same = field
            .now
            .as_ref()
            .and_then(shown_text)
            .is_some_and(|shown| matches!(text, Literal::String { value } if value == shown));
        if same && !stated.typed {
            stated.from = field.column.map(|column| column.0);
        }
        stated
    }

    /// States the origin of a value that the page has, and that it copied from
    /// the column `from` if there is one.
    fn stated(&self, value: &Datum, from: Option<u32>) -> Stated {
        let mut labels = Vec::new();
        nested(value, &mut labels);
        let mut stated = self.limited(&labels);
        stated.typed = shown_text(value).is_some_and(|text| {
            self.typed.borrow().contains(&text_hash(text)) && !labels.iter().any(|l| self.others(l))
        });
        stated.from = from.filter(|_| !stated.typed);
        stated
    }
}

/// Missing and invalid HTML input types default to text. The other states
/// can send a value without the person typing it.
fn text_input(kind: &Text) -> bool {
    !matches!(
        kind.index_key().to_ascii_lowercase().as_slice(),
        b"hidden"
            | b"date"
            | b"month"
            | b"week"
            | b"time"
            | b"datetime-local"
            | b"number"
            | b"range"
            | b"color"
            | b"checkbox"
            | b"radio"
            | b"file"
            | b"submit"
            | b"image"
            | b"reset"
            | b"button"
    )
}

fn shown_text(mut value: &Datum) -> Option<&Text> {
    while let Value::Some(inner) = &*value.value {
        value = inner;
    }
    match &*value.value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}
