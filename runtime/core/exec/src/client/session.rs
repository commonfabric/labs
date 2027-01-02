//! The session values that a run on the server leaves in the tab of its event.
//!
//! A browser can lack stored rows that a handler reads. A replay of the
//! handler on the browser's image could then write another value, or none
//! (CLIENT-54).

use super::*;
use crate::{
    Reference, Row, RowKey,
    runtime::{Destination, Run},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::Label;

/// Every session value that the committed run of one event wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionResult {
    pub event: Vec<u8>,
    /// The instance that the changes belong to, if a called verb made some of them.
    /// Otherwise they are those of the instance that got the event.
    pub called: Option<[u8; 32]>,
    /// The plan that declares the fields.
    pub plan: PlanHash,
    pub changes: TabChanges,
}

/// What a run changed in the tab of its event. A part is absent if the tab does
/// not learn it. The browser then keeps what its own run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabChanges {
    /// The fields that the tab has once.
    pub fields: Option<Vec<(FieldUse, views::Field)>>,
    /// Fields that the run wrote too, and whose values cannot go to the tab. The
    /// browser keeps its own ones. As for a list, only a session that may know
    /// the label learns of them, and the label is not sent.
    pub kept: Vec<(FieldUse, Label)>,
    pub lists: Option<ListChanges>,
    /// The fields that called verbs wrote, in ascending order. The changes above
    /// also have what the event's own handler did, and unchanged lists.
    pub given: Vec<FieldUse>,
}

/// The changes of each list that the handler can write, also of one that this
/// run left as it was.
pub type ListChanges = Vec<(RelationId, ListChange)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListChange {
    /// Who may know which rows the list has.
    pub label: Label,
    /// The changes in their order.
    pub steps: Vec<ListStep>,
    /// The tab may not learn what changed. There are no steps then, and the
    /// browser keeps what its own run did. The label is that of what decided the
    /// change. Only a session that may know it learns of the change at all, and
    /// the label itself stays on the server.
    pub withheld: Option<Label>,
}

impl ListChange {
    /// Whether the tab learns the whole change.
    pub(super) fn stated(&self) -> bool {
        let states = |step: &ListStep| match step {
            ListStep::Put { fields, .. } => {
                let mut values = fields.iter();
                values.all(|(_, value)| matches!(value, ListValue::Stated(_)))
            }
            ListStep::Remove { .. } => true,
        };
        self.withheld.is_none() && self.steps.iter().all(states)
    }
}

/// One change of a list.
#[derive(Clone, Debug, PartialEq)]
pub enum ListStep {
    Put {
        id: [u8; 32],
        place: ListPlace,
        /// The values that change. A new row has all of its values here.
        fields: Vec<(FieldId, ListValue)>,
    },
    Remove {
        id: [u8; 32],
    },
}

/// What a step says of a value.
#[derive(Clone, Debug, PartialEq)]
pub enum ListValue {
    Stated(views::Field),
    /// The row has a value here that a later event could not restore the label
    /// of. The browser keeps its own one. As for a list, only a session that may
    /// know the label learns that there is a value, and the label is not sent.
    Withheld(Label),
}

/// Where a step puts its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListPlace {
    /// The row stays where it is.
    Kept,
    /// The row is new and becomes the last one. A browser that ran the same
    /// handler finds its own row by the way in which the run created it.
    New(Creation),
    /// The row goes behind this one.
    After([u8; 32]),
}

/// What a session learns of the lists of its tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Told {
    /// The page does not understand changes of its lists.
    Nothing,
    Rows,
    /// Also the place in which the run created each row. It tells on what the
    /// handler branched, so a session with limits does not get it.
    Places,
}

/// What the handlers of one event did in one instance.
pub struct Ran<'a> {
    pub handlers: &'a [HandlerId],
    /// Their changes in the order of the runs.
    pub changes: &'a [Staged],
    /// The rows that the runs created.
    pub allocations: &'a PlanTable<Id, Creation>,
}

impl<'a> Ran<'a> {
    pub fn once(handler: &'a HandlerId, run: &'a Run) -> Self {
        Self {
            handlers: std::slice::from_ref(handler),
            changes: &run.changes,
            allocations: &run.observations.allocations,
        }
    }

