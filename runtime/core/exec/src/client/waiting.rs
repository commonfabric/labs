//! Presses that wait for the answer to an earlier one (CLIENT-141).
//!
//! An event that has no answer yet can change a field of the tab. The page
//! does not show the new value before the answer. A press that uses the field
//! would therefore use its old value.

use super::*;
use crate::RowKey;

/// A region can keep its place while a different template supplies the button.
/// A forwarded verb can also lead to a different handler at the same place.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Control {
    pub instance: InstanceRef,
    pub binding: u32,
    pub plan: PlanHash,
    pub template: TemplateId,
    pub handler: Option<HandlerId>,
}

/// A press that is no event yet. The host makes the same gesture again when
/// the presses before it have their answers.
pub(super) struct Waiting {
    pub id: Vec<u8>,
    pub subscription: u32,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub plan: PlanHash,
    pub number: u32,
    pub control: Control,
    pub provenance: Provenance,

    /// The view of the control, and what the page computes from it.
    pub view: Option<ViewId>,
    pub sent: Vec<(u32, Sent)>,

    /// The argument that the page showed.
    pub argument: Datum,

    /// The values in `sent` that could still change, as the page showed them.
    pub shown: Vec<(u32, Datum)>,

    /// The fields of the tab at the time of the press.
    pub values: Vec<Kept>,
    pub lists: Lists,

    /// Whether the handler can call another instance. `tab` then has the values
    /// of all instances of the space in this tab at the time of the press.
    pub calls: bool,
    pub tab: Vec<SessionOverlay>,

    /// The fields of the tab that its handler reads, and those that it can
    /// change.
    pub read: Vec<FieldUse>,
    pub writes: Vec<FieldUse>,
    pub footprint: Option<Footprint>,

    /// The presses that this one waits for.
    pub earlier: Vec<Vec<u8>>,

    /// The earlier press that this one repeats.
    pub repeats: Option<Vec<u8>>,

    /// Whether the press has lost its target or an answer that it needs.
    pub over: bool,
}

/// What the host learns about a press that waits.
pub struct Wait {
    pub subscription: u32,

    /// Names the press when the host makes the gesture again.
    pub number: u32,

    /// The identifier of the event that the press can still make.
    pub id: Vec<u8>,

    /// Whether the person made one of the earlier presses in the same way.
    pub repeats: bool,

    /// The earlier presses, by the identifiers of their events.
    pub earlier: Vec<Vec<u8>>,
}

impl Waiting {
    /// Takes over what an answer says about other presses and about rows.
    pub fn settle(&mut self, rejected: &PlanMap<Vec<u8>, Reason>, rekeys: &PlanMap<Id, Id>) {
        self.over |= (self.repeats.as_ref()).is_some_and(|id| rejected.contains_key(id));
        for overlay in self.lists.edits.iter_mut().chain(&mut self.tab) {
            rekey_edits(&mut overlay.edits, rekeys);
        }
        let shown = self.shown.iter_mut().map(|(_, value)| value);
        let kept = self.values.iter_mut().map(|field| &mut field.value);
        for value in shown.chain([&mut self.argument]).chain(kept) {
            for (&old, &new) in rekeys {
                rewrite_reference(value, old, new);
            }
        }
        if let Some(control) = &mut self.provenance.control {
            let around = control.path.iter_mut().map(|step| &mut step.row);
            for row in around.chain(&mut control.row) {
                *row = rekeys.get(row).copied().unwrap_or(*row);
            }
        }
    }

    /// A saved press can name a row that only the prediction made. Apply
    /// the same rule as for the tab, including to values since edited.
    pub fn forget(
        &mut self,
        event: &Pending,
        plan: &ExecutablePlan,
        lost: &PlanSet<Id>,
        public: &TimedLabel,
    ) {
        if lost.is_empty() || event.ordinal >= u64::from(self.number) {
            return;
        }
        let mut in_tab = lost.clone();
        for overlay in &mut self.tab {
            if overlay.ordinal > event.ordinal
                && overlay.belongs(&event.space, &event.instance, event.lineage)
            {
                matching::forget_rows(plan, &mut overlay.edits, &mut in_tab, public);
            }
        }
        if (&event.space, &event.instance, event.plan) != (&self.space, &self.instance, self.plan) {
            return;
        }
        let mut removed = lost.clone();
        for overlay in &mut self.lists.edits {
            if overlay.ordinal > event.ordinal {
                matching::forget_rows(plan, &mut overlay.edits, &mut removed, public);
            }
        }
        let lost = &removed;
        self.over |= matching::names(&self.argument, lost)
            || self
                .shown
                .iter()
                .any(|(_, value)| matching::names(value, lost));
        self.values.retain_mut(|kept| {
            if !matching::names(&kept.value, lost) {
                return true;
            }
            let field = &plan.relations[&kept.row.relation].fields[&kept.field];
            let Some(value) = matching::without_rows(plan, field, &kept.value, lost, public) else {
                return false;
            };
            kept.value = value;
            true
        });
    }

