//! Declarative render snapshots and incremental change lists.

use std::rc::Rc;

use commonfabric_core_ir::{identity::Id, plan::*};

use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_verify::hands_out;

use crate::{Datum, Refusal, Value, availability::Outcome, eval::OutputRow};

/// A mounted instance or the implicit instance of an active region.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum InstanceRef {
    Explicit(u32),
    Region(Box<InstanceRef>, u32),
}

/// The numbered list occurrence in its template instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListRef {
    pub instance: InstanceRef,
    pub list: u32,
}

/// Destination of a new explicit mount.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Parent {
    Root(u32),
    ListItem(ListRef),
}

/// A template registered under its verified plan hash and template number.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Registration {
    pub plan: PlanHash,
    pub id: TemplateId,
    pub definition: PlanTemplate,
    /// Browser projection slots in document order, populated at publication.
    pub list_windows: Vec<u32>,
    pub constants: PlanTable<ConstantId, Literal>,
    /// Names of the string literal unions that fill holes, with stored tags.
    pub cases: Vec<(HoleId, u32, Text)>,
}

/// A command consumed by the host renderer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Mount {
        instance: u32,
        plan: PlanHash,
        template: TemplateId,
        parent: Parent,
    },
    Unmount {
        instance: InstanceRef,
    },
    SetHole {
        instance: InstanceRef,
        hole: HoleId,
        value: Datum,
    },
    SetRegion {
        instance: InstanceRef,
        region: u32,
        arm: Option<u32>,
    },
    ListInsert {
        list: ListRef,
        key: Id,
        before: Option<Id>,
        item: u32,
    },
    ListMove {
        list: ListRef,
        key: Id,
        before: Option<Id>,
    },
    ListRemove {
        list: ListRef,
        key: Id,
    },
    Rekey {
        list: ListRef,
        from: Id,
        to: Id,
    },
    /// Shows why the list has no items, or that it has items again.
    ListReason {
        list: ListRef,
        reason: Option<UnavailableReason>,
    },
    Refused {
        event: Option<Vec<u8>>,
        reason: commonfabric_core_store::schema::outcome::Reason,
    },
    /// The server ended the subscription. Its reply gives the reason.
    Ended {
        subscription: u32,
    },
    /// The view is withheld until a fresh delivery permits it again.
    ViewRefused {
        subscription: u32,
    },
    /// An event was saved, but its answer lacks what it changed in the tab, and
    /// this browser cannot tell.
    Unreturned {
        event: Vec<u8>,
    },
    /// The server needs the values of an event that named earlier ones. The event
    /// goes out again with them, in the place of the first message.
    Restated {
        event: Box<crate::client::Event>,
    },
    /// The batch replaces a view or changes what a control stands for.
    Baseline,
    /// The page shows a new version of its pattern, which has no place for a
    /// text that the person typed.
    TextLost,
    /// The element of a gesture is gone, or stands for another row or view.
    Outdated,
    /// A handler refused its gesture in the browser with this message.
    Threw {
        text: Text,
    },
}

/// Templates are registered before the DOM changes in the same batch.
#[derive(Clone, Default, Debug, Eq, PartialEq)]
pub struct RenderBatch {
    pub templates: Vec<Registration>,
    pub changes: Vec<Change>,
}

impl RenderBatch {
    pub(crate) fn append(&mut self, mut next: Self) {
        self.templates.append(&mut next.templates);
        self.changes.append(&mut next.changes);
    }
}

/// One view's rendered hierarchy before numeric mount IDs are assigned.
pub(crate) struct Scene {
    pub plan: PlanHash,
    pub root: Option<Node>,
    pub registrations: PlanTable<TemplateId, Registration>,
}