    fn declared(&self, plan: &'a ExecutablePlan) -> Vec<&'a HandlerDef> {
        let handlers = self.handlers.iter();
        handlers.filter_map(|id| plan.handlers.get(id)).collect()
    }
}

/// How a page receives changes of its lists.
pub struct ListDelivery {
    pub told: Told,
    /// Counts the packed changes and the evidence that stays on the server.
    pub bytes: fn(&ListChanges) -> Option<usize>,
}

/// Bound the work of collecting steps and the size of the packed result
/// separately. The browser keeps what its own run did above either limit.
const MAX_LIST_BYTES: usize = 262_144;

/// Collects what `ran` changed in the tab of its event. `owner` names the
/// instance and the partition of the tab. Returns nothing if no
/// handler can write there. A value that cannot leave the server and come
/// back stays out. The browser may have predicted the handler, but the server
/// does not know with which rows.
pub fn tab_changes(
    plan: &ExecutablePlan,
    ran: &Ran,
    world: &World,
    owner: ([u8; 32], u32),
    labels: &mut LabelDictionary,
    delivery: ListDelivery,
) -> Option<TabChanges> {
    let told = delivery.told;
    let mut lists = (told != Told::Nothing)
        .then(|| list_changes(plan, world, ran, labels, told))
        .flatten();
    let mut rows: PlanSet<_> = lists
        .iter()
        .flatten()
        .filter_map(|(id, list)| list.withheld.is_none().then_some(*id))
        .collect();
    // A later step can withhold a whole list. Only now do we know which
    // row identifiers the browser can restore in other lists and fields.
    for (_, list) in lists.iter_mut().flatten() {
        for step in &mut list.steps {
            if let ListStep::Put { fields, .. } = step {
                for (_, field) in fields {
                    if let ListValue::Stated(value) = field
                        && !references_fit(plan, value, &rows)
                    {
                        let label = value.labels.iter().fold(Label::default(), |all, part| {
                            commonfabric_core_kernel::join_labels(&all, part)
                        });
                        *field = ListValue::Withheld(label);
                    }
                }
            }
        }
    }
    // Measure the values that remain after withholding references. Fields
    // cannot name rows of a list that the answer leaves out.
    if let Some(changes) = &lists
        && (delivery.bytes)(changes).is_none_or(|n| n > MAX_LIST_BYTES)
    {
        lists = None;
        rows.clear();
    }
    let values = session_values(plan, world, ran, owner, labels, &rows)
        // An older page would take back what its own run did to the other fields.
        .filter(|(_, kept)| kept.is_empty() || told != Told::Nothing);
    let (fields, kept) = values.unzip();
    (fields.is_some() || lists.is_some()).then_some(TabChanges {
        fields,
        kept: kept.unwrap_or_default(),
        lists,
        given: vec![],
    })
}

/// The values of fields, and the fields whose values stay on the server.
type Fields = (Vec<(FieldUse, views::Field)>, Vec<(FieldUse, Label)>);

/// Whether the browser gets the identities of all the tab rows in a value.
fn references_fit(plan: &ExecutablePlan, value: &views::Field, rows: &PlanSet<RelationId>) -> bool {
    value
        .references
        .values()
        .all(|id| plan.relations[id].scope != Scope::PerSession || rows.contains(id))
}

/// Collects what `ran` wrote to the session fields of `instance`. `rows` names
/// the lists that the browser can restore.
fn session_values(
    plan: &ExecutablePlan,
    world: &World,
    ran: &Ran,
    (instance, partition): ([u8; 32], u32),
    labels: &LabelDictionary,
    rows: &PlanSet<RelationId>,
) -> Option<Fields> {
    let declared = ran.declared(plan);
    if !declared.iter().any(|def| writes_session(plan, def, world)) {
        return None;
    }
    let mut values = PlanTable::new();
    for (slot, value) in written(plan, ran.changes, instance, partition) {
        // Without the lists, the browser's own run creates the rows of a tab
        // list, with other identities than this run.
        let packed = returnable(plan, world, (slot.relation, slot.field), value, labels)
            .filter(|packed| references_fit(plan, packed, rows));
        let left = match packed {
            Some(packed) => Ok(packed),
            None => Err(whole(value, labels)?),
        };
        values.insert(slot, left);
    }
    let mut fields = Fields::default();
    for (slot, left) in values {
        match left {
            Ok(value) => fields.0.push((slot, value)),
            Err(label) => fields.1.push((slot, label)),
        }
    }
    Some(fields)
}

/// The writes of `changes` to the session fields of `instance`, in their order.
fn written<'a>(
    plan: &'a ExecutablePlan,
    changes: &'a [Staged],
    instance: [u8; 32],
    partition: u32,
) -> impl Iterator<Item = (FieldUse, &'a Datum)> {
    changes.iter().filter_map(move |entry| {
        let RowChange::Set(key, field, value) = &entry.change else {
            return None;
        };
        let relation = &plan.relations[&key.relation];
        let held = relation.scope == Scope::PerSession
            && !relation.presence()
            && *key == session_key(instance, key.relation, partition);
        held.then(|| {
            let slot = FieldUse {
                relation: key.relation,
                field: *field,
            };
            (slot, value)
        })
    })
}

/// The session fields of `instance` that `changes` set, for a server that keeps
/// them for the session. It leaves out a value that cannot be kept.
pub fn called_writes(
    plan: &ExecutablePlan,
    changes: &[Staged],
    instance: [u8; 32],
    partition: u32,
    labels: &LabelDictionary,
) -> Result<PlanTable<FieldUse, views::Field>, Refusal> {
    let mut fields = PlanTable::new();
    for (slot, value) in written(plan, changes, instance, partition) {
        let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
        let mut packed = views::Field::pack(plan, ty, value, labels)?;
        if !whole_form(value) {
            // A later call must not read what the field held before.
            packed = views::Field {
                wrapped: false,
                reason: Some(UnavailableReason::Refused),
                value: None,
                ..packed
            };
        }
        fields.insert(slot, packed);
    }
    Ok(fields)
}

/// Whether a packed value keeps all of `value`. The packed form of a pattern
/// reference has no bound inputs.
fn whole_form(value: &Datum) -> bool {
    let inner = match &*value.value {
        Value::Some(inner) => inner,
        _ => value,
    };
    !matches!(*inner.value, Value::Reference(Reference::Pattern { .. }))
}

/// Whether the browser would not learn what `changes` did to a list, given what
/// it gets in `left`. This is for a handler that the browser does not run itself.
pub fn hides_list(
    plan: &ExecutablePlan,
    changes: &[Staged],
    (instance, partition): ([u8; 32], u32),
    left: Option<&TabChanges>,
) -> bool {
    let lists = || left.iter().flat_map(|left| left.lists.iter().flatten());
    changes.iter().any(|entry| {
        let key = match &entry.change {
            RowChange::Create(key, _)
            | RowChange::Set(key, ..)
            | RowChange::MoveAfter(key, _)
            | RowChange::Remove(key) => key,
            _ => return false,
        };
        let relation = &plan.relations[&key.relation];
        let list = lists().find(|(id, _)| *id == key.relation);
        relation.scope == Scope::PerSession
            && !relation.presence()
            && list.is_none_or(|(_, list)| !list.stated())
            && *key != session_key(instance, key.relation, partition)
    })
}

/// Whether `left` lacks the value of a field that `changes` set. The browser then
/// keeps the value of its own run.
pub fn hides_field(
    plan: &ExecutablePlan,
    changes: &[Staged],
    (instance, partition): ([u8; 32], u32),
    left: Option<&TabChanges>,
) -> bool {
    let known = left.and_then(|left| left.fields.as_deref()).unwrap_or(&[]);
    written(plan, changes, instance, partition)
        .any(|(slot, _)| !known.iter().any(|(field, _)| *field == slot))
}

/// The confidentiality of everything in a value.
fn whole(value: &Datum, labels: &LabelDictionary) -> Option<Label> {
    Some(Label {
        integrity: vec![],
        ..views::joined(value, labels).ok()?
    })
}

/// Packs a value that the browser holds from now on. The browser cannot vouch
/// for it, and a later event carries it without its label. A value is therefore
/// returned only if every read of its field adds the same confidentiality again.
fn returnable(
    plan: &ExecutablePlan,
    world: &World,
    (relation, field): (RelationId, FieldId),
    value: &Datum,
    labels: &LabelDictionary,
) -> Option<views::Field> {
    let ty = &plan.relations[&relation].fields[&field].ty;
    if !whole_form(value) {
        return None;
    }
    let mut packed = views::Field::pack(plan, ty, value, labels).ok()?;
    let declared = world.field_labels.get(&(relation, field))?;
    for label in &mut packed.labels {
        label.integrity.clear();
        if !adds_again(label, declared, labels) {
            return None;
        }
    }
    Some(packed)
}