    /// Follows what an answer did to the values that the press uses.
    pub fn follow(&mut self, answered: &SessionOverlay) {
        if answered.ordinal >= u64::from(self.number) {
            return;
        }
        if self.calls && answered.space == self.space {
            BrowserCore::apply_answer(&mut self.tab, answered.clone());
        }
        if (&answered.space, &answered.instance, answered.plan)
            != (&self.space, &self.instance, self.plan)
        {
            return;
        }
        if let Some(edits) = self.lists.list_edits(answered) {
            BrowserCore::apply_answer(&mut self.lists.edits, edits);
        }
        for edit in &answered.edits {
            if let RowChange::Set(row, set, value) = &edit.change {
                for kept in &mut self.values {
                    if kept.row == *row && kept.field == *set && kept.set < answered.ordinal {
                        kept.set = answered.ordinal;
                        kept.value = value.clone();
                    }
                }
            }
        }
    }

    /// Gives `world` the values at the time of the press for the fields that
    /// the person has set since.
    pub fn restore(
        &self,
        world: &mut World,
        local: &[SessionOverlay],
        request: &BrowserSubscription,
        lineage: LineageId,
    ) {
        for kept in &self.values {
            if set_at(local, request, lineage, &kept.row, kept.field) > u64::from(self.number)
                && let Some(row) = world.rows.get_mut(&kept.row)
            {
                row.fields.insert(kept.field, kept.value.clone());
            }
        }
    }
}

/// A later removal can discard the edit that created a row. Keep the edits
/// that give the lists their rows, order and labels until the press resumes.
#[derive(Default)]
pub(super) struct Lists {
    relations: Vec<RelationId>,
    edits: Vec<SessionOverlay>,
}

impl Lists {
    pub fn keep(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        local: &[SessionOverlay],
        request: &BrowserSubscription,
    ) {
        for &id in plan.relations.keys() {
            if tab_lists::is_list(plan, policy, id) {
                self.relations.push(id);
            }
        }
        for overlay in local {
            if overlay.belongs(&request.space, &request.instance, plan.header.lineage)
                && let Some(edits) = self.list_edits(overlay)
            {
                self.edits.push(edits);
            }
        }
    }

    fn list_edits(&self, overlay: &SessionOverlay) -> Option<SessionOverlay> {
        if self.relations.is_empty() {
            return None;
        }
        let in_list = |edit: &Staged| match &edit.change {
            RowChange::Set(key, ..)
            | RowChange::Create(key, _)
            | RowChange::Remove(key)
            | RowChange::MoveAfter(key, _) => self.relations.contains(&key.relation),
            _ => false,
        };
        if !overlay.edits.iter().any(in_list) {
            return None;
        }
        let mut kept = overlay.clone();
        kept.edits.retain(in_list);
        Some(kept)
    }

    pub fn restore(
        &self,
        world: &mut World,
        request: &BrowserSubscription,
        plan: &crate::VerifiedPlan,
        partition: u32,
    ) {
        for &relation in &self.relations {
            for key in world.ordered_keys(relation) {
                world.rows.remove(&key);
                world.row_order.remove(&key);
                world.partitions.remove(&key);
            }
        }
        apply_session(
            world,
            &self.edits,
            &request.space,
            &request.instance,
            plan,
            partition,
        );
    }
}

/// The value of a field of the tab.
pub(super) struct Kept {
    row: RowKey,
    field: FieldId,

    /// The number of the gesture that set it, or zero if no gesture of this
    /// page did.
    set: u64,
    value: Datum,
}