pub(crate) struct Node {
    template: TemplateId,
    row: Option<OutputRow>,
    holes: Rc<PlanTable<HoleId, Datum>>,
    leaf_cost: usize,
    regions: Vec<(Option<u32>, Option<Node>)>,
    lists: Vec<Vec<(Id, Node)>>,
    /// For each of `lists`, why it could not be computed.
    reasons: Vec<Option<UnavailableReason>>,
    slots: Vec<Slot>,
    /// The label of the value that selected this part of a condition.
    condition: Option<TimedLabel>,
    /// Limits of confirmed rows and selectors above restored content (CLIENT-140).
    retained: Box<[TimedLabel]>,
    /// The holes that fill a text field.
    texts: Vec<HoleId>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Scene {
    /// Visit each visible template, including a static root without a row.
    /// Follow a fresh mount's command order. Lists mount from
    /// the end so each item can name its already mounted successor. The last
    /// argument of `visit` holds the labels of what selected the template: the
    /// rows around it, and the selector of each region that it is in.
    pub(crate) fn visit_templates(
        self,
        plan: &ExecutablePlan,
        mut visit: impl FnMut(TemplateId, Option<OutputRow>, &[TimedLabel]),
    ) {
        fn walk(
            node: Node,
            plan: &ExecutablePlan,
            selected_by: &mut Vec<TimedLabel>,
            visit: &mut impl FnMut(TemplateId, Option<OutputRow>, &[TimedLabel]),
        ) {
            let outer = selected_by.len();
            let def = &plan.templates[&node.template];
            // The row has the selectors. A scene keeps only shown holes.
            let label = |selector: &HoleId| {
                let row = node.row.as_ref()?;
                let value = row.field(def.holes[selector].field).ok()?;
                Some(value.label.clone())
            };
            let selectors = regions(&def.root).into_iter().map(|(id, _)| label(&id));
            let selectors: Vec<_> = selectors.collect();
            let row = node.row.as_ref().map(|row| row.record.label.clone());
            visit(node.template, node.row, selected_by);
            selected_by.extend(row);
            for (selector, (_, child)) in selectors.into_iter().zip(node.regions) {
                if let Some(child) = child {
                    let inner = selected_by.len();
                    selected_by.extend(selector);
                    walk(child, plan, selected_by, visit);
                    selected_by.truncate(inner);
                }
            }
            for list in node.lists {
                for (_, child) in list.into_iter().rev() {
                    walk(child, plan, selected_by, visit);
                }
            }
            selected_by.truncate(outer);
        }
        if let Some(root) = self.root {
            walk(root, plan, &mut vec![], &mut visit);
        }
    }
}

/// The selector and the arms of each region of a template, in the order of
/// [`Node::regions`].
pub(crate) fn regions(root: &TemplateNode) -> Vec<(HoleId, &PlanMap<u32, TemplateId>)> {
    fn collect<'a>(node: &'a TemplateNode, out: &mut Vec<(HoleId, &'a PlanMap<u32, TemplateId>)>) {
        match node {
            TemplateNode::Region { selector, arms, .. } => out.push((*selector, arms)),
            TemplateNode::Element { children, .. }
            | TemplateNode::Fragment { children }
            | TemplateNode::Component { children, .. } => {
                for child in children {
                    collect(child, out)
                }
            }
            _ => {}
        }
    }
    let mut regions = Vec::new();
    collect(root, &mut regions);
    regions
}

#[derive(Clone)]
enum Slot {
    Application(SubPlanUseId, Rc<PlanTable<InputId, Binding>>),
    Member(InterfaceId, ViewId, Option<Id>),
}

/// Places whose values come exclusively from a confirmed drawing.
fn protected_hole(hole: &Hole) -> bool {
    matches!(hole.sink, SinkClass::Trusted { .. } | SinkClass::Title)
}

fn protected_template(def: &PlanTemplate) -> bool {
    def.has_reviewed_event() || def.holes.values().any(protected_hole)
}

/// A press can switch to another arm or add the first row of an empty list.
/// Check those templates too, but skip unrelated views of the same plan.
pub(crate) fn protected(plan: &ExecutablePlan, view: ViewId) -> bool {
    let Some(root) = plan.views.get(&view).and_then(|view| view.template) else {
        return false;
    };
    let mut pending = vec![root];
    let mut seen = PlanKeys::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let template = &plan.templates[&id];
        if protected_template(template) {
            return true;
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::Region { arms, default, .. } => {
                    pending.extend(arms.values().chain(default).copied());
                }
                TemplateNode::List { item, .. } => pending.push(*item),
                _ => {}
            }
        }
    }
    false
}

impl Scene {
    /// Restores trusted displays and their capture rows. A different branch or
    /// membership can expose a control too, even when all its text is constant.
    pub(crate) fn restore(&mut self, confirmed: Self) {
        self.registrations.extend(confirmed.registrations);
        let definitions = &self.registrations;
        match (&mut self.root, confirmed.root) {
            (Some(visible), Some(prior)) => visible.restore(prior, definitions, &mut Vec::new()),
            (_, prior) => self.root = prior,
        }
    }
}

impl Node {
    fn protected(&self, definitions: &PlanTable<TemplateId, Registration>) -> bool {
        protected_template(&definitions[&self.template].definition)
            || self
                .regions
                .iter()
                .filter_map(|(_, child)| child.as_ref())
                .chain(self.lists.iter().flatten().map(|(_, child)| child))
                .any(|child| child.protected(definitions))
    }

    fn restore(
        &mut self,
        confirmed: Self,
        definitions: &PlanTable<TemplateId, Registration>,
        ancestors: &mut Vec<TimedLabel>,
    ) {
        let def = &definitions[&self.template].definition;
        if self.template != confirmed.template || def.has_reviewed_event() {
            if self.protected(definitions) || confirmed.protected(definitions) {
                *self = confirmed;
                self.retained = ancestors.as_slice().into();
            }
            return;
        }
        // Ordinary controls still capture the visible row. Only a restored
        // path needs the extra limits of the rows that selected it.
        let outer = ancestors.len();
        for (old, shown) in [
            (confirmed.condition.as_ref(), self.condition.as_ref()),
            (
                confirmed.row.as_ref().map(|r| &r.record.label),
                self.row.as_ref().map(|r| &r.record.label),
            ),
        ] {
            if old != shown
                && let Some(label) = old
            {
                ancestors.push(label.clone());
            }
        }
        if protected_template(def) {
            self.retained = ancestors.as_slice().into();
        }
        let mut restore_hole = |id| {
            let holes = Rc::make_mut(&mut self.holes);
            if let Some(value) = confirmed.holes.get(&id) {
                holes.insert(id, value.clone());
            } else {
                holes.remove(&id);
            }
        };
        for (&id, hole) in &def.holes {
            if protected_hole(hole) {
                restore_hole(id);
            }
        }
        for ((visible, old), (selector, _)) in self
            .regions
            .iter_mut()
            .zip(confirmed.regions)
            .zip(regions(&def.root))
        {
            if protected_hole(&def.holes[&selector])
                || visible.0 != old.0
                    && visible
                        .1
                        .iter()
                        .chain(&old.1)
                        .any(|node| node.protected(definitions))
            {
                restore_hole(selector);
                *visible = old;
                if let Some(child) = &mut visible.1 {
                    child.retained = ancestors.as_slice().into();
                }
            } else if let (Some(node), Some(prior)) = (&mut visible.1, old.1) {
                node.restore(prior, definitions, ancestors);
            }
        }
        for (i, (visible, old)) in self.lists.iter_mut().zip(confirmed.lists).enumerate() {
            if !visible
                .iter()
                .chain(&old)
                .any(|(_, child)| child.protected(definitions))
            {
                continue;
            }
            if visible
                .iter()
                .map(|row| row.0)
                .ne(old.iter().map(|row| row.0))
            {
                *visible = old;
                for (_, child) in visible {
                    child.retained = ancestors.as_slice().into();
                }
                self.reasons[i] = confirmed.reasons[i];
            } else {
                for ((_, node), (_, prior)) in visible.iter_mut().zip(old) {
                    node.restore(prior, definitions, ancestors);
                }
            }
        }
        ancestors.truncate(outer);
    }
}