/// Whether what `declared` restricts is restricted at least as `label` says.
fn adds_again(label: &Label, declared: &TimedLabel, labels: &LabelDictionary) -> bool {
    let Ok(declared) = labels.resolve(declared) else {
        return false;
    };
    let mut clauses = label.confidentiality.iter();
    clauses.all(|clause| declared.confidentiality().contains(clause))
}

/// Collects what `ran` changed in the lists of the tab.
fn list_changes(
    plan: &ExecutablePlan,
    world: &World,
    ran: &Ran,
    labels: &mut LabelDictionary,
    told: Told,
) -> Option<ListChanges> {
    let is_list = |id: RelationId| {
        (plan.relations.get(&id)).is_some_and(|of| of.scope == Scope::PerSession && !of.presence())
            && !world.inputs.values().any(|(own, _)| own.relation == id)
    };
    let written = ran.declared(plan).into_iter().flat_map(|def| {
        let effects = &def.effects;
        let set = session_writes(plan, def);
        let set: Vec<_> = set.iter().map(|used| used.relation).collect();
        (effects.creates.iter().chain(&effects.removes).copied()).chain(set)
    });
    let mut lists: PlanTable<_, _> = (written.filter(|&id| is_list(id)))
        .map(|id| (id, ListChange::default()))
        .collect();
    // Where the run created rows of each list.
    let mut sites = PlanSet::new();
    let mut bytes = 0;
    for entry in ran.changes {
        let key = match &entry.change {
            RowChange::Create(key, _)
            | RowChange::Set(key, ..)
            | RowChange::MoveAfter(key, _)
            | RowChange::Remove(key) => key,
            _ => continue,
        };
        if !is_list(key.relation) {
            continue;
        }
        bytes += 36 + size(&entry.change);
        if bytes > MAX_LIST_BYTES {
            return None;
        }
        let made = match &entry.change {
            RowChange::Create(..) => Some(*ran.allocations.get(&key.id)?),
            _ => None,
        };
        sites.extend(made.map(|made| (made.site, key.relation)));
        let list = lists.entry(key.relation).or_default();
        // The number of its rows, and which ones they are, says what the run
        // read before it changed them.
        let declared = crate::cfc::membership(world, key.relation, labels).ok()?;
        let decided = decided(entry, labels)?;
        if !adds_again(&decided, &declared, labels) {
            let known = list.withheld.take().unwrap_or_default();
            list.withheld = Some(commonfabric_core_kernel::join_labels(&known, &decided));
        }
        if list.withheld.is_some() {
            continue;
        }
        list.label = confidential(&declared, labels)?;
        let say = |field, value| {
            let slot = (key.relation, field);
            Some(match returnable(plan, world, slot, value, labels) {
                Some(value) => ListValue::Stated(value),
                None => ListValue::Withheld(whole(value, labels)?),
            })
        };
        let id = *key.id.as_bytes();
        let step = match (&entry.change, made) {
            (RowChange::Create(_, row), Some(mut made)) => {
                made.place = made.place.filter(|_| told == Told::Places);
                let mut fields = vec![];
                for (&field, value) in &row.fields {
                    fields.push((field, say(field, value)?));
                }
                ListStep::Put {
                    id,
                    place: ListPlace::New(made),
                    fields,
                }
            }
            (RowChange::Set(_, field, value), _) => ListStep::Put {
                id,
                place: ListPlace::Kept,
                fields: vec![(*field, say(*field, value)?)],
            },
            (RowChange::MoveAfter(_, previous), _) => ListStep::Put {
                id,
                place: ListPlace::After(*previous.id.as_bytes()),
                fields: vec![],
            },
            _ => ListStep::Remove { id },
        };
        list.steps.push(step);
    }
    // One place in a handler can create rows of two lists. The ordinals of the
    // one list then count the rows of the other one too.
    loop {
        let spread = sites.iter().find_map(|(site, id)| {
            let cause = lists[id].withheld.clone()?;
            let other = sites
                .iter()
                .find(|(other, id)| other == site && lists[id].withheld.is_none())?;
            Some((other.1, cause))
        });
        let Some((id, cause)) = spread else { break };
        lists.entry(id).or_default().withheld = Some(cause);
    }
    for list in lists.values_mut().filter(|list| list.withheld.is_some()) {
        list.label = Label::default();
        list.steps.clear();
    }
    (!lists.is_empty()).then(|| lists.into_iter().collect())
}

/// The confidentiality of whatever decided that `entry` changes a list. The one
/// of a value stands beside the value, with that of what decided to set it.
fn decided(entry: &Staged, labels: &LabelDictionary) -> Option<Label> {
    match &entry.change {
        RowChange::Set(..) => Some(Label::default()),
        RowChange::Create(_, row) => Some(commonfabric_core_kernel::join_labels(
            &confidential(&entry.label, labels)?,
            &confidential(&row.existence, labels)?,
        )),
        _ => confidential(&entry.label, labels),
    }
}

fn confidential(label: &TimedLabel, labels: &LabelDictionary) -> Option<Label> {
    let label = views::portable(labels, label).ok()?;
    Some(Label {
        integrity: vec![],
        ..label
    })
}

/// The memory that the values of a change take.
fn size(change: &RowChange) -> usize {
    fn of(value: &Datum) -> usize {
        value.value.allocation_bytes() + value.children().map(of).sum::<usize>()
    }
    match change {
        RowChange::Create(_, row) => row.fields.values().map(of).sum(),
        RowChange::Set(_, _, value) => of(value),
        _ => 0,
    }
}

/// Values that the server's run of a called verb left in an instance. They wait
/// for its plan, which this browser can lack until it first shows the instance.
pub(super) struct Unshown {
    ordinal: u64,
    space: Vec<u8>,
    partition: u32,
    left: SessionResult,
    /// A new session of the server does not have the values, and the browser
    /// cannot send them before it has the plan.
    pub lost: bool,
}

/// The instances whose verbs an event calls.
pub(super) struct Calls {
    /// Those that this browser's run of the handler called.
    instances: Vec<[u8; 32]>,
    /// Whether the event calls no other one.
    known: bool,
}

impl Calls {
    /// Whether the event can call this instance.
    fn reach(&self, instance: &[u8]) -> bool {
        !self.known || self.instances.iter().any(|called| called == instance)
    }
}

impl BrowserCore {
    /// The plan of an instance shown on its own subscription in this space.
    fn shown_plan(&self, space: &[u8], instance: &[u8; 32]) -> Option<PlanHash> {
        self.snapshots.values().find_map(|snapshot| {
            let request = &snapshot.request;
            (request.space == space && request.instance == instance).then_some(request.plan)
        })
    }