/// The number of the last gesture that gave the field its value.
fn set_at(
    local: &[SessionOverlay],
    request: &BrowserSubscription,
    lineage: LineageId,
    key: &RowKey,
    field: FieldId,
) -> u64 {
    let mut last = 0;
    for edits in local {
        if !edits.belongs(&request.space, &request.instance, lineage) {
            continue;
        }
        for edit in &edits.edits {
            if let RowChange::Set(row, set, _) = &edit.change
                && row == key
                && *set == field
            {
                last = last.max(edits.ordinal);
            }
        }
    }
    last
}

/// Returns the values that `world` has for the tab's own fields.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn tab_values(
    plan: &ExecutablePlan,
    world: &World,
    local: &[SessionOverlay],
    request: &BrowserSubscription,
) -> Vec<Kept> {
    let mut values = Vec::new();
    for (row, field) in world.inputs.values() {
        if let Some(def) = plan.relations.get(&row.relation)
            && def.scope == Scope::PerSession
            && !def.presence()
            && let Some(value) = world.rows.get(row).and_then(|row| row.fields.get(field))
        {
            values.push(Kept {
                row: row.clone(),
                field: *field,
                set: set_at(local, request, plan.header.lineage, row, *field),
                value: value.clone(),
            });
        }
    }
    values
}

/// The number of the value that a text field sends itself, beside those of the
/// arguments.
const TEXT: u32 = u32::MAX;

/// What a control sends of the row that it stands in.
#[derive(Clone, Copy)]
pub(super) enum Sent {
    Column(FieldId),
    Computed(FunctionId),
}

/// The values that the page computes when a person presses the control, each with the
/// number of its argument.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn sent(
    plan: &ExecutablePlan,
    template: TemplateId,
    control: u32,
    binding: &EventBinding,
) -> Vec<(u32, Sent)> {
    let mut sent = Vec::new();
    let mut entered = false;
    for (field, argument) in &binding.arguments {
        let value = match argument {
            EventArgument::Column { field } => Sent::Column(*field),
            EventArgument::Compute { function } => Sent::Computed(*function),
            EventArgument::Payload { .. } => {
                entered = true;
                continue;
            }
            _ => continue,
        };
        sent.push((field.0, value));
    }
    let template = &plan.templates[&template];
    if entered
        && let Some((_, _, Some(attributes))) =
            render::event_control(&template.root, &mut (control as usize))
        && let Some((_, attribute)) =
            (attributes.iter()).find(|(name, _)| matches!(name.index_key(), b"value" | b"checked"))
        && let Some(hole) = attribute.hole().and_then(|id| template.holes.get(&id))
    {
        sent.push((TEXT, Sent::Column(hole.field)));
    }
    sent
}

/// The value with this number that the page shows now.
pub(super) fn shows<'a>(
    number: u32,
    sent: &[(u32, Sent)],
    fields: &'a PlanTable<u32, Datum>,
    row: Option<&'a OutputRow>,
) -> Option<&'a Datum> {
    match sent.last() {
        Some((TEXT, Sent::Column(column))) if number == TEXT => row?.field(*column).ok(),
        _ => fields.get(&number),
    }
}

impl BrowserCore {
    /// Keeps a press until the `earlier` ones have their answers. A preview only
    /// says so.
    pub(super) fn hold<R>(
        &mut self,
        mut press: Waiting,
        earlier: Vec<Vec<u8>>,
        preview: bool,
        publish: impl FnOnce(Submission) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        if press.repeats.is_none() {
            let events =
                (self.pending.iter()).map(|event| (&event.id, &event.control, event.args.first()));
            let others = (self.waiting.iter())
                .map(|other| (&other.id, &other.control, Some(&other.argument)));
            press.repeats = (events.chain(others))
                .find(|(id, place, sent)| {
                    earlier.contains(id)
                        && **place == press.control
                        && sent.is_some_and(|sent| *sent.value == *press.argument.value)
                })
                .map(|(id, ..)| id.clone());
        }
        press.earlier.clone_from(&earlier);
        let reply = publish(Submission {
            wait: Some(Wait {
                subscription: press.subscription,
                number: press.number,
                id: press.id.clone(),
                repeats: press.repeats.is_some(),
                earlier,
            }),
            ..Default::default()
        })?;
        if !preview {
            self.last_event = self.last_event.max(press.number);
            let at = (self.waiting.iter()).position(|other| other.number > press.number);
            self.waiting.insert(at.unwrap_or(self.waiting.len()), press);
        }
        Ok(reply)
    }