type ReadView<'a> =
    dyn FnMut(ViewId, Option<&Window>) -> Result<Outcome<Vec<OutputRow>>, Refusal> + 'a;
type ShowHole<'a> = dyn FnMut(TemplateId, HoleId, Target, &Datum, &[TimedLabel]) -> Result<Option<Datum>, Refusal>
    + 'a;
/// Whether everyone may know these labels.
type ShowPlace<'a> = dyn FnMut(&[TimedLabel]) -> bool + 'a;
/// Whether the labels of a value admit it to its place, or leave only that place
/// blank. What the value is, or that it failed, does not count.
type Fits<'a> =
    dyn FnMut(TemplateId, HoleId, Target, &Datum, &[TimedLabel]) -> Result<bool, Refusal> + 'a;

/// What may be drawn.
pub(crate) struct Show<'r, 's> {
    pub hole: &'r mut ShowHole<'s>,
    /// Asked for each template with an element that hands out what it gets. The
    /// region around it stays empty if not everyone may know why it is there,
    /// or if the element may not take a value and cannot go without it
    /// (CLIENT-62).
    pub place: &'r mut ShowPlace<'s>,
    /// Asked for each value of such a template.
    pub fits: &'r mut Fits<'s>,
}

pub(crate) fn scene<'a>(
    plan: &ExecutablePlan,
    hash: PlanHash,
    view: ViewId,
    rows: &[OutputRow],
    previous: Option<&Mounted>,
    read: &mut ReadView<'a>,
    show: Show<'_, 'a>,
) -> Result<Scene, Refusal> {
    let mut builder = Builder {
        plan,
        hash,
        registrations: PlanTable::new(),
        targets: PlanTable::new(),
        applications: PlanTable::new(),
        read,
        show,
        page: rows.first().map(|row| row.existence().clone()),
        selected_by: Vec::new(),
        budget: 65_536,
    };
    let root = plan
        .views
        .get(&view)
        .ok_or(Refusal::Missing)?
        .template
        .map(|template| {
            let previous = previous.filter(|m| m.plan == hash);
            let node = builder.node(template, rows.first(), 0, previous)?;
            // Nothing around it can stay empty.
            node.ok_or_else(|| crate::cfc::Cause::PlaceCheck { template }.refused())
        })
        .transpose()?;
    Ok(Scene {
        plan: hash,
        root,
        registrations: builder.registrations,
    })
}

struct Builder<'p, 'r, 's> {
    plan: &'p ExecutablePlan,
    hash: PlanHash,
    registrations: PlanTable<TemplateId, Registration>,
    targets: PlanTable<TemplateId, PlanTable<HoleId, Target>>,
    applications: PlanTable<(TemplateId, usize), Rc<PlanTable<InputId, Binding>>>,
    read: &'r mut ReadView<'s>,
    show: Show<'r, 's>,
    /// What decided that the page has its row. A fixed template is there without
    /// it, but what the template gets is not.
    page: Option<TimedLabel>,
    /// What put the current template on the page: why the list rows around it are
    /// there, and the conditions.
    selected_by: Vec<TimedLabel>,
    budget: usize,
}