    /// The instances that a handler calls. `run` is this browser's run of it, if
    /// it could make one. This browser cannot know the instances without a run,
    /// after one that read stored values, or if a called instance can pass the
    /// call on.
    pub(super) fn calls(&self, space: &[u8], run: Option<Run>) -> Calls {
        let mut calls = Calls {
            instances: vec![],
            known: false,
        };
        let Some(run) = run.filter(|run| run.result.is_ok()) else {
            return calls;
        };
        // This browser can lack what the run read from the space, and then the
        // run used a default.
        calls.known = !run.observations.stored;
        for entry in &run.changes {
            if let RowChange::SendMember(target, ..) = &entry.change
                && let Value::Reference(Reference::Handle(id)) = &*target.value
            {
                calls.instances.push(*id.as_bytes());
                let plan = self.shown_plan(space, id.as_bytes());
                calls.known &= plan.is_some_and(|plan| {
                    self.plans.get(&plan).is_some_and(|plan| {
                        let plan = plan.verified();
                        let mut verbs = plan.interface.verbs.values();
                        plan.interface.delegate.is_none()
                            && !verbs.any(|verb| calls_member(&plan, verb.handler))
                    })
                });
            }
        }
        calls
    }

    /// The pending events that can still change values of the tab which an event
    /// from `press` reads. Only the server runs the verbs that they call, so this
    /// browser has the new values once it has the answer. `own` is the handler of
    /// the event if it belongs to the page's instance. The browser has no value of
    /// an instance whose plan it lacks. The event then states none.
    pub(super) fn needs(
        &self,
        press: &waiting::Waiting,
        policy: &BrowserPolicy,
        own: Option<HandlerId>,
        calls: Option<&Calls>,
    ) -> Needs {
        let mut found = Needs::default();
        let space = &press.space;
        let earlier = || {
            let events = self.pending.iter();
            events.filter(|event| event.space == *space && event.ordinal < u64::from(press.number))
        };
        if !earlier().any(|event| event.calls.is_some() || !event.known) {
            return found;
        }
        let mut instances: PlanTable<&[u8], PlanHash> = PlanTable::new();
        for shown in self.snapshots.values() {
            let shown = &shown.request;
            if shown.space == *space {
                instances.insert(&shown.instance, shown.plan);
            }
        }
        // An applied sub-pattern shares its page's subscription. The tab
        // can also hold values of an instance that no page shows.
        let within = |id| {
            let page = self.snapshots.get(&id);
            page.is_some_and(|page| page.request.space == *space)
        };
        for (instance, plan) in self.trees.instances(within) {
            instances.entry(instance).or_insert(plan);
        }
        for local in self.session_local.iter().filter(|at| at.space == *space) {
            instances.entry(&local.instance).or_insert(local.plan);
        }
        // A press can outlive the subscription that sent it.
        for event in earlier() {
            instances.entry(&event.instance).or_insert(event.plan);
        }
        let mut waits = PlanSet::new();
        let mut named = PlanTable::<u64, Unanswered>::new();
        for (instance, hash) in instances {
            let (Some(plan), Ok(at)) = (self.plans.get(&hash), <[u8; 32]>::try_from(instance))
            else {
                continue;
            };
            let plan = plan.verified();
            let called = calls.is_some_and(|calls| calls.reach(instance));
            let of_page = *instance == *press.instance;
            let reads = Reads {
                verbs: called,
                own: own
                    .filter(|_| of_page)
                    .and_then(|id| plan.handlers.get(&id))
                    .map(|def| (def, session_reads(&plan, def, policy))),
            };
            if !called && reads.own.is_none() {
                continue;
            }
            let handler = |id| plan.handlers.get(id);
            let verbs = plan.interface.verbs.values();
            let verbs = verbs.filter_map(|verb| handler(&verb.handler));
            let by_verbs = reads.changed(&plan, verbs);
            for event in earlier() {
                let calls = event.calls.as_ref();
                let by_verbs = by_verbs
                    .as_ref()
                    .filter(|_| calls.is_some_and(|calls| calls.reach(instance)));
                // The browser could not run this handler of the instance itself.
                let runs =
                    called && event.instance == instance && event.changes_tab && !event.known;
                let by_handler = runs
                    .then(|| reads.changed(&plan, event.runs.iter().filter_map(handler)))
                    .flatten();
                let mut wait = runs && event.plan != hash;
                let mut open = Unanswered::default();
                for changed in by_verbs.into_iter().chain(&by_handler) {
                    for slot in &changed.fields {
                        let row = session_key(at, slot.relation, policy.partition);
                        if !self.set_since(event, press, instance, (&row, slot.field)) {
                            // This browser runs the handler of the press itself,
                            // with the values of the press's own instance.
                            wait |= of_page;
                            open.fields.insert((row, slot.field));
                        }
                    }
                    for &list in &changed.lists {
                        // The browser gives the rows of its own runs names that
                        // the server does not know, and a step belongs to the
                        // rows that the event before it left.
                        wait |= of_page || self.list_changed_since(event, press, instance, list);
                        open.lists.insert((at, list));
                    }
                }
                if wait {
                    waits.insert(event.id.clone());
                } else if !open.fields.is_empty() || !open.lists.is_empty() {
                    let named = named.entry(event.ordinal).or_default();
                    named.event.clone_from(&event.id);
                    named.fields.extend(open.fields);
                    named.lists.extend(open.lists);
                }
            }
        }
        found.named = named.into_values().collect();
        if !self.unanswered_events {
            waits.extend(found.named.drain(..).map(|named| named.event));
        }
        found.waits = waits.into_iter().collect();
        found
    }