    /// The waiting presses of the space that `press` must not overtake because
    /// one of the two calls another instance. What a called verb uses is not
    /// known here.
    pub(super) fn behind_calls(&self, press: &Waiting) -> Vec<Vec<u8>> {
        let others = self.waiting.iter().filter(|other| {
            other.number < press.number
                && other.space == press.space
                && (other.calls || press.calls)
                && match (&other.footprint, &press.footprint) {
                    (Some(a), Some(b)) => !a.independent(b),
                    _ => true,
                }
        });
        others.map(|other| other.id.clone()).collect()
    }

    /// The pending events that made one of `rows`. An event for a pattern inside
    /// of the page names the rows around the pattern, and only the answers to
    /// these events tell which rows they are for the server.
    pub(super) fn creators(&self, press: &Waiting, rows: &PlanSet<Id>) -> Vec<Vec<u8>> {
        let made = self.pending.iter().filter(|event| {
            event.space == press.space
                && event.ordinal < u64::from(press.number)
                && event.allocations.iter().any(|(id, _)| rows.contains(id))
        });
        made.map(|event| event.id.clone()).collect()
    }

    /// The earlier presses that can still change what `press` uses, and the
    /// values in [`Waiting::sent`] that they can change.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn waits_for(
        &self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        press: &Waiting,
    ) -> (Vec<Vec<u8>>, Vec<u32>) {
        let target = (&press.space, &press.instance, press.plan);
        let events = (self.pending.iter())
            .filter(|event| (&event.space, &event.instance, event.plan) == target)
            .map(|event| {
                (
                    &event.id,
                    event.ordinal,
                    event.session_writes.iter().collect::<Vec<_>>(),
                    event.known,
                    None,
                )
            });
        let waiting = (self.waiting.iter())
            .filter(|other| (&other.space, &other.instance, other.plan) == target)
            .map(|other| {
                (
                    &other.id,
                    u64::from(other.number),
                    other.writes.iter().collect(),
                    false,
                    Some(other),
                )
            });
        let mut ids = Vec::new();
        let mut open = Vec::new();
        for (id, ordinal, writes, known, waiting) in events.chain(waiting) {
            if ordinal >= u64::from(press.number) {
                continue;
            }
            // A field that the person has set since cannot change any more.
            let mut can_change = Vec::new();
            for slot in writes {
                if !press.values.iter().any(|kept| {
                    kept.row.relation == slot.relation
                        && kept.field == slot.field
                        && kept.set > ordinal
                }) {
                    can_change.push(slot.clone());
                }
            }
            let reads = |by: &Waiting, writes: &[FieldUse]| {
                by.read.iter().any(|slot| writes.contains(slot))
            };
            let sent = changing(plan, policy, press.view, &press.sent, &can_change);
            if !sent.is_empty()
                || !known && reads(press, &can_change)
                || waiting.is_some_and(|earlier| {
                    // The later one must not take away what this one uses.
                    reads(earlier, &press.writes)
                        || !changing(plan, policy, earlier.view, &earlier.sent, &press.writes)
                            .is_empty()
                        || match (&earlier.footprint, &press.footprint) {
                            (Some(a), Some(b)) => !a.independent(b),
                            _ => true,
                        }
                })
            {
                ids.push(id.clone());
                open.extend(sent);
            }
        }
        (ids, open)
    }
}

/// The fields that a handler uses through its state. The type of a reference
/// tells which relations can hold its row.
pub(super) fn through(
    plan: &ExecutablePlan,
    def: &HandlerDef,
    uses: &PlanTable<ParameterId, PlanKeys<FieldId>>,
) -> Vec<FieldUse> {
    let mut result = Vec::new();
    for (param, fields) in uses {
        let input = def.state.get(param).and_then(|id| plan.inputs.get(id));
        let Some(TypeDef::Reference {
            kind: RefKind::Writable { row_type, .. } | RefKind::RowRef { row_type },
        }) = input.and_then(|input| plan.types.get(input.ty.0 as usize))
        else {
            continue;
        };
        for (&relation, target) in &plan.relations {
            if target.row_type == *row_type {
                result.extend(fields.iter().map(|&field| FieldUse { relation, field }));
            }
        }
    }
    result
}