impl Builder<'_, '_, '_> {
    /// Draws a template, or nothing if it has to be left out.
    fn node(
        &mut self,
        id: TemplateId,
        row: Option<&OutputRow>,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<Option<Node>, Refusal> {
        if depth >= 32 {
            return Err(Refusal::Limit);
        }
        let definition = self.plan.templates.get(&id).ok_or(Refusal::Missing)?;
        if !self.registrations.contains_key(&id) {
            let mut constants = PlanTable::new();
            collect_constants(self.plan, &definition.root, &mut constants);
            let targets = hole_targets(&definition.root);
            let mut registered = definition.clone();
            for (&hole, target) in &targets {
                if target.style && definition.holes[&hole].sink == SinkClass::Attribute {
                    registered
                        .holes
                        .get_mut(&hole)
                        .ok_or(Refusal::Missing)?
                        .sink = SinkClass::Style;
                }
            }
            let mut cases = Vec::new();
            for (&id, hole) in &definition.holes {
                if let Some(TypeDef::Enum { cases: names }) = present_type(self.plan, hole.ty) {
                    for (&tag, name) in names {
                        cases.push((id, tag, name.clone()));
                    }
                }
            }
            self.targets.insert(id, targets);
            self.registrations.insert(
                id,
                Registration {
                    plan: self.hash,
                    id,
                    definition: registered,
                    list_windows: Vec::new(),
                    constants,
                    cases,
                },
            );
        }
        if hands_out(&definition.root)
            && !((self.show.place)(self.page.as_slice())
                && (self.show.place)(&self.selected_by)
                && self.takes(id, row)?)
        {
            return Ok(None);
        }
        self.draw(id, row, depth, previous)
    }

    /// Whether the labels let each value of this template go where it is shown.
    fn takes(&mut self, id: TemplateId, row: Option<&OutputRow>) -> Result<bool, Refusal> {
        let Some(row) = row else { return Ok(true) };
        for (key, hole) in &self.plan.templates[&id].holes {
            let target = self.targets[&id].get(key).copied().unwrap_or_default();
            let Ok(value) = row.field(hole.field) else {
                continue;
            };
            if !(self.show.fits)(id, *key, target, value, &self.selected_by)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn draw(
        &mut self,
        id: TemplateId,
        row: Option<&OutputRow>,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<Option<Node>, Refusal> {
        let definition = &self.plan.templates[&id];
        let previous = previous.filter(|m| m.template == id);
        // A leaf has no structural choices. Recheck every sink against the
        // current display before sharing any previously published bindings.
        let leaf = previous.filter(|old| {
            old.leaf_cost != 0
                && old.row.as_ref().zip(row).is_some_and(|(r, row)| {
                    r.id == row.id
                        && Rc::ptr_eq(&r.record.value, &row.record.value)
                        && r.record.label == row.record.label
                })
        });
        let mut node = Node {
            template: id,
            row: row.cloned(),
            holes: leaf.map(|m| m.holes.clone()).unwrap_or_default(),
            leaf_cost: leaf.map_or(0, |m| m.leaf_cost),
            regions: Vec::new(),
            lists: Vec::new(),
            reasons: Vec::new(),
            slots: Vec::new(),
            condition: None,
            retained: Box::default(),
            texts: Vec::new(),
        };
        let targets = &self.targets[&id];
        let texts = targets.iter().filter(|(_, target)| target.entered);
        node.texts.extend(texts.map(|(&hole, _)| hole));
        if let Some(row) = row {
            for (key, hole) in &definition.holes {
                let target = targets.get(key).copied().unwrap_or_default();
                let checked = match row.field(hole.field) {
                    // A position without a value shows nothing (LANG-92).
                    Ok(value) if value.reason().is_none() => {
                        (self.show.hole)(id, *key, target, value, &self.selected_by)?
                    }
                    _ => None,
                };
                if leaf.is_none() {
                    if let Some(value) = checked {
                        Rc::make_mut(&mut node.holes).insert(*key, value);
                    }
                    continue;
                }
                if hole.sink != SinkClass::Title && !targets.contains_key(key) {
                    continue;
                }
                let shown = checked
                    .map(|v| display_value(self.plan, hole, target, v))
                    .transpose()?;
                if node.holes.get(key) != shown.as_ref() {
                    let bindings = Rc::make_mut(&mut node.holes);
                    if let Some(value) = shown {
                        bindings.insert(*key, value);
                    } else {
                        bindings.remove(key);
                    }
                }
            }
        }
        if let Some(old) = leaf {
            self.budget = self
                .budget
                .checked_sub(old.leaf_cost)
                .ok_or(Refusal::Limit)?;
            return Ok(Some(node));
        }
        let start = self.budget;
        if !self.visit(&definition.root, &mut node, depth, previous)? {
            return Ok(None);
        }
        if node.regions.is_empty() && node.lists.is_empty() && node.slots.is_empty() {
            node.leaf_cost = start - self.budget;
        }
        Rc::make_mut(&mut node.holes).retain(|hole, value| {
            let sink = &definition.holes[hole].sink;
            *sink == SinkClass::Title
                || self.targets[&id].contains_key(hole)
                || (matches!(&*value.value, Value::Opaque(_))
                    && targets::names_instance(definition, *hole))
        });
        for (id, datum) in Rc::make_mut(&mut node.holes).iter_mut() {
            let target = self.targets[&node.template].get(id).copied();
            let hole = &definition.holes[id];
            *datum = display_value(self.plan, hole, target.unwrap_or_default(), datum.clone())?;
        }
        Ok(Some(node))
    }

    /// Draws what is in a template. Returns `false` if a part without a region of
    /// its own has to be left out, as in a plan from before: then the nearest
    /// region around it stays empty.
    fn visit(
        &mut self,
        template: &TemplateNode,
        node: &mut Node,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<bool, Refusal> {
        self.budget = self.budget.checked_sub(1).ok_or(Refusal::Limit)?;
        match template {
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => {
                for child in children {
                    if !self.visit(child, node, depth, previous)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => self.part(template, node, depth, previous),
        }
    }

    /// Draws a part of a template that is not an element around others. Elements
    /// nest deeply, and each of them would keep room on the stack for the values
    /// that are only used here if this was in [`Self::visit`]. Returns what
    /// [`Self::visit`] returns.
    #[inline(never)]
    fn part(
        &mut self,
        template: &TemplateNode,
        node: &mut Node,
        depth: usize,
        previous: Option<&Mounted>,
    ) -> Result<bool, Refusal> {
        match template {
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let value = node.holes.get(selector);
                let arm = value.and_then(selector_arm);
                let field = self.plan.templates[&node.template].holes[selector].field;
                let row = node.row.as_ref();
                let condition = row.and_then(|row| row.field(field).ok());
                let unavailable = condition.is_some_and(|v| v.reason().is_some());
                let template = value
                    .map_or(*default, |value| selected(value, arms, *default))
                    .filter(|_| !unavailable);
                let condition = condition.map(|value| value.label.clone());
                let outer = self.selected_by.len();
                self.selected_by.extend(condition.clone());
                let child = template
                    .map(|template| self.node(template, row, depth + 1, None))
                    .transpose()?;
                self.selected_by.truncate(outer);
                // The page shows the default for a selector that has no arm.
                match child {
                    Some(None) if default.is_some() => return Ok(false),
                    Some(None) => node.regions.push((None, None)),
                    child => {
                        let mut child = child.flatten();
                        if let Some(child) = &mut child {
                            child.condition = condition;
                        }
                        node.regions.push((arm, child));
                    }
                }
            }
            TemplateNode::List {
                view, window, item, ..
            } => {
                let (rows, reason) = match (self.read)(*view, Some(window))? {
                    Ok(rows) => (rows, None),
                    Err(failure) => (Vec::new(), Some((&failure.reason).into())),
                };
                let mut list = Vec::with_capacity(rows.len());
                let mut seen = crate::Positions::default();
                let old = previous.and_then(|m| m.lists.get(node.lists.len()));
                let mut positions = None;
                for row in &rows {
                    if crate::position(&mut seen, row.id, list.len()) != list.len() {
                        return Err(Refusal::InvalidInput);
                    }
                    let prior = old.and_then(|items| {
                        crate::previous_position(
                            items,
                            &mut positions,
                            list.len(),
                            row.id,
                            |item| item.0,
                        )
                        .map(|i| &items[i].1)
                    });
                    self.selected_by.push(row.existence().clone());
                    let drawn = self.node(*item, Some(row), depth + 1, prior)?;
                    self.selected_by.pop();
                    let Some(drawn) = drawn else {
                        return Ok(false);
                    };
                    list.push((row.id, drawn));
                }
                node.lists.push(list);
                node.reasons.push(reason);
            }
            TemplateNode::Application { sub_plan, bindings } => {
                let key = (node.template, node.slots.len());
                let capture = self.applications.get(&key).cloned().unwrap_or_else(|| {
                    let capture = Rc::new(bindings.clone());
                    self.applications.insert(key, capture.clone());
                    capture
                });
                node.slots.push(Slot::Application(*sub_plan, capture));
            }
            TemplateNode::MemberView {
                member,
                interface,
                view,
            } => {
                let target = match node.holes.get(member).map(|datum| &*datum.value) {
                    Some(Value::Reference(crate::Reference::Handle(id))) => Some(*id),
                    // The slot of an instance that the page opens itself is
                    // empty here (CLIENT-41).
                    Some(Value::Undefined | Value::Opaque(_)) | None => None,
                    _ => return Err(Refusal::InvalidInput),
                };
                node.slots.push(Slot::Member(*interface, *view, target));
            }
            _ => {}
        }
        Ok(true)
    }
}

/// The type of a value that is present.
fn present_type(plan: &ExecutablePlan, ty: TypeId) -> Option<&TypeDef> {
    let mut ty = plan.types.get(ty.0 as usize)?;
    while let TypeDef::Optional { value } = ty {
        ty = plan.types.get(value.0 as usize)?;
    }
    Some(ty)
}

/// Replaces a string literal's tag by its name and a scalar union by the value
/// of its case, which is what a person sees. A union becomes `Some`, so its
/// label still covers the payload. A union of records keeps its case. Returns
/// `None` when the value does not have the declared type.
pub fn displayed(plan: &ExecutablePlan, ty: TypeId, datum: &Datum) -> Option<Datum> {
    let (ty, inner) = match (present_type(plan, ty)?, &*datum.value) {
        (TypeDef::Enum { cases }, Value::Enum(tag)) => {
            let name = Value::Text(cases.get(tag)?.clone());
            return Some(Datum::new(name, datum.label.clone()));
        }
        (_, Value::Some(inner)) => (ty, inner),
        (TypeDef::Union { cases }, Value::Union { tag, payload })
            if matches!(
                present_type(plan, *cases.get(tag)?)?,
                TypeDef::Bool
                    | TypeDef::Int
                    | TypeDef::Number
                    | TypeDef::String
                    | TypeDef::Principal
                    | TypeDef::Enum { .. }
            ) =>
        {
            (*cases.get(tag)?, payload)
        }
        _ => return Some(datum.clone()),
    };
    let value = Value::Some(displayed(plan, ty, inner)?);
    Some(Datum::new(value, datum.label.clone()))
}

// Keep the typed row for captures and selectors. The browser receives the
// characters that a review of the same hole signs.
fn display_value(
    plan: &ExecutablePlan,
    hole: &Hole,
    target: Target,
    mut datum: Datum,
) -> Result<Datum, Refusal> {
    // A prediction contains ordinary authored strings or references.
    // Only the checked server projection carries a link destination.
    if matches!(hole.sink, SinkClass::InsideLink | SinkClass::OutsideLink) {
        let shown = match &*datum.value {
            Value::Opaque(bytes) => {
                Value::Text(Text::from_index_key(&bytes.0).map_err(|_| Refusal::InvalidInput)?)
            }
            _ => Value::Undefined,
        };
        datum = Datum::new(shown, datum.label.clone());
        return Ok(datum);
    }
    let shown = match hole.sink {
        SinkClass::Text | SinkClass::Title | SinkClass::Attribute => true,
        // The client names the cases in a component's property, from the shape
        // that its attribute carries. A native control's property has no shape.
        SinkClass::ComponentProperty { .. } => target.native,
        _ => false,
    };
    if shown {
        datum = displayed(plan, hole.ty, &datum).ok_or(Refusal::InvalidInput)?;
    }
    Ok(datum)
}

/// Returns the template that a region shows for its selector's value. A
/// selector without a value shows none (LANG-92).
pub(crate) fn selected(
    value: &Datum,
    arms: &PlanMap<u32, TemplateId>,
    default: Option<TemplateId>,
) -> Option<TemplateId> {
    selector_arm(value)
        .and_then(|arm| arms.get(&arm).copied())
        .or(default)
        .filter(|_| value.reason().is_none())
}

fn selector_arm(value: &Datum) -> Option<u32> {
    match &*value.value {
        Value::Bool(value) => Some(u32::from(*value)),
        Value::Enum(tag) | Value::Union { tag, .. } => Some(*tag),
        Value::Int(value) => u32::try_from(*value).ok(),
        Value::Undefined => Some(0),
        Value::Some(_) => Some(1),
        _ => None,
    }
}

mod targets;
pub(crate) use targets::{Target, bound_text, hole_targets, text_payloads};

/// Names a single author from integrity evidence on the displayed value.
/// A person and a delegation are distinct even when they share a principal.
pub fn author(atoms: &[commonfabric_core_kernel::IntegrityAtom], viewer: &[u8]) -> String {
    use commonfabric_core_kernel::IntegrityAtom;
    let mut names = atoms.iter().filter_map(|atom| match atom {
        IntegrityAtom::AuthoredBy { sender, .. } => Some((sender, false)),
        IntegrityAtom::AuthoredFor { principal, .. } => Some((principal, true)),
        _ => None,
    });
    let Some((name, delegated)) = names.next() else {
        return "Unknown author".into();
    };
    if names.any(|other| other != (name, delegated)) {
        return "Multiple authors".into();
    }
    match (viewer == name.as_bytes(), delegated) {
        (true, true) => "Your agent".into(),
        (true, false) => "You".into(),
        (false, true) => format!("{name}'s agent"),
        (false, false) => name.clone(),
    }
}

fn collect_constants(
    plan: &ExecutablePlan,
    node: &TemplateNode,
    values: &mut PlanTable<ConstantId, Literal>,
) {
    let (attributes, children) = match node {
        TemplateNode::Element {
            attributes,
            children,
            ..
        } => (Some(attributes), children),
        TemplateNode::Component {
            properties,
            children,
            ..
        } => (Some(properties), children),
        TemplateNode::Fragment { children } => (None, children),
        _ => return,
    };
    if let Some(attributes) = attributes {
        for attribute in attributes.values() {
            if let Attribute::Constant { value } = attribute
                && let Some(Constant::Value {
                    value: constant, ..
                }) = plan.constants.get(value.0 as usize)
            {
                values.insert(*value, constant.clone());
            }
        }
    }
    for child in children {
        collect_constants(plan, child, values);
    }
}

/// The renderer's depth-first, per-template event index.
pub fn event_binding<'a>(
    node: &'a TemplateNode,
    index: &mut usize,
) -> Option<(&'a Text, &'a EventBinding)> {
    event_control(node, index).map(|(name, binding, _)| (name, binding))
}

/// The type and the binding of an event, and the attributes of its control.
type EventControl<'a> = (
    &'a Text,
    &'a EventBinding,
    Option<&'a PlanTable<Text, Attribute>>,
);

/// As `event_binding`, with the attributes of the control. A guest has none.
pub(crate) fn event_control<'a>(
    node: &'a TemplateNode,
    index: &mut usize,
) -> Option<EventControl<'a>> {
    let children = match node {
        TemplateNode::Element {
            attributes,
            events,
            children,
            ..
        }
        | TemplateNode::Component {
            properties: attributes,
            events,
            children,
            ..
        } => {
            if let Some((name, binding)) = events.iter().nth(*index) {
                return Some((name, binding, Some(attributes)));
            }
            *index -= events.len();
            children
        }
        TemplateNode::Guest { events, .. } => {
            let result = events.iter().nth(*index);
            *index = index.saturating_sub(events.len());
            return result.map(|(name, binding)| (name, binding, None));
        }
        TemplateNode::Fragment { children } => children,
        _ => return None,
    };
    children
        .iter()
        .find_map(|child| event_control(child, index))
}

mod composition;
pub use composition::{
    ChildKey, ChildSnapshot, Command, ComposedBatch, Composition, SlotRef, Snapshot,
};
pub(crate) use composition::{MountedRoot, UNAVAILABLE, replaced};

mod diff;
pub(crate) use diff::{Given, Mounted, Renderer, Typed, text_hash};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{browser_fixture as fixture, runtime::QueryOrder};
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_static_root_is_visible_without_an_output_row() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        root.holes.clear();
        root.root = TemplateNode::Fragment { children: vec![] };
        let shown = scene(
            &plan,
            executable_hash(&plan).unwrap(),
            fixture::VIEW,
            &[],
            None,
            &mut |_, _| unreachable!(),
            Show {
                hole: &mut |_, _, _, _, _| unreachable!(),
                place: &mut |_| unreachable!(),
                fits: &mut |_, _, _, _, _| unreachable!(),
            },
        )
        .unwrap();
        let mut visible = Vec::new();
        shown.visit_templates(&plan, |id, row, _| visible.push((id, row.is_some())));
        assert_eq!(visible, [(TemplateId(0), false)]);
    }

    #[test]
    fn a_trusted_sibling_preserves_a_switch_between_ordinary_arms() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let ordinary = plan.templates[&TemplateId(0)].clone();
        plan.templates.insert(TemplateId(1), ordinary.clone());
        plan.templates.insert(TemplateId(2), ordinary.clone());
        let mut other = ordinary;
        other.holes.get_mut(&HoleId(0)).unwrap().sink = SinkClass::Trusted {
            policy: PolicyId(0),
        };
        plan.templates.insert(TemplateId(3), other.clone());
        assert!(!protected(&plan, fixture::VIEW));
        let mut root = other;
        let mut selector = root.holes[&HoleId(0)].clone();
        selector.sink = SinkClass::Text;
        root.holes.insert(HoleId(1), selector);
        root.root = TemplateNode::Fragment {
            children: vec![
                TemplateNode::Hole { hole: HoleId(0) },
                TemplateNode::Region {
                    selector: HoleId(1),
                    arms: [(1, TemplateId(1)), (2, TemplateId(2)), (3, TemplateId(3))].into(),
                    default: None,
                },
            ],
        };
        plan.templates.insert(TemplateId(0), root);
        assert!(protected(&plan, fixture::VIEW));
        let hash = executable_hash(&plan).unwrap();
        let mut labels = LabelDictionary::default();
        let public = labels.public();
        let draw = |n| {
            let row = OutputRow {
                existence: None,
                id: Id::from_bytes([1; 32]),
                record: Datum::new(
                    Value::Record(
                        [(fixture::KEY.0, Datum::new(Value::Int(n), public.clone()))].into(),
                    ),
                    public.clone(),
                ),
                order: Rc::new(QueryOrder::Ordinal(0)),
            };
            scene(
                &plan,
                hash,
                fixture::VIEW,
                &[row],
                None,
                &mut |_, _| unreachable!(),
                Show {
                    hole: &mut |_, _, _, v, _| Ok(Some(v.clone())),
                    place: &mut |_| true,
                    fits: &mut |_, _, _, _, _| Ok(true),
                },
            )
            .unwrap()
        };
        let mut visible = draw(2);
        visible.restore(draw(1));
        let root = visible.root.unwrap();
        assert_eq!(*root.holes[&HoleId(0)].value, Value::Int(1));
        assert_eq!(root.regions[0].1.as_ref().unwrap().template, TemplateId(2));

        // A confirmed condition around a protected arm still limits the
        // press when the prediction would have shown an ordinary arm.
        let private = labels
            .intern(commonfabric_core_kernel::Label {
                confidentiality: vec![vec![commonfabric_core_kernel::Atom::User("reader".into())]],
                ..Default::default()
            })
            .unwrap();
        let mut confirmed = draw(3);
        confirmed.root.as_mut().unwrap().condition = Some(private.clone());
        let mut visible = draw(2);
        visible.restore(confirmed);
        let root = Renderer::default()
            .render(1, None, visible, &mut RenderBatch::default())
            .unwrap()
            .unwrap();
        let arm = root.region(0).unwrap();
        assert_eq!(arm.template, TemplateId(3));
        assert!(arm.presence().any(|label| *label == private));
    }

    #[test]
    fn only_the_ordinary_display_changes_before_confirmation() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let def = plan.templates.get_mut(&TemplateId(0)).unwrap();
        let mut trusted = def.holes[&HoleId(0)].clone();
        trusted.sink = SinkClass::Trusted {
            policy: PolicyId(0),
        };
        def.holes.insert(HoleId(1), trusted);
        def.root = TemplateNode::Fragment {
            children: vec![
                TemplateNode::Hole { hole: HoleId(0) },
                TemplateNode::Hole { hole: HoleId(1) },
            ],
        };
        let hash = executable_hash(&plan).unwrap();
        let mut labels = LabelDictionary::default();
        let public = labels.public();
        let draw = |number| {
            let value = Datum::new(Value::Int(number), public.clone());
            let row = OutputRow {
                existence: None,
                id: Id::from_bytes([1; 32]),
                record: Datum::new(
                    Value::Record([(fixture::KEY.0, value)].into()),
                    public.clone(),
                ),
                order: Rc::new(QueryOrder::Ordinal(0)),
            };
            scene(
                &plan,
                hash,
                fixture::VIEW,
                &[row],
                None,
                &mut |_, _| unreachable!(),
                Show {
                    hole: &mut |_, _, _, v, _| Ok(Some(v.clone())),
                    place: &mut |_| true,
                    fits: &mut |_, _, _, _, _| Ok(true),
                },
            )
            .unwrap()
        };
        let mut visible = draw(9);
        let mut confirmed = draw(7);
        let private = labels
            .intern(commonfabric_core_kernel::Label {
                confidentiality: vec![vec![commonfabric_core_kernel::Atom::User("reader".into())]],
                ..Default::default()
            })
            .unwrap();
        confirmed
            .root
            .as_mut()
            .unwrap()
            .row
            .as_mut()
            .unwrap()
            .record
            .label = private.clone();
        visible.restore(confirmed);
        let root = Renderer::default()
            .render(1, None, visible, &mut RenderBatch::default())
            .unwrap()
            .unwrap();
        assert_eq!(*root.holes[&HoleId(0)].value, Value::Int(9));
        assert_eq!(*root.holes[&HoleId(1)].value, Value::Int(7));
        assert!(root.presence().any(|label| *label == private));
        let captured = root.row.unwrap();
        assert_eq!(*captured.field(fixture::KEY).unwrap().value, Value::Int(9));
    }

    #[test]
    fn list_bindings_follow_their_keys_and_recheck_display_access() {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let item = TemplateId(1);
        plan.templates
            .insert(item, plan.templates[&TemplateId(0)].clone());
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        root.holes.clear();
        root.root = TemplateNode::List {
            view: fixture::VIEW,
            item,
            key: ElementIdentity::Input { from: NodeId(0) },
            window: Window {
                order: vec![],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            },
        };
        let hash = executable_hash(&plan).unwrap();
        let public = LabelDictionary::default().public();
        let row = |id, value| OutputRow {
            existence: None,
            id: Id::from_bytes([id; 32]),
            record: Datum::new(
                Value::Record(
                    [(
                        fixture::KEY.0,
                        Datum::new(Value::Int(value), public.clone()),
                    )]
                    .into(),
                ),
                public.clone(),
            ),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        let mut renderer = Renderer::default();
        let mut paint = |previous: Option<&Mounted>, rows: Vec<OutputRow>, allowed: bool| {
            let scene = scene(
                &plan,
                hash,
                fixture::VIEW,
                &[],
                previous,
                &mut |_, _| Ok(Ok(rows.clone())),
                Show {
                    hole: &mut |_, _, _, v, _| Ok(allowed.then(|| v.clone())),
                    place: &mut |_| true,
                    fits: &mut |_, _, _, _, _| Ok(true),
                },
            )
            .unwrap();
            let mut batch = RenderBatch::default();
            let root = renderer
                .render(1, previous, scene, &mut batch)
                .unwrap()
                .unwrap();
            (root, batch)
        };
        let first: Vec<_> = (0..50).map(|i| row(i, 1)).collect();
        let (old, _) = paint(None, first.clone(), true);
        let mut next = first;
        next.rotate_right(1);
        next[8] = row(7, 2);
        let (current, batch) = paint(Some(&old), next.clone(), true);
        assert_eq!(
            batch
                .changes
                .iter()
                .filter(|c| matches!(c, Change::SetHole { .. }))
                .count(),
            1
        );
        for (i, (_, child)) in current.lists[0].iter().enumerate() {
            let prior = &old.lists[0][(i + 49) % 50].1;
            assert_eq!(child.instance, prior.instance);
            assert_eq!(Rc::ptr_eq(&child.holes, &prior.holes), i != 8);
        }
        let (hidden, batch) = paint(Some(&current), next, false);
        assert_eq!(batch.changes.len(), 50);
        assert!(hidden.lists[0].iter().all(|(_, m)| m.holes.is_empty()));
    }

    /// A page with a map in the first arm of a condition, with or without a default,
    /// and its only row, which is there for a reason with the label `existence`.
    fn page_with_a_map(
        default: Option<TemplateId>,
        [existence, public]: [TimedLabel; 2],
    ) -> (ExecutablePlan, OutputRow) {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let root = plan.templates.get_mut(&TemplateId(0)).unwrap();
        let selector = *root.holes.keys().next().unwrap();
        root.root = TemplateNode::Region {
            selector,
            arms: [(1, MAP)].into(),
            default,
        };
        let map = TemplateNode::Component {
            component: "cf-map".into(),
            properties: Default::default(),
            events: Default::default(),
            children: vec![],
        };
        let mut arm = root.clone();
        arm.holes.clear();
        for (id, node) in [
            (MAP, map),
            (OTHER, TemplateNode::Fragment { children: vec![] }),
        ] {
            arm.root = node;
            plan.templates.insert(id, arm.clone());
        }
        let key = Datum::new(Value::Int(1), public.clone());
        let row = OutputRow {
            existence: Some(existence),
            id: Id::from_bytes([1; 32]),
            record: Datum::new(Value::Record([(fixture::KEY.0, key)].into()), public),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        (plan, row)
    }
    const MAP: TemplateId = TemplateId(1);
    const OTHER: TemplateId = TemplateId(2);

    /// The page asks for the reason why the row is there too. A default stands for a
    /// value that no arm names. It says nothing about a map that is left out, so it
    /// does not take its place.
    #[test]
    fn a_map_is_left_out_for_the_reason_of_its_row_and_no_default_stands_for_it() {
        let mut labels = LabelDictionary::default();
        let public = labels.public();
        let private = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Label::default()
        };
        let private = labels.intern(private).unwrap();
        for default in [None, Some(OTHER)] {
            for existence in [&public, &private] {
                let (plan, row) = page_with_a_map(default, [existence.clone(), public.clone()]);
                let scene = scene(
                    &plan,
                    executable_hash(&plan).unwrap(),
                    fixture::VIEW,
                    &[row],
                    None,
                    &mut |_, _| Err(Refusal::Missing),
                    Show {
                        hole: &mut |_, _, _, value, _| Ok(Some(value.clone())),
                        place: &mut |around| around.iter().all(|label| *label == public),
                        fits: &mut |_, _, _, _, _| Ok(true),
                    },
                );
                let there = *existence == public;
                if there || default.is_none() {
                    let root = scene.unwrap().root.unwrap();
                    let shown = root.regions[0].1.as_ref().map(|node| node.template);
                    assert_eq!(shown, there.then_some(MAP));
                } else {
                    assert!(scene.is_err());
                }
            }
        }
    }

    /// A plan holds at most 64 values inside each other, and a page at most 32
    /// templates. A page with elements nearly that deep in each of its templates
    /// fits on the stack of a browser, which is 1 MiB.
    #[test]
    fn the_deepest_page_fits_on_the_stack() {
        const TEMPLATES: u32 = 32;
        const ELEMENTS: usize = 56;
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let page = plan.templates[&TemplateId(0)].clone();
        let selector = *page.holes.keys().next().unwrap();
        for id in 0..TEMPLATES {
            let next = (id + 1 < TEMPLATES).then_some((1, TemplateId(id + 1)));
            let mut template = page.clone();
            template.root = TemplateNode::Region {
                selector,
                arms: next.into_iter().collect(),
                default: None,
            };
            for _ in 0..ELEMENTS {
                template.root = TemplateNode::Element {
                    tag: "div".into(),
                    attributes: Default::default(),
                    children: vec![template.root],
                    events: Default::default(),
                };
            }
            plan.templates.insert(TemplateId(id), template);
        }
        let public = LabelDictionary::default().public();
        let key = Datum::new(Value::Int(1), public.clone());
        let row = OutputRow {
            existence: None,
            id: Id::from_bytes([1; 32]),
            record: Datum::new(Value::Record([(fixture::KEY.0, key)].into()), public),
            order: Rc::new(QueryOrder::Ordinal(0)),
        };
        let scene = scene(
            &plan,
            executable_hash(&plan).unwrap(),
            fixture::VIEW,
            &[row],
            None,
            &mut |_, _| Err(Refusal::Missing),
            Show {
                hole: &mut |_, _, _, value, _| Ok(Some(value.clone())),
                place: &mut |_| true,
                fits: &mut |_, _, _, _, _| Ok(true),
            },
        );
        let scene = scene.unwrap();
        let mut at = scene.root.as_ref();
        let mut templates = 0;
        while let Some(node) = at {
            at = node.regions[0].1.as_ref();
            templates += 1;
        }
        assert_eq!(templates, TEMPLATES);
    }
}