    /// What the tab itself changed in an instance between `event`, inclusive, and
    /// `press`. Each entry has the number of the gesture and whether this browser
    /// knows the values.
    fn edits_since<'a>(
        &'a self,
        event: &'a Pending,
        press: &'a waiting::Waiting,
        instance: &'a [u8],
    ) -> impl Iterator<Item = (u64, bool, &'a [Staged])> {
        let waited = !press.earlier.is_empty();
        let local = if waited {
            &press.tab
        } else {
            &self.session_local
        };
        let local = (local.iter())
            .filter(move |at| at.space == press.space && at.instance == instance)
            .map(|at| (at.ordinal, true, &at.edits[..]));
        let later = (self.pending.iter())
            .filter(move |at| at.space == press.space && at.instance == instance)
            .map(|at| (at.ordinal, at.known, &at.edits[..]));
        local
            .chain(later)
            .filter(move |(ordinal, ..)| (event.ordinal..u64::from(press.number)).contains(ordinal))
    }

    /// Whether the tab has set a field itself after `event`, to a value that it
    /// knows.
    fn set_since(
        &self,
        event: &Pending,
        press: &waiting::Waiting,
        instance: &[u8],
        (row, field): (&RowKey, FieldId),
    ) -> bool {
        let mut edits = self.edits_since(event, press, instance);
        edits.any(|(ordinal, known, edits)| {
            known
                && ordinal > event.ordinal
                && edits.iter().any(|edit| {
                    matches!(&edit.change, RowChange::Set(key, of, _)
                        if key == row && *of == field)
                })
        })
    }

    /// Whether the tab changed a list itself in `event` or after it.
    fn list_changed_since(
        &self,
        event: &Pending,
        press: &waiting::Waiting,
        instance: &[u8],
        relation: RelationId,
    ) -> bool {
        let mut edits = self.edits_since(event, press, instance);
        edits.any(|(.., edits)| {
            edits.iter().any(|edit| {
                matches!(&edit.change, RowChange::Set(key, ..)
                    | RowChange::Create(key, _)
                    | RowChange::MoveAfter(key, _)
                    | RowChange::Remove(key) if key.relation == relation)
            })
        })
    }

    /// Takes what the server's run left in the tab for an instance whose verb a
    /// handler of a pending event called.
    pub(super) fn called_session(&mut self, index: usize, left: SessionResult) {
        self.note_given(index, &left);
        let event = &self.pending[index];
        // Outcomes arrive in the order of their events.
        self.unshown.retain_mut(|earlier| {
            let held = &mut earlier.left;
            if earlier.space == event.space && held.called == left.called && held.plan == left.plan
            {
                held.changes.forget(&left.changes);
            }
            !held.changes.is_empty()
        });
        if left.changes.is_empty() {
            return;
        }
        self.unshown.push(Unshown {
            ordinal: event.ordinal,
            space: event.space.clone(),
            partition: self.snapshots[&event.subscription].policy.partition,
            left,
            lost: false,
        });
    }

    /// Notes what the verbs that an event called changed in the instance that the
    /// result names.
    pub(super) fn note_given(&mut self, index: usize, left: &SessionResult) {
        let Some(instance) = left.called else {
            return;
        };
        let event = &self.pending[index];
        let given = self.given.entry((event.space.clone(), instance));
        given
            .or_default()
            .extend(left.changes.given.iter().cloned());
    }

    /// The fields that called verbs wrote in each instance of a space. What the tab
    /// makes of them later can still hold the same data, so each stays in the set.
    pub(super) fn given(&self, space: &[u8]) -> PlanTable<[u8; 32], PlanSet<FieldUse>> {
        let given = self.given.iter();
        given
            .filter(|((of, _), fields)| of == space && !fields.is_empty())
            .map(|((_, instance), fields)| (*instance, fields.clone()))
            .collect()
    }

    /// Makes the values of instances final whose plan is here.
    pub(super) fn adopt_unshown(&mut self, plans: &PlanMap<PlanHash, SharedPlan>) {
        for unshown in std::mem::take(&mut self.unshown) {
            let left = &unshown.left;
            let Some(plan) = plans.get(&left.plan) else {
                self.unshown.push(unshown);
                continue;
            };
            let plan = plan.verified();
            let Some(instance) = left.called else {
                continue;
            };
            // This browser made none of the rows itself.
            let own = (instance, unshown.partition);
            let edits = left.restore(&plan, own, &Default::default(), &[], &mut self.labels);
            let Ok(mut edits) = edits else { continue };
            // The browser has no run of its own whose value it could keep.
            for (slot, _) in &left.changes.kept {
                let value = Value::Reason(UnavailableReason::Refused);
                let value = Datum::new(value, self.labels.public());
                let key = session_key(instance, slot.relation, unshown.partition);
                let destination = Destination::Field(slot.relation, slot.field);
                let change = RowChange::Set(key, slot.field, value);
                edits.push(restored(&self.labels.public(), destination, change));
            }
            let overlay = SessionOverlay {
                ordinal: unshown.ordinal,
                space: unshown.space,
                instance: instance.to_vec(),
                plan: left.plan,
                lineage: plan.header.lineage,
                edits,
                returned: true,
                typed: false,
                uncertain: Default::default(),
            };
            for press in &mut self.waiting {
                press.follow(&overlay);
            }
            self.finalize(overlay);
        }
    }

    /// What this tab has changed in other instances and one of their verbs can
    /// read. The server runs the verbs that a handler calls, and the event names
    /// these fields and lists (CLIENT-53). A field or list has its value if the
    /// server may have it and the event can call the instance. A `press` that has
    /// waited has the values from the time when the person made it.
    pub(super) fn called_values(
        &mut self,
        space: &[u8],
        policy: &BrowserPolicy,
        calls: &Calls,
        press: Option<&waiting::Waiting>,
    ) -> Result<TabValues, Refusal> {
        let waited = press.filter(|press| !press.earlier.is_empty());
        let sends = |instance: &[u8; 32]| calls.reach(instance);
        // An instance can have a new version of its pattern since the tab got a value.
        let latest = |instance: &[u8; 32], hash: PlanHash| {
            self.shown_plan(space, instance)
                .filter(|latest| *latest != hash)
        };
        let mut edits = vec![];
        // The changes of the lists of each instance, and its plan.
        let mut rows = PlanTable::<[u8; 32], (PlanHash, Vec<(u64, Staged)>)>::new();
        let mut collect =
            |ordinal, of: &[u8], instance: &[u8], plan, entries: &[Staged], returned| {
                if of != space {
                    return;
                }
                let Ok(instance) = <[u8; 32]>::try_from(instance) else {
                    return;
                };
                let latest = latest(&instance, plan);
                let next = latest.and_then(|latest| Some((latest, self.plans.get(&latest)?)));
                for entry in entries {
                    if let Some((_, next)) = &next
                        && !fits(next.verified().executable(), entry)
                    {
                        continue;
                    }
                    let plan = next.as_ref().map_or(plan, |(latest, _)| *latest);
                    let (RowChange::Set(row, ..)
                    | RowChange::Create(row, _)
                    | RowChange::MoveAfter(row, _)
                    | RowChange::Remove(row)) = &entry.change
                    else {
                        continue;
                    };
                    if *row != session_key(instance, row.relation, policy.partition) {
                        let (latest, rows) = rows.entry(instance).or_insert((plan, vec![]));
                        *latest = plan;
                        rows.push((ordinal, entry.clone()));
                    } else if let RowChange::Set(_, field, value) = &entry.change {
                        let slot = (row.clone(), *field);
                        edits.push((ordinal, instance, plan, slot, value.clone(), returned));
                    }
                }
            };
        for state in waited.map_or(&self.session_local, |press| &press.tab) {
            let (space, instance) = (&state.space, &state.instance);
            collect(
                state.ordinal,
                space,
                instance,
                state.plan,
                &state.edits,
                state.returned,
            );
        }
        let before = waited.map_or(u64::MAX, |press| u64::from(press.number));
        for event in self.pending.iter().filter(|event| event.ordinal < before) {
            let (space, instance) = (&event.space, &event.instance);
            collect(
                event.ordinal,
                space,
                instance,
                event.plan,
                &event.edits,
                false,
            );
        }
        // Names a field without its value.
        let lacking = Datum::new(
            Value::Reason(UnavailableReason::Refused),
            self.labels.public(),
        );
        let mut values = TabValues::default();
        // An earlier event can still be pending after the person types
        // again. Keep writes of the same run in their original order.
        edits.sort_by_key(|edit| edit.0);
        for (_, instance, hash, slot, mut value, returned) in edits {
            let Some(plan) = self.plans.get(&hash).cloned() else {
                continue;
            };
            let plan = plan.verified();
            let (relation, field) = (slot.0.relation, slot.1);
            if !verbs_read(&plan, &FieldUse { relation, field }) {
                continue;
            }
            if sends(&instance)
                && !value.has_failure()
                && (returned || self.redeclared(space, instance, hash, &slot, &value)?)
            {
                let ty = &plan.relations[&relation].fields[&field].ty;
                field_payload(&plan, ty, &mut value, &mut self.labels)?;
            } else {
                value = lacking.clone();
            }
            values.fields.insert(slot, value);
        }
        for (instance, (hash, mut changes)) in rows {
            let Some(plan) = self.plans.get(&hash).cloned() else {
                continue;
            };
            changes.sort_by_key(|(ordinal, _)| *ordinal);
            let changes: Vec<_> = changes.into_iter().map(|(_, entry)| entry).collect();
            let lists = tab_lists::of_called(&plan.verified(), &changes, &mut self.labels)?;
            let lists = lists
                .into_iter()
                .map(|(id, rows)| (id, rows.filter(|_| sends(&instance))));
            let lists: PlanTable<_, _> = lists.collect();
            if !lists.is_empty() {
                values.called.insert(instance, lists);
            }
        }
        for unshown in &self.unshown {
            let left = &unshown.left;
            if unshown.lost
                && unshown.space == space
                && let Some(instance) = left.called
            {
                let fields = left.changes.fields.iter().flatten().map(|(slot, _)| slot);
                for slot in fields.chain(left.changes.kept.iter().map(|(slot, _)| slot)) {
                    let key = session_key(instance, slot.relation, unshown.partition);
                    values.fields.insert((key, slot.field), lacking.clone());
                }
            }
            // The server holds no list at all.
            if unshown.space == space
                && let Some(instance) = left.called
            {
                for (id, _) in left.changes.lists.iter().flatten() {
                    let lists = values.called.entry(instance).or_default();
                    lists.insert(*id, None);
                }
            }
        }
        Ok(values)
    }

    /// Whether a read of a field on the server adds the confidentiality of
    /// `value` again. A value with none needs no page that declares the field.
    fn redeclared(
        &mut self,
        space: &[u8],
        instance: [u8; 32],
        plan: PlanHash,
        (row, field): &(RowKey, FieldId),
        value: &Datum,
    ) -> Result<bool, Refusal> {
        let needed = views::joined(value, &self.labels)?.confidentiality;
        if needed.is_empty() {
            return Ok(true);
        }
        let shown = |id: u32| {
            let shown = self.snapshots.get(&id);
            shown.is_some_and(|shown| shown.request.space == space)
        };
        let page = self.snapshots.iter().find(|(_, shown)| {
            let request = &shown.request;
            request.space == space && request.instance == instance && request.plan == plan
        });
        let at = (row.relation, *field);
        let declared = match (self.trees.drawn(plan, &instance, shown), page) {
            (Some(world), _) => world.field_labels.get(&at).cloned(),
            (None, Some((&id, _))) => self.page_world(id)?.field_labels.get(&at).cloned(),
            _ => None,
        };
        let Some(declared) = declared else {
            return Ok(false);
        };
        let declared = self.labels.resolve(&declared);
        Ok(declared.is_ok_and(|declared| {
            let mut clauses = needed.iter();
            clauses.all(|clause| declared.confidentiality().contains(clause))
        }))
    }
}