/// Adds the fields of the tab in the queries that a handler reads.
pub(super) fn queried(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    def: &HandlerDef,
    read: &mut Vec<FieldUse>,
) {
    if def.effects.reads.queries.is_empty() {
        return;
    }
    let mut fields = PlanKeys::new();
    let mut relations = PlanKeys::new();
    let mut inputs = PlanKeys::new();
    for id in &def.effects.reads.queries {
        let dependencies = plan.queries[id].walk_dependencies(plan, |query, enqueue| {
            for parameter in &query.parameters {
                if let ParameterSource::Input { input } = parameter.source {
                    inputs.insert(input);
                }
            }
            for input in &query.inputs {
                use ViewInput::*;
                match input {
                    Binding { input } | MirrorPosition { input } => {
                        inputs.insert(*input);
                    }
                    BindingRelation { input, relation } => {
                        inputs.insert(*input);
                        relations.insert(*relation);
                    }
                    ThroughField { field, target } => {
                        fields.insert(field.clone());
                        relations.insert(*target);
                    }
                    Override { field } => {
                        fields.insert(field.clone());
                    }
                    Relation { relation } | NextExpiry { relation } => {
                        relations.insert(*relation);
                    }
                    View { view } => enqueue(&plan.views[view].query),
                    Members { collection, .. } => match collection {
                        CollectionSource::Relation { relation } => {
                            relations.insert(*relation);
                        }
                        CollectionSource::Field { field } => {
                            fields.insert(field.clone());
                        }
                        CollectionSource::Binding { input } => {
                            inputs.insert(*input);
                        }
                        CollectionSource::Query { query } => enqueue(query),
                    },
                    PolicyPosition | GrantPosition | Viewer | CurrentDate | TimeBucket { .. } => {}
                }
            }
        });
        for function in plan.reachable(dependencies.functions).into_iter().flatten() {
            let uses = &plan.functions[function.0 as usize].effects.reads;
            inputs.extend(uses.inputs.iter().copied());
            fields.extend(uses.fields.iter().cloned());
            relations.extend(uses.relations.iter().copied());
        }
    }
    for (input, field) in &policy.inputs {
        let def = &plan.relations[&field.relation];
        if def.scope == Scope::PerSession
            && !def.presence()
            && (inputs.contains(input)
                || fields.contains(field)
                || relations.contains(&field.relation))
        {
            read.push(field.clone());
        }
    }
}

/// The values in `sent` that can change with the fields in `open`.
/// Where the plan does not show what a value depends on, it depends on all
/// fields that the view reads.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn changing(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    view: Option<ViewId>,
    sent: &[(u32, Sent)],
    open: &[FieldUse],
) -> Vec<u32> {
    let mut found = Vec::new();
    if open.is_empty() || sent.is_empty() {
        return found;
    }
    // A part can forward a press to its page. Only the part has the
    // view that computed the arguments. Check each of them on the retry.
    let Some(view) = view else {
        return sent.iter().map(|(number, _)| *number).collect();
    };
    let follow = Follow { plan, policy, open };
    let rows = follow.view(view);
    let any = views::session_fields(plan, policy, std::iter::once(view))
        .iter()
        .any(|field| open.contains(field));
    for (number, sent) in sent {
        // The person saw this row. A field that only decides which rows the
        // page shows does not count.
        let changes = rows.as_ref().and_then(|rows| match sent {
            Sent::Column(field) => Some(rows.parts.has(0, field.0)),
            Sent::Computed(function) => {
                let result = follow.function(*function, 1, &rows.parts)?;
                let ty = plan.functions.get(function.0 as usize)?.body.result;
                Some(result.sends(plan, 0, ty))
            }
        });
        if changes.unwrap_or(any) {
            found.push(*number);
        }
    }
    found
}

/// The parts of some values that can change: the number of a value, and a field
/// of it or `WHOLE`. The variables of a function have the numbers from `LOCAL`.
#[derive(Clone, Default)]
struct Parts(Vec<(u32, u32)>);
const WHOLE: u32 = u32::MAX;
const LOCAL: u32 = 1 << 31;

impl Parts {
    fn add(&mut self, value: u32, part: u32) {
        if !self.0.contains(&(value, part)) {
            self.0.push((value, part));
        }
    }

    /// Whether this field of the value can change.
    fn has(&self, value: u32, part: u32) -> bool {
        self.0.contains(&(value, part)) || self.0.contains(&(value, WHOLE))
    }