/// A change that the server's run made, as if a handler had staged it here.
pub(super) fn restored(label: &TimedLabel, destination: Destination, change: RowChange) -> Staged {
    Staged {
        bound_verbs: Default::default(),
        text: None,
        label: label.clone(),
        destination,
        site: InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        },
        change,
    }
}

/// Whether a verb of the plan can read a field. A browser can lack the inputs of
/// an instance, so a parameter could stand for any relation.
pub(super) fn verbs_read(plan: &ExecutablePlan, field: &FieldUse) -> bool {
    plan.interface.verbs.values().any(|verb| {
        let reads = &plan.handlers[&verb.handler].effects.reads;
        let mut columns = reads.through_parameters.values();
        reads.fields.contains(field) || columns.any(|fields| fields.contains(&field.field))
    })
}

/// The earlier events whose answers can change what a press reads (CLIENT-53).
#[derive(Default)]
pub(super) struct Needs {
    /// The press can enter only after these have their answers.
    pub waits: Vec<Vec<u8>>,
    /// The press can go out and name these, in their order.
    pub named: Vec<Unanswered>,
}

/// What an event reads of the tab in one instance.
struct Reads<'a> {
    /// Whether it can call the verbs of the instance.
    verbs: bool,
    /// Its own handler, if that belongs to the instance.
    own: Option<(&'a HandlerDef, PlanKeys<FieldUse>)>,
}

/// Fields and lists of one instance that some handlers can change.
struct Changed {
    fields: PlanSet<FieldUse>,
    lists: PlanSet<RelationId>,
}

impl Reads<'_> {
    /// What the `writers` can change of what the event reads.
    fn changed<'a>(
        &self,
        plan: &ExecutablePlan,
        writers: impl Iterator<Item = &'a HandlerDef>,
    ) -> Option<Changed> {
        let own = self.own.as_ref();
        let field = |slot: &FieldUse| {
            self.verbs && verbs_read(plan, slot)
                || own.is_some_and(|(_, fields)| fields.contains(slot))
        };
        let verbs = plan.interface.verbs.values().filter(|_| self.verbs);
        let readers: Vec<_> = verbs
            .filter_map(|verb| plan.handlers.get(&verb.handler))
            .chain(own.map(|(def, _)| *def))
            .collect();
        let list = |id: &RelationId| {
            let def = &plan.relations[id];
            def.scope == Scope::PerSession
                && !def.presence()
                && readers.iter().any(|reader| {
                    let reads = &reader.effects.reads;
                    reads.relations.contains(id) || reads.fields.iter().any(|f| f.relation == *id)
                })
        };
        // Handlers create the rows of a list. A tab has the row of its own
        // fields from the start.
        let made: PlanSet<RelationId> = (plan.handlers.values())
            .flat_map(|def| def.effects.creates.iter().chain(&def.effects.removes))
            .copied()
            .collect();
        let mut changed = Changed {
            fields: PlanSet::new(),
            lists: PlanSet::new(),
        };
        for def in writers {
            for slot in session_writes(plan, def) {
                if !made.contains(&slot.relation) {
                    if field(&slot) {
                        changed.fields.insert(slot);
                    }
                } else if field(&slot) || list(&slot.relation) {
                    changed.lists.insert(slot.relation);
                }
            }
            let effects = &def.effects;
            let rows = effects.creates.iter().chain(&effects.removes);
            changed.lists.extend(rows.filter(|id| list(id)));
        }
        let any = !changed.fields.is_empty() || !changed.lists.is_empty();
        any.then_some(changed)
    }
}

/// Whether the handler can call the verb of an instance that a reference names.
pub(super) fn calls_member(plan: &ExecutablePlan, handler: HandlerId) -> bool {
    let mut targets = plan.handlers[&handler].effects.sends.iter();
    targets.any(|target| matches!(target, EventTarget::Member { .. }))
}

impl TabChanges {
    /// Says that every value here also has these clauses.
    pub fn add_confidentiality(&mut self, clauses: &[Vec<commonfabric_core_kernel::Atom>]) {
        let add = |label: &mut Label| {
            for clause in clauses {
                if !label.confidentiality.contains(clause) {
                    label.confidentiality.push(clause.clone());
                }
            }
        };
        let fields = self.fields.iter_mut().flatten();
        fields.for_each(|(_, field)| field.labels.iter_mut().for_each(add));
        self.kept.iter_mut().for_each(|(_, label)| add(label));
        for (_, list) in self.lists.iter_mut().flatten() {
            add(&mut list.label);
            list.withheld.iter_mut().for_each(add);
            for step in &mut list.steps {
                let ListStep::Put { fields, .. } = step else {
                    continue;
                };
                for (_, value) in fields {
                    match value {
                        ListValue::Stated(field) => field.labels.iter_mut().for_each(add),
                        ListValue::Withheld(label) => add(label),
                    }
                }
            }
        }
    }

    /// Whether the tab stays as it was.
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
            && self.fields.iter().all(Vec::is_empty)
            && (self.lists.iter().flatten())
                .all(|(_, list)| list.steps.is_empty() && list.withheld.is_none())
    }

    /// Removes the fields that `later` sets too. The steps of a list all count.
    fn forget(&mut self, later: &Self) {
        let sets = |slot: &FieldUse| {
            let known = later.fields.iter().flatten().map(|(of, _)| of);
            known
                .chain(later.kept.iter().map(|(of, _)| of))
                .any(|of| of == slot)
        };
        if let Some(fields) = &mut self.fields {
            fields.retain(|(slot, _)| !sets(slot));
        }
        self.kept.retain(|(slot, _)| !sets(slot));
    }

    /// Adds the part that `other` has.
    pub(super) fn join(&mut self, other: Self) -> Result<(), Refusal> {
        if self.fields.is_some() && other.fields.is_some()
            || self.lists.is_some() && other.lists.is_some()
            || !self.kept.is_empty() && !other.kept.is_empty()
        {
            return Err(Refusal::InvalidInput);
        }
        self.fields = self.fields.take().or(other.fields);
        self.lists = self.lists.take().or(other.lists);
        self.kept.extend(other.kept);
        self.given.extend(other.given);
        Ok(())
    }

    /// The label of every value and every list, also of one that is withheld.
    pub(super) fn labels(&self) -> impl Iterator<Item = &Label> {
        let fields = self
            .fields
            .iter()
            .flatten()
            .flat_map(|(_, value)| &value.labels)
            .chain(self.kept.iter().map(|(_, label)| label));
        let lists = || self.lists.iter().flatten().map(|(_, list)| list);
        let steps = lists().flat_map(|list| &list.steps);
        let rows = steps.flat_map(|step| match step {
            ListStep::Put { fields, .. } => fields.as_slice(),
            ListStep::Remove { .. } => &[],
        });
        let rows = rows.flat_map(|(_, value)| match value {
            ListValue::Stated(value) => value.labels.as_slice(),
            ListValue::Withheld(label) => std::slice::from_ref(label),
        });
        let of_lists = lists().flat_map(|list| list.withheld.iter().chain([&list.label]));
        fields.chain(rows).chain(of_lists)
    }
}

impl SessionResult {
    /// The rows that this browser's own run created too, by the identifiers that
    /// the server gave them. The place says that both are the same row. Without
    /// one, as in a loop, the values have to be equal. If one of them is
    /// withheld, both runs also have to agree on the number of rows. `edits` is
    /// what the own run did.
    fn own_rows(
        &self,
        plan: &ExecutablePlan,
        allocations: &PlanTable<Id, Creation>,
        edits: &[Staged],
        labels: &mut LabelDictionary,
    ) -> Vec<(Id, Id)> {
        let agree = |relation, site, list: &ListChange| {
            let new = |step: &&ListStep| matches!(step, ListStep::Put { place: ListPlace::New(made), .. } if made.site == site);
            let own = |edit: &&Staged| {
                matches!(&edit.change, RowChange::Create(key, _) if key.relation == relation
                    && allocations.get(&key.id).is_some_and(|made| made.site == site))
            };
            list.steps.iter().filter(new).count() == edits.iter().filter(own).count()
        };
        let mut found = Vec::new();
        for (relation, list) in self.changes.lists.iter().flatten() {
            for step in &list.steps {
                let ListStep::Put {
                    id,
                    place: ListPlace::New(made),
                    fields,
                } = step
                else {
                    continue;
                };
                let mut same = |own: &Row| {
                    own.fields.len() == fields.len()
                        && fields.iter().all(|(field, value)| {
                            let ListValue::Stated(value) = value else {
                                return agree(*relation, made.site, list);
                            };
                            let ty = plan
                                .relations
                                .get(relation)
                                .and_then(|r| r.fields.get(field));
                            let value = ty.and_then(|ty| value.restore(plan, &ty.ty, labels).ok());
                            value.is_some_and(|value| {
                                (own.fields.get(field))
                                    .is_some_and(|own| matching::same(own, &value))
                            })
                        })
                };
                let own = edits.iter().find_map(|edit| match &edit.change {
                    RowChange::Create(key, row)
                        if key.relation == *relation
                            && (allocations.get(&key.id)).is_some_and(|own| {
                                own.site == made.site
                                    && match made.place {
                                        Some(_) => own.place == made.place,
                                        None => own.ordinal == made.ordinal && same(row),
                                    }
                            }) =>
                    {
                        Some(key.id)
                    }
                    _ => None,
                });
                if let Some(own) = own {
                    found.push((image::parse_id(id), own));
                }
            }
        }
        // Nothing tells two rows of one place apart.
        let counted = found.clone();
        found.retain(|(_, own)| counted.iter().filter(|(_, other)| other == own).count() == 1);
        found
    }