    /// Whether anything in the value can change.
    fn any(&self, value: u32) -> bool {
        self.0.iter().any(|(of, _)| *of == value)
    }

    /// Whether an event with the value can change. It names a row, whatever the
    /// fields of the row hold.
    fn sends(&self, plan: &ExecutablePlan, value: u32, ty: Option<TypeId>) -> bool {
        let row = matches!(
            ty.and_then(|ty| plan.types.get(ty.0 as usize)),
            Some(TypeDef::Reference { .. })
        );
        self.0.contains(&(value, WHOLE)) || !row && self.any(value)
    }

    /// Gives `to` the parts that `from` has in `other`.
    fn copy(&mut self, to: u32, other: &Self, from: u32) {
        for &(value, part) in &other.0 {
            if value == from {
                self.add(to, part);
            }
        }
    }
}

/// What can change of the rows that a step of a query gives.
#[derive(Clone)]
struct Rows {
    /// The parts of each row, which is the value with the number 0.
    parts: Parts,
    /// Whether it can give other rows.
    others: bool,
}

/// What an operation uses, also in its blocks and in the functions that it calls.
#[derive(Default)]
struct Found {
    values: Vec<u32>,
    sets: Vec<u32>,
    /// Whether it changes a list, a map or a set.
    changes: bool,
    /// Whether it depends on something that the code does not show.
    hidden: bool,
}

/// Follows fields of the tab that can change through the steps of a query. Each
/// method returns `None` where the plan does not show what a value depends on.
struct Follow<'a> {
    plan: &'a ExecutablePlan,
    policy: &'a BrowserPolicy,
    open: &'a [FieldUse],
}