    /// Restores the writes under the keys that this browser uses for them. Its
    /// own run made `edits` and created the rows in `allocations`.
    pub(super) fn restore(
        &self,
        plan: &ExecutablePlan,
        (owner, partition): ([u8; 32], u32),
        allocations: &PlanTable<Id, Creation>,
        edits: &[Staged],
        labels: &mut LabelDictionary,
    ) -> Result<Vec<Staged>, Refusal> {
        let own = self.own_rows(plan, allocations, edits, labels);
        // What the own run left in a field of a row.
        let left = |row: &RowKey, field: FieldId| {
            edits.iter().rev().find_map(|edit| match &edit.change {
                RowChange::Set(key, of, value) if key == row && *of == field => Some(value.clone()),
                RowChange::Create(key, made) if key == row => made.fields.get(&field).cloned(),
                _ => None,
            })
        };
        let session = |id: &RelationId| {
            (plan.relations.get(id))
                .filter(|def| def.scope == Scope::PerSession && !def.presence())
                .ok_or(Refusal::InvalidInput)
        };
        let public = labels.public();
        let mut classes = PlanTable::new();
        for (relation, list) in self.changes.lists.iter().flatten() {
            let label = labels.intern(list.label.clone());
            classes.insert(*relation, label.map_err(|_| Refusal::Refused)?);
        }
        let mut read = |relation: RelationId, field: FieldId, value: &views::Field| {
            let field = (session(&relation)?.fields.get(&field)).ok_or(Refusal::InvalidInput)?;
            let mut value = value.restore(plan, &field.ty, labels)?;
            for &(id, own) in &own {
                rewrite_reference(&mut value, id, own);
            }
            Ok::<_, Refusal>(value)
        };
        let mut changes = Vec::new();
        for (slot, value) in self.changes.fields.iter().flatten() {
            let value = read(slot.relation, slot.field, value)?;
            let key = session_key(owner, slot.relation, partition);
            changes.push(restored(
                &public,
                Destination::Field(slot.relation, slot.field),
                RowChange::Set(key, slot.field, value),
            ));
        }
        for (relation, list) in self.changes.lists.iter().flatten() {
            let relation = *relation;
            session(&relation)?;
            let label = &classes[&relation];
            let row = |id: &[u8; 32]| {
                let id = image::parse_id(id);
                let known = own.iter().find(|(of_server, _)| *of_server == id);
                RowKey {
                    relation,
                    id: known.map_or(id, |(_, own)| *own),
                }
            };
            let of_list = Destination::Membership(relation);
            let new = |id: &[u8; 32]| {
                list.steps.iter().any(|step| {
                    matches!(step, ListStep::Put { id: of, place: ListPlace::New(_), .. } if of == id)
                })
            };
            for step in &list.steps {
                let (id, place, fields) = match step {
                    ListStep::Put { id, place, fields } => (id, place, fields),
                    ListStep::Remove { id } => {
                        changes.push(restored(label, of_list.clone(), RowChange::Remove(row(id))));
                        continue;
                    }
                };
                let key = row(id);
                let mut values = PlanTable::new();
                for (field, value) in fields {
                    let value = match (value, left(&key, *field)) {
                        (ListValue::Stated(value), _) => read(relation, *field, value)?,
                        (ListValue::Withheld(_), Some(own)) => own,
                        (ListValue::Withheld(_), None) if new(id) => {
                            Datum::new(Value::Reason(UnavailableReason::Error), public.clone())
                        }
                        // The page keeps what the row already has.
                        (ListValue::Withheld(_), None) => continue,
                    };
                    values.insert(*field, value);
                }
                if let ListPlace::New(_) = place {
                    let made = Row {
                        existence: label.clone(),
                        fields: values,
                    };
                    changes.push(restored(
                        label,
                        of_list.clone(),
                        RowChange::Create(key, made),
                    ));
                    continue;
                }
                if let ListPlace::After(previous) = place {
                    let moved = RowChange::MoveAfter(key.clone(), row(previous));
                    changes.push(restored(label, of_list.clone(), moved));
                }
                for (field, value) in values {
                    changes.push(restored(
                        &public,
                        Destination::Field(relation, field),
                        RowChange::Set(key.clone(), field, value),
                    ));
                }
            }
        }
        Ok(changes)
    }

    /// Whether the server's run decides what `edit` writes.
    pub(super) fn replaces(
        &self,
        plan: &ExecutablePlan,
        edit: &Staged,
        owner: [u8; 32],
        partition: u32,
    ) -> bool {
        let key = match &edit.change {
            RowChange::Set(key, ..)
            | RowChange::Create(key, _)
            | RowChange::MoveAfter(key, _)
            | RowChange::Remove(key) => key,
            _ => return false,
        };
        let relation = &plan.relations[&key.relation];
        if relation.scope != Scope::PerSession || relation.presence() {
            return false;
        }
        if *key == session_key(owner, key.relation, partition) {
            let kept = |of: FieldId| {
                (self.changes.kept.iter())
                    .any(|(slot, _)| slot.relation == key.relation && slot.field == of)
            };
            return self.changes.fields.is_some()
                && !matches!(&edit.change, RowChange::Set(_, field, _) if kept(*field));
        }
        let mut lists = self.changes.lists.iter().flatten();
        lists.any(|(id, list)| *id == key.relation && list.withheld.is_none())
    }
}