impl Follow<'_> {
    fn view(&self, view: ViewId) -> Option<Rows> {
        let query = self.plan.queries.get(&self.plan.views.get(&view)?.query)?;
        let mut steps = Vec::new();
        // The steps before a step have the lower numbers.
        for node in &query.nodes {
            let rows = self.step(query, &node.operator, &steps);
            steps.push(rows);
        }
        steps.swap_remove(query.output.node.0 as usize)
    }

    fn step(&self, query: &QueryDef, operator: &Operator, steps: &[Option<Rows>]) -> Option<Rows> {
        let rows = |from: &QueryEdge| steps.get(from.node.0 as usize)?.clone();
        let mut result = Rows {
            parts: Parts::default(),
            others: false,
        };
        let (sources, arguments, function) = match operator {
            Operator::Scan { relation } => {
                self.stored(*relation, 0, &mut result.parts);
                return Some(result);
            }
            Operator::PointRead {
                relation,
                reference,
            } => {
                self.stored(*relation, 0, &mut result.parts);
                if self.argument(query, reference)? {
                    result.parts.add(0, WHOLE);
                    result.others = true;
                }
                return Some(result);
            }
            Operator::Filter { from, predicate } => {
                result = rows(from)?;
                result.others |= self.function(*predicate, 1, &result.parts)?.any(0);
                return Some(result);
            }
            Operator::Sort { from, compare } => {
                result = rows(from)?;
                let mut both = result.parts.clone();
                both.copy(1, &result.parts, 0);
                result.others |= self.function(*compare, 2, &both)?.any(0);
                return Some(result);
            }
            Operator::Map { from, function, .. } => {
                result = rows(from)?;
                result.parts = self.function(*function, 1, &result.parts)?;
                return Some(result);
            }
            Operator::Window { from, spec } => {
                result = rows(from)?;
                let anchor = match &spec.anchor {
                    WindowAnchor::Cursor { value } => Some(value),
                    _ => None,
                };
                let values = [anchor, spec.offset.as_ref(), Some(&spec.count)];
                for value in values.into_iter().flatten() {
                    result.others |= self.argument(query, value)?;
                }
                return Some(result);
            }
            Operator::Union { sources } => {
                for from in sources {
                    let rows = rows(from)?;
                    result.parts.copy(0, &rows.parts, 0);
                    result.others |= rows.others;
                }
                return Some(result);
            }
            Operator::Apply { sources, function } => {
                (sources, <&[QueryArgument]>::default(), function)
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            }
            | Operator::Project {
                sources,
                arguments,
                function,
                ..
            } => (sources, arguments.as_slice(), function),
            _ => return None,
        };
        let mut given = Parts::default();
        let mut count = 0;
        for from in sources {
            let rows = rows(from)?;
            if rows.others || rows.parts.any(0) {
                given.add(count, WHOLE);
            }
            count += 1;
        }
        // A shared value comes from the lists and the values before the first one.
        let fixed = count + QueryArgument::split_shared(arguments).0.len() as u32;
        for argument in arguments {
            let changes = match argument {
                QueryArgument::Shared { function, field } => {
                    self.function(*function, fixed, &given)?.has(0, *field)
                }
                argument => self.argument(query, argument)?,
            };
            if changes {
                given.add(count, WHOLE);
            }
            count += 1;
        }
        let Operator::Project {
            from,
            filter,
            first,
            ..
        } = operator
        else {
            result.parts = self.function(*function, count, &given)?;
            result.others = result.parts.has(0, WHOLE);
            return Some(result);
        };
        // The function receives the row last.
        result = rows(from)?;
        given.copy(count, &result.parts, 0);
        let made = self.function(*function, count + 1, &given)?;
        if *filter {
            result.others |= made.any(0);
        } else {
            result.parts = made;
        }
        // Another row can become the first one.
        if *first && result.others {
            result.parts.add(0, WHOLE);
        }
        Some(result)
    }

    /// Whether the field can change and belongs to the tab alone.
    fn opens(&self, field: &FieldUse) -> bool {
        self.open.contains(field)
            && (self.plan.relations.get(&field.relation)).is_some_and(|def| !def.presence())
    }

    /// Adds the fields of a row that can change. Returns whether there are any.
    fn stored(&self, relation: RelationId, value: u32, parts: &mut Parts) -> bool {
        for field in self.open {
            if field.relation == relation && self.opens(field) {
                parts.add(value, field.field.0);
            }
        }
        parts.any(value)
    }

    fn argument(&self, query: &QueryDef, argument: &QueryArgument) -> Option<bool> {
        let id = match argument {
            QueryArgument::Parameter { id }
            | QueryArgument::GuardedParameter { id, .. }
            | QueryArgument::ComputeWithParameter { id, .. } => id,
            QueryArgument::Constant { .. } | QueryArgument::Compute { .. } => return Some(false),
            _ => return None,
        };
        let parameter = query.parameters.iter().find(|given| given.id == *id)?;
        let ParameterSource::Input { input } = parameter.source else {
            return Some(false);
        };
        let field = self.policy.inputs.get(&input);
        Some(field.is_some_and(|field| self.opens(field)))
    }

    /// The parts of what a function returns that can change with the parts of
    /// its `count` parameters in `given`. The result is the value with the
    /// number 0.
    fn function(&self, function: FunctionId, count: u32, given: &Parts) -> Option<Parts> {
        let body = &self.plan.functions.get(function.0 as usize)?.body;
        let Exit::Return { value: Some(value) } = body.exit else {
            return None;
        };
        if body.parameters.len() != count as usize {
            return None;
        }
        let mut parts = Parts::default();
        for value in 0..count {
            parts.copy(value, given, value);
        }
        // A list can get a value after another value was made from the list.
        loop {
            let before = parts.0.len();
            let mut slot = count;
            for instruction in &body.instructions {
                self.instruction(body, instruction, slot, &mut parts)?;
                slot += u32::from(instruction.result.is_some());
            }
            if parts.0.len() == before {
                break;
            }
        }
        // A function that makes the only row of a view returns a list.
        let value = views::single_record(body, value).unwrap_or(value);
        let mut result = Parts::default();
        result.copy(0, &parts, value.0);
        Some(result)
    }

    /// Adds what can change by an instruction. Its result, if it has one, is
    /// the value `slot`.
    fn instruction(
        &self,
        body: &Block,
        Instruction { operation, result }: &Instruction,
        slot: u32,
        parts: &mut Parts,
    ) -> Option<()> {
        match operation {
            Operation::RowGet {
                row: from,
                field: FieldId(part),
            }
            | Operation::RecordGet {
                record: from,
                field: part,
            } => {
                if parts.has(from.0, *part) {
                    parts.add(slot, WHOLE);
                }
                return Some(());
            }
            Operation::RecordNew { fields } => {
                for entry in fields {
                    if parts.sends(self.plan, entry.value.0, type_of(body, entry.value.0)) {
                        parts.add(slot, entry.field);
                    }
                }
                return Some(());
            }
            Operation::RowResolve { row: from, .. }
            | Operation::Copy { value: from }
            | Operation::OptionalSome { value: from }
            | Operation::OptionalGet { value: from } => {
                parts.copy(slot, &parts.clone(), from.0);
                if let Operation::RowResolve { relation, .. } = operation {
                    self.stored(*relation, slot, parts);
                }
                return Some(());
            }
            _ => {}
        }
        let mut found = self.uses(operation)?;
        if !found.hidden && !found.values.iter().any(|value| parts.any(*value)) {
            return Some(());
        }
        if result.is_some() {
            parts.add(slot, WHOLE);
        }
        for local in found.sets {
            parts.add(local, WHOLE);
        }
        if !found.changes {
            return Some(());
        }
        // Each list or map that it takes can now hold the other values. The
        // same one can also be in what it was taken from.
        let mut seen = Vec::new();
        while let Some(value) = found.values.pop() {
            if seen.contains(&value) || self.plain(type_of(body, value)) {
                continue;
            }
            seen.push(value);
            parts.add(value, WHOLE);
            if value < LOCAL {
                if let Some((_, operation)) = views::producer(body, ValueId(value)) {
                    found.values.extend(self.uses(operation)?.values);
                }
                continue;
            }
            for instruction in &body.instructions {
                let other = self.uses(&instruction.operation)?;
                if other.sets.contains(&value) {
                    found.values.extend(other.values);
                }
            }
        }
        Some(())
    }

    /// Whether a value of this type holds no list, map or set.
    fn plain(&self, ty: Option<TypeId>) -> bool {
        matches!(
            ty.and_then(|ty| self.plan.types.get(ty.0 as usize)),
            Some(
                TypeDef::Unit
                    | TypeDef::Bool
                    | TypeDef::Number
                    | TypeDef::Int
                    | TypeDef::Decimal { .. }
                    | TypeDef::String
                    | TypeDef::Principal
                    | TypeDef::Time
                    | TypeDef::Date
                    | TypeDef::Enum { .. }
                    | TypeDef::Reference { .. }
            )
        )
    }

    /// Reads an operation. Returns `None` if one of its blocks can end the
    /// function.
    fn uses(&self, operation: &Operation) -> Option<Found> {
        use Operation::*;
        let mut found = Found::default();
        operation
            .clone()
            .visit_operands(|value| found.values.push(value.0));
        let mut called = Vec::new();
        // The variables and the exits of a called function are its own.
        let mut pending = vec![(operation, false)];
        while let Some((operation, inner)) = pending.pop() {
            match operation {
                LocalGet { local } if !inner => found.values.push(LOCAL | local.0),
                LocalSet { local, .. } if !inner => found.sets.push(LOCAL | local.0),
                Query { .. }
                | QueryRef { .. }
                | OutputRead { .. }
                | TextSearch { .. }
                | Nearest { .. } => found.hidden = true,
                // The operation can use the fields of a row that it only names.
                RowResolve { relation, .. } => {
                    found.hidden |= self.stored(*relation, 0, &mut Parts::default());
                }
                ArrayPush { .. }
                | ArrayPop { .. }
                | ArrayShift { .. }
                | ArraySet { .. }
                | ArraySplice { .. }
                | ArrayReverse { .. }
                | ArrayFill { .. }
                | ArraySort { .. }
                | MapSet { .. }
                | MapDelete { .. }
                | MapClear { .. }
                | SetAdd { .. }
                | SetDelete { .. }
                | SetClear { .. } => found.changes = true,
                Call { function, .. } if !called.contains(function) => {
                    called.push(*function);
                    let body = &self.plan.functions.get(function.0 as usize)?.body;
                    for instruction in &body.instructions {
                        pending.push((&instruction.operation, true));
                    }
                }
                _ => {}
            }
            let mut blocks = Vec::new();
            operation.push_blocks(&mut blocks);
            for block in blocks {
                if !inner && matches!(block.exit, Exit::Return { .. }) {
                    return None;
                }
                for instruction in &block.instructions {
                    pending.push((&instruction.operation, inner));
                }
            }
        }
        Some(found)
    }
}

/// The type of a value in the outer block of a function. A variable has none.
fn type_of(body: &Block, value: u32) -> Option<TypeId> {
    if let Some(ty) = body.parameters.get(value as usize) {
        return Some(*ty);
    }
    let (at, _) = views::producer(body, ValueId(value))?;
    body.instructions[at].result
}
