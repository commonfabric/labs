//! Admission of immutable delivery batches at the server release boundary.
use super::*;
use crate::{RowKey, VerifiedPlan, cfc};
use commonfabric_core_kernel::Label;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The authenticated session and current verified plan for one delivery.
pub struct Release<'a> {
    pub plan: &'a VerifiedPlan<'a>,
    pub session: &'a BrowserSession,
    pub policy: &'a BrowserPolicy,
}

/// Decides which stored rows a browser may hold, for the places that choose rows
/// for prediction.
///
/// Most rows of a list have the same label classes, so it keeps each answer.
#[cfg(not(target_arch = "wasm32"))]
pub struct Admission<'a> {
    plan: &'a ExecutablePlan,
    /// The labels that the plan declares. It has no rows.
    declared: World,
    labels: LabelDictionary,
    clearances: [Clearance; 2],
    time: u64,
    class: Box<dyn Fn(u32) -> Option<Label> + 'a>,
    answers: BTreeMap<(RelationId, Option<FieldId>, Option<u32>), bool>,
}

/// A baseline and its support rows checked together before serialization.
pub struct CheckedFirst<'a> {
    message: &'a First,
    support: &'a [ConfirmedRow],
    labels: &'a [(u32, Label)],
    changes: Option<BrowserBatch>,
    views: views::Image,
}

type FirstParts<'a> = (
    &'a First,
    &'a [ConfirmedRow],
    &'a [(u32, Label)],
    Option<&'a BrowserBatch>,
);

impl CheckedFirst<'_> {
    pub fn views(&self) -> &views::Image {
        &self.views
    }
    pub fn parts(&self) -> FirstParts<'_> {
        (
            self.message,
            self.support,
            self.labels,
            self.changes.as_ref(),
        )
    }
}

/// Delivery history for one authenticated recipient. Only checked deliveries
/// advance the history. The sender retains the successor after successful send.
#[derive(Clone)]
pub struct Recipient {
    session: BrowserSession,
    subscriptions: BTreeMap<u32, Arc<Admitted>>,
    labels: BTreeMap<u32, Label>,
    events: BTreeMap<Vec<u8>, u32>,
    retired: BTreeMap<Vec<u8>, BTreeSet<[u8; 32]>>,
}

#[derive(Clone)]
struct Admitted {
    views: Arc<views::Image>,
    request: BrowserSubscription,
    policy: BrowserPolicy,
    rows: BTreeMap<[u8; 32], ConfirmedRow>,
    support: BTreeSet<[u8; 32]>,
}

impl Recipient {
    pub fn new(session: BrowserSession) -> Self {
        Self {
            session,
            subscriptions: Default::default(),
            labels: Default::default(),
            events: Default::default(),
            retired: Default::default(),
        }
    }

    fn extend_labels(&mut self, labels: &[(u32, Label)]) -> Result<(), Refusal> {
        let mut seen = BTreeSet::new();
        for (id, label) in labels {
            if *id == 0 || !seen.insert(*id) || self.labels.get(id).is_some_and(|old| old != label)
            {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            self.labels.insert(*id, label.clone());
        }
        Ok(())
    }

    /// Records the exact visible and support images sent to this session.
    pub fn admit(&mut self, first: &CheckedFirst) -> Result<(), Refusal> {
        let (message, support, labels, _) = first.parts();
        if message.session != self.session {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let mut next = self.clone();
        next.extend_labels(labels)?;
        next.subscriptions.insert(
            message.subscription.id,
            Arc::new(Admitted {
                views: Arc::new(first.views.clone()),
                request: message.subscription.clone(),
                policy: message.policy.clone(),
                rows: message
                    .rows
                    .iter()
                    .chain(support)
                    .map(|r| (r.row.id, r.clone()))
                    .collect(),
                support: support.iter().map(|r| r.row.id).collect(),
            }),
        );
        *self = next;
        Ok(())
    }

    /// Returns the subscription responsible for settling an authenticated event.
    pub fn pending_subscription(&self, id: &[u8]) -> Option<u32> {
        self.events.get(id).copied()
    }

    /// Policy evidence for the last successfully admitted image.
    pub fn policy(&self, id: u32) -> Option<&BrowserPolicy> {
        Some(&self.subscriptions.get(&id)?.policy)
    }

    /// The position of the last successfully admitted image.
    pub fn policy_position(&self, id: u32) -> Option<MemoPosition> {
        Some(self.policy(id)?.position)
    }

    /// Share identical checked images, including labels, support and order.
    /// Each recipient keeps its own authority and detaches on its next edit.
    pub fn share_views(&mut self, id: u32, prior: &mut std::sync::Weak<views::Image>) {
        if let Some(entry) = self.subscriptions.get_mut(&id) {
            let views = &mut Arc::make_mut(entry).views;
            if let Some(shared) = prior.upgrade().filter(|v| v.as_ref() == views.as_ref()) {
                *views = shared;
            } else {
                *prior = Arc::downgrade(views);
            }
        }
    }

    pub fn views(&self, id: u32) -> Option<&views::Image> {
        Some(&self.subscriptions.get(&id)?.views)
    }

    /// Checked child windows delivered with this subscription's current image.
    pub fn mounts(&self, id: u32) -> &[views::Mount] {
        self.subscriptions
            .get(&id)
            .and_then(|state| state.policy.mounts.as_deref())
            .unwrap_or_default()
    }

    pub fn support(&self, id: u32) -> impl Iterator<Item = &ConfirmedRow> {
        self.subscriptions
            .get(&id)
            .into_iter()
            .flat_map(|s| s.support.iter().map(|key| &s.rows[key]))
    }

    /// Returns the last checked rows, including projected editor inputs.
    pub fn confirmed_rows(&self, subscription: u32) -> impl Iterator<Item = &ConfirmedRow> {
        self.subscriptions
            .get(&subscription)
            .into_iter()
            .flat_map(|s| s.rows.values())
    }

    /// Returns a row from the last checked image for this subscription.
    pub fn confirmed(&self, subscription: u32, id: &[u8; 32]) -> Option<&ConfirmedRow> {
        self.subscriptions.get(&subscription)?.rows.get(id)
    }

    /// Binds an authenticated incoming event to its originating subscription.
    pub fn pending(&mut self, subscription: u32, id: Vec<u8>) -> Result<(), Refusal> {
        if !self.subscriptions.contains_key(&subscription)
            || self.events.get(&id).is_some_and(|old| *old != subscription)
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        self.events.insert(id, subscription);
        Ok(())
    }

    /// Records a confirmed allocation outside the delivered image. The
    /// sequencer may retire it in the same batch or retain it server-side.
    pub fn retired(&mut self, event: &[u8], row: [u8; 32]) -> Result<(), Refusal> {
        if !self.events.contains_key(event) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        self.retired.entry(event.to_vec()).or_default().insert(row);
        Ok(())
    }

    pub fn unsubscribe(&mut self, id: u32) {
        self.subscriptions.remove(&id);
        self.events.retain(|_, sub| *sub != id);
        self.retired
            .retain(|event, _| self.events.contains_key(event));
    }
}

/// An atomic release and the recipient image it establishes.
pub struct CheckedFrame<'a> {
    message: &'a Frame,
    labels: &'a [(u32, Label)],
    next: Recipient,
    views: views::Frames,
}

impl<'a> CheckedFrame<'a> {
    pub fn parts(&self) -> (&Frame, &[(u32, Label)]) {
        (self.message, self.labels)
    }

    pub fn views(&self) -> &views::Frames {
        &self.views
    }

    pub fn into_recipient(self) -> Recipient {
        self.next
    }

    pub fn check(
        message: &'a Frame,
        labels: &'a [(u32, Label)],
        recipient: &Recipient,
        releases: &BTreeMap<u32, Release<'_>>,
    ) -> Result<Self, Refusal> {
        Self::check_views(message, labels, recipient, releases, Default::default())
    }

    pub fn check_views(
        message: &'a Frame,
        labels: &'a [(u32, Label)],
        recipient: &Recipient,
        releases: &BTreeMap<u32, Release<'_>>,
        views: views::Frames,
    ) -> Result<Self, Refusal> {
        let mut next = recipient.clone();
        next.extend_labels(labels)?;
        let mut named = BTreeSet::new();
        let mut touched = BTreeSet::new();
        for delta in &message.deltas {
            let sub = delta.subscription;
            let state = next.subscriptions.get_mut(&sub).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            let release = releases.get(&sub).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if !named.insert(sub) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            let Some(policy) = &delta.policy else {
                // The recipient keeps its rows, and the policy that they were
                // checked with. Only values of the session can come this way.
                if delta.window.is_some()
                    || delta.request_id.is_some()
                    || !delta.edits.is_empty()
                    || release.session != &next.session
                    || release.policy != &state.policy
                {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
                for result in &delta.session {
                    if !release.may_hold(result)? {
                        return Err(cfc::Cause::Clearance.refused());
                    }
                }
                continue;
            };
            touched.insert(sub);
            let state = Arc::make_mut(state);
            if policy != release.policy {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            if let Some(window) = &delta.window {
                if delta.request_id.is_none() {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
                state.request.window = window.clone();
            }
            for result in &delta.session {
                if !release.may_hold(result)? {
                    return Err(cfc::Cause::Clearance.refused());
                }
            }
            if let Some(edits) = views.get(&sub) {
                views::apply(Arc::make_mut(&mut state.views), edits)?;
            }
            let mut edited = BTreeSet::new();
            for edit in &delta.edits {
                let id = match edit {
                    RowEdit::Put(row) | RowEdit::PutSupport(row) => {
                        let id = row.row.id;
                        if state
                            .rows
                            .get(&id)
                            .is_some_and(|old| old.relation != row.relation)
                        {
                            return Err({
                                eprintln!("REF {}:{}", file!(), line!());
                                Refusal::Refused
                            });
                        }
                        if matches!(edit, RowEdit::PutSupport(_)) {
                            state.support.insert(id);
                        } else {
                            state.support.remove(&id);
                        }
                        state.rows.insert(id, *row.clone());
                        id
                    }
                    RowEdit::Remove { relation, id } => {
                        if state
                            .rows
                            .remove(id)
                            .is_none_or(|old| old.relation != *relation)
                        {
                            return Err({
                                eprintln!("REF {}:{}", file!(), line!());
                                Refusal::Refused
                            });
                        }
                        state.support.remove(id);
                        *id
                    }
                };
                if !edited.insert(id) {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
            }
        }
        if views.keys().any(|sub| !touched.contains(sub)) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let mut settled = BTreeSet::new();
        for settlement in &message.settlements {
            let sub = *next.events.get(&settlement.id).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if !settled.insert(&settlement.id) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            if settlement.outcome != Outcome::Busy {
                next.events.remove(&settlement.id);
            }
            let mut retired = next.retired.remove(&settlement.id).unwrap_or_default();
            let mut ids = BTreeSet::new();
            let mut sites = BTreeSet::new();
            for allocation in &settlement.allocations {
                if settlement.outcome != Outcome::Committed
                    || !ids.insert(allocation.confirmed)
                    || !sites.insert((allocation.site, allocation.ordinal))
                {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
                if !retired.remove(&allocation.confirmed) {
                    if !next.subscriptions[&sub]
                        .rows
                        .contains_key(&allocation.confirmed)
                    {
                        return Err({
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::Refused
                        });
                    }
                    touched.insert(sub);
                }
            }
        }
        let mut used = BTreeSet::new();
        let table = next
            .labels
            .iter()
            .map(|(id, l)| (*id, l.clone()))
            .collect::<Vec<_>>();
        for sub in touched {
            let state = Arc::make_mut(next.subscriptions.get_mut(&sub).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?);
            let release = releases.get(&sub).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if release.session != &next.session
                || state.request.plan != release.plan.hash()
                || !release.policy.succeeds(&state.policy)
            {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            release.rows(
                &state.request,
                state.rows.values(),
                &state.support,
                &state.views,
                &table,
                &mut used,
            )?;
            state.policy = release.policy.clone();
        }
        check_table(labels, &used)?;
        Ok(Self {
            message,
            labels,
            next,
            views,
        })
    }
}

fn check_table(labels: &[(u32, Label)], used: &BTreeSet<u32>) -> Result<(), Refusal> {
    if labels.iter().any(|(id, _)| !used.contains(id)) {
        return Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        });
    }
    Ok(())
}

/// Header evidence without a portable representation cannot be discarded.
fn portable_header(row: &commonfabric_core_store::image::Row) -> bool {
    row.labels.declared == 0
        && row.labels.integrity == 0
        && row.labels.link == 0
        && row.reference_labels.is_empty()
}

/// Checks the stored label of a row's existence together with the bound that the
/// plan declares for its relation.
fn check_existence(
    world: &World,
    key: &RowKey,
    stored: &TimedLabel,
    clearances: [&Clearance; 2],
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let base = cfc::row_membership(world, key, labels)?;
    let existence = labels.join_ids(&base, stored).map_err(|_| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::Refused
    })?;
    for clearance in clearances {
        if !labels.can_access_id(clearance, &existence).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })? {
            return Err(cfc::Cause::Clearance.refused());
        }
    }
    Ok(())
}

/// Checks a stored field together with the readers and the integrity that the plan
/// declares for it. `None` is the absence of the field. That has readers and no
/// value that needs evidence, so a page accepts it too. A handler that reads such a
/// field without the evidence is refused, here as on the server.
fn check_field(
    world: &World,
    plan: &ExecutablePlan,
    (relation, field): (RelationId, FieldId),
    stored: Option<&Datum>,
    clearances: [&Clearance; 2],
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let column = (relation, field);
    let value = if stored.is_some() {
        let ty = &plan.relations[&relation].fields[&field].ty;
        cfc::project_field(world, column, ty, stored, labels)?
    } else {
        let declared = world.field_labels.get(&column).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        Datum::new(Value::Undefined, declared.clone())
    };
    for clearance in clearances {
        if !cfc::readable(&value, clearance, labels).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })? {
            return Err(cfc::Cause::Clearance.refused());
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
impl Admission<'_> {
    /// Whether the viewer and the display may have everything in the row. That
    /// includes the absence of each field that the row lacks, because a browser
    /// can tell a row that it gets from one that it does not get.
    pub fn admits(&mut self, entry: &ConfirmedRow) -> bool {
        let ConfirmedRow { relation, row } = entry;
        let Some(definition) = self.plan.relations.get(relation) else {
            return false;
        };
        let class = |id| {
            let present = row.fields.contains_key(&id).then_some(row.labels.derived);
            row.field_labels.get(&id).copied().or(present)
        };
        portable_header(row)
            && !entry.expired(self.time)
            && self.answer(*relation, None, Some(row.labels.existence))
            && definition
                .fields
                .keys()
                .all(|&id| self.answer(*relation, Some(id), class(id.0)))
    }

    fn answer(&mut self, relation: RelationId, field: Option<FieldId>, class: Option<u32>) -> bool {
        let question = (relation, field, class);
        if let Some(&answer) = self.answers.get(&question) {
            return answer;
        }
        // The page does not fail here, so its diagnosis does not name this check.
        let (answer, _) = cfc::diagnose(|| self.check(question).is_ok());
        self.answers.insert(question, answer);
        answer
    }

    fn check(
        &mut self,
        (relation, field, class): (RelationId, Option<FieldId>, Option<u32>),
    ) -> Result<(), Refusal> {
        let label = match class {
            None => None,
            Some(0) => Some(self.labels.public()),
            Some(id) => {
                let label = (self.class)(id).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?;
                Some(self.labels.intern(label).map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?)
            }
        };
        let clearances = [&self.clearances[0], &self.clearances[1]];
        let Some(field) = field else {
            let stored = label.ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            let id = Id::from_bytes([0; 32]);
            let key = RowKey { relation, id };
            return check_existence(&self.declared, &key, &stored, clearances, &mut self.labels);
        };
        // Each part of a stored value has the label of its field.
        let stored = label.map(|label| Datum::new(Value::Undefined, label));
        let column = (relation, field);
        check_field(
            &self.declared,
            self.plan,
            column,
            stored.as_ref(),
            clearances,
            &mut self.labels,
        )
    }
}

impl Release<'_> {
    /// Prepares the choice of rows for prediction. `clearances` are those of the
    /// viewer and of the display. `class` gives the label of a stored class, and
    /// nothing for one that cannot leave the store.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn admission<'a>(
        &'a self,
        clearances: [&Clearance; 2],
        class: impl Fn(u32) -> Option<Label> + 'a,
    ) -> Result<Admission<'a>, Refusal> {
        let plan = self.plan.executable();
        let mut labels = LabelDictionary::new();
        labels
            .advance_positions(self.policy.position)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        let mut classes = PlanTable::new();
        for &id in self.policy.bindings.values().filter(|&&id| id != 0) {
            let label = class(id).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            let label = labels.intern(label).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            classes.insert(id, label);
        }
        let mut declared = World::default();
        cfc::resolve(plan, self.policy, &classes, &mut labels, &mut declared)?;
        Ok(Admission {
            plan,
            declared,
            labels,
            clearances: clearances.map(Clone::clone),
            time: self.policy.time,
            class: Box::new(class),
            answers: BTreeMap::new(),
        })
    }

    /// Whether the session may read each value that its event left in its tab,
    /// and show it.
    pub fn may_hold(&self, result: &SessionResult) -> Result<bool, Refusal> {
        let mut dictionary = LabelDictionary::new();
        dictionary
            .advance_positions(self.policy.position)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        let (viewer, display) = self.policy.session(self.session, 0, &dictionary)?;
        for label in result.values.iter().flat_map(|(_, value)| &value.labels) {
            let label = dictionary.intern(label.clone()).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            for clearance in [viewer.clearance(), &display] {
                if !dictionary.can_access_id(clearance, &label).map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub fn first<'a>(
        &self,
        message: &'a First,
        support: &'a [ConfirmedRow],
        labels: &'a [(u32, Label)],
        include_changes: bool,
    ) -> Result<CheckedFirst<'a>, Refusal> {
        self.first_views(
            message,
            support,
            labels,
            include_changes,
            Default::default(),
        )
    }

    pub fn first_views<'a>(
        &self,
        message: &'a First,
        support: &'a [ConfirmedRow],
        labels: &'a [(u32, Label)],
        include_changes: bool,
        views: views::Image,
    ) -> Result<CheckedFirst<'a>, Refusal> {
        if message.subscription.plan != self.plan.hash()
            || &message.policy != self.policy
            || &message.session != self.session
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let mut used = BTreeSet::new();
        let ids = support.iter().map(|r| r.row.id).collect();
        self.rows(
            &message.subscription,
            message.rows.iter().chain(support),
            &ids,
            &views,
            labels,
            &mut used,
        )?;
        check_table(labels, &used)?;
        let changes = if include_changes {
            Some(message.initial_render_with_views(
                labels,
                support,
                views::diff(&Default::default(), &views),
            )?)
        } else {
            None
        };
        Ok(CheckedFirst {
            message,
            support,
            labels,
            changes,
            views,
        })
    }

    fn rows<'b>(
        &self,
        request: &BrowserSubscription,
        rows: impl Iterator<Item = &'b ConfirmedRow>,
        support: &BTreeSet<[u8; 32]>,
        views: &views::Image,
        labels: &[(u32, Label)],
        used: &mut BTreeSet<u32>,
    ) -> Result<(), Refusal> {
        let policy = self.policy;
        let mut dictionary = LabelDictionary::new();
        dictionary.advance_positions(policy.position).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        let (viewer, display) = policy.session(self.session, 0, &dictionary)?;
        let mut classes = PlanTable::new();
        for (id, label) in labels {
            let resolved = dictionary.intern(label.clone()).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if *id == 0 || classes.insert(*id, resolved).is_some() {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
        }
        let plan = self.plan.executable();
        let rows = rows.collect::<Vec<_>>();
        used.extend(policy.bindings.values());
        for entry in &rows {
            let row = &entry.row;
            let relation = plan.relations.get(&entry.relation).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            let partition = match relation.scope {
                Scope::PerSpace => 0,
                Scope::PerUser => policy.partition,
                Scope::PerSession => {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    });
                }
            };
            if row.partition != partition || entry.expired(policy.time) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            used.insert(row.labels.existence);
            for id in row.fields.keys().chain(row.field_labels.keys()) {
                used.insert(*row.field_labels.get(id).unwrap_or(&row.labels.derived));
            }
            if !portable_header(row) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
        }
        let mut world = materialize(
            policy,
            plan,
            rows.into_iter().cloned(),
            &mut dictionary,
            &classes,
        )?;
        // Session rows are synthesized from plan literals. Only defaults read
        // by this projection can reach a sink. Every transmitted row, including
        // support for a nested view, still needs a complete clearance check.
        let mounted = std::iter::once(request.view).chain(views.keys().map(|&(id, _)| id));
        let session_fields = views::session_fields(
            plan,
            policy,
            mounted.filter(|id| plan.views.contains_key(id)),
        );
        let clearances = [viewer.clearance(), &display];
        for (key, row) in &world.rows {
            let def = &plan.relations[&key.relation];
            check_existence(&world, key, &row.existence, clearances, &mut dictionary)?;
            for (field, value) in &row.fields {
                if def.scope == Scope::PerSession
                    && !def.presence()
                    && !session_fields.contains(&FieldUse {
                        relation: key.relation,
                        field: *field,
                    })
                {
                    continue;
                }
                let column = (key.relation, *field);
                check_field(
                    &world,
                    plan,
                    column,
                    Some(value),
                    clearances,
                    &mut dictionary,
                )?;
            }
        }
        let identity = prediction_identity(&self.session.id);
        let sub = Subscription {
            space: request.space.clone(),
            instance: request.instance.clone(),
            plan: request.plan,
            view: request.view,
            session: viewer,
            display,
            parameters: request
                .params
                .iter()
                .map(|p| crate::eval::constant_datum(p, &dictionary.public()))
                .collect(),
            window: if views.contains_key(&(request.view, 0)) {
                Default::default()
            } else {
                request.window.clone()
            },
        };
        let bindings = PlanTable::new();
        let authority = PlanTable::new();
        views::restore_support(plan, views, &sub, &mut dictionary)?;
        let delivered = views::restore(plan, views, &mut dictionary)?;
        for output in delivered.values() {
            for clearance in [sub.session.clearance(), &sub.display] {
                if !dictionary
                    .can_access_id(clearance, &output.existence)
                    .map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?
                {
                    return Err(cfc::Cause::Clearance.refused());
                }
                for row in &output.rows {
                    if !cfc::readable(&row.record, clearance, &mut dictionary).map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })? {
                        return Err(cfc::Cause::Clearance.refused());
                    }
                }
            }
        }
        let mut check = |world: &World| {
            let mut evaluator = Evaluator::new(
                self.plan,
                world,
                &sub.session,
                &identity,
                &bindings,
                &authority,
            );
            evaluator.delivered = Some((&delivered, &sub.parameters));
            crate::subs::check_projection(&evaluator, &sub, &mut dictionary, BUDGET)
        };
        check(&world)?;
        if !support.is_empty() {
            world
                .rows
                .retain(|key, _| !support.contains(key.id.as_bytes()));
            check(&world)?;
        }
        Ok(())
    }
}

impl First {
    /// Computes the portable first paint in a fresh mount namespace.
    pub fn initial_render(&self, labels: &[(u32, Label)]) -> Result<BrowserBatch, Refusal> {
        self.initial_render_with_support(labels, &[])
    }

    pub fn initial_render_with_support(
        &self,
        labels: &[(u32, Label)],
        support: &[ConfirmedRow],
    ) -> Result<BrowserBatch, Refusal> {
        self.initial_render_with_views(labels, support, Default::default())
    }

    pub fn initial_render_with_views(
        &self,
        labels: &[(u32, Label)],
        support: &[ConfirmedRow],
        changes: views::Changes,
    ) -> Result<BrowserBatch, Refusal> {
        let mut baseline = self.clone();
        baseline.sequence = 1;
        let mut core = BrowserCore::default();
        core.first_with_views(baseline, support.to_vec(), labels.to_vec(), changes)?;
        core.tick_composed(self.policy.time as f64 * 1000.)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn presence_requirements(
    policies: &PlanTable<PolicyId, PolicyDef>,
    policy: &BrowserPolicy,
    relation: &RelationPolicies,
    def: &FieldDef,
) -> Result<Vec<commonfabric_core_kernel::IntegrityPattern>, Refusal> {
    if relation.authorized_writers.is_some() {
        return Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        });
    }
    let mut required = Vec::new();
    for id in [
        def.ty.requires_integrity,
        def.write_ceiling,
        def.floor,
        relation.write_ceiling,
        relation.declared_floor,
    ]
    .into_iter()
    .flatten()
    {
        let declaration = policies.get(&id).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        if declaration.authorized_writers.is_some() {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        if let Some(patterns) = policy.floors.get(&id).filter(|p| !p.is_empty()) {
            required.extend_from_slice(patterns);
        } else if declaration.integrity != IntegrityExpr::None {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
    }
    Ok(required)
}

#[cfg(not(target_arch = "wasm32"))]
impl Release<'_> {
    /// Resolves a room grant against the materialized subscription image.
    pub fn presence_grant(
        &self,
        cap: commonfabric_core_store::schema::Role,
        world: &World,
        display: &Clearance,
        field: &FieldUse,
        labels: &mut LabelDictionary,
    ) -> Result<presence::Grant, Refusal> {
        let plan = self.plan;
        let role = self
            .policy
            .viewer_role
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?
            .min(cap);
        let def = &plan.relations[&field.relation].fields[&field.field];
        let label = presence::declared(world, field)?;
        let declared = views::portable(labels, label)?;
        let mut readable = labels.can_access_id(display, label).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        if def.storage == StorageClass::CollaborativeText {
            readable &= self.policy.inputs.iter().any(|(input, binding)| {
                binding == field && world.may_receive_presence(labels, display, *input)
            });
        }
        let relation = &plan.relations[&field.relation].policies;
        let required = presence_requirements(&plan.policies, self.policy, relation, def)?;
        let mut grant =
            presence::Grant::resolve(role, &self.session.principal, readable, declared, &required);
        for id in [relation.write_ceiling, def.write_ceiling]
            .into_iter()
            .flatten()
        {
            let ceiling = world.policies.get(&id).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            grant.ceilings.push(views::portable(labels, ceiling)?);
        }
        Ok(grant)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Recipient {
    /// Resolves the current subscription against exactly the labels admitted
    /// with its image. No room identifier comes from the publisher.
    pub fn presence_grants(
        &self,
        id: u32,
        plan: &VerifiedPlan,
        cap: commonfabric_core_store::schema::Role,
    ) -> Result<Vec<(FieldUse, presence::Grant)>, Refusal> {
        let sub = self.subscriptions.get(&id).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
        if plan.hash() != sub.request.plan {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let fields = presence::fields(plan, &sub.policy, sub.request.view);
        if fields.is_empty() {
            return Ok(vec![]);
        }
        let mut labels = LabelDictionary::default();
        let mut classes = PlanTable::new();
        for (&key, label) in &self.labels {
            classes.insert(
                key,
                labels.intern(label.clone()).map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?,
            );
        }
        let world = materialize(
            &sub.policy,
            plan,
            sub.rows.values().cloned(),
            &mut labels,
            &classes,
        )?;
        let (_, display) = sub.policy.session(&self.session, 0, &labels)?;
        let release = Release {
            plan,
            session: &self.session,
            policy: &sub.policy,
        };
        let mut grants = Vec::new();
        for field in fields {
            let grant = release.presence_grant(cap, &world, &display, &field, &mut labels)?;
            grants.push((field, grant));
        }
        Ok(grants)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod presence_tests {
    use super::*;
    use commonfabric_core_kernel::IntegrityPattern;

    #[test]
    fn presence_requires_every_declared_floor_and_refuses_handler_authority() {
        let id = PolicyId(1);
        let mut policies = PlanTable::from([(
            id,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: Default::default(),
                },
                integrity: IntegrityExpr::All { terms: vec![] },
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        )]);
        let mut relation = RelationPolicies::default();
        let mut def = FieldDef {
            ty: FieldType {
                ty: TypeId(1),
                optional: true,
                requires_integrity: None,
            },
            nested_path: None,
            storage: StorageClass::Presence,
            default: None,
            floor: None,
            write_ceiling: None,
        };
        let by = IntegrityPattern::AuthoredBy {
            sender: Some("ada".into()),
            message_id: None,
        };
        for position in 0..5 {
            def.ty.requires_integrity = (position == 0).then_some(id);
            def.write_ceiling = (position == 1).then_some(id);
            def.floor = (position == 2).then_some(id);
            relation.write_ceiling = (position == 3).then_some(id);
            relation.declared_floor = (position == 4).then_some(id);
            let mut policy = BrowserPolicy::default();
            let check =
                |policy: &BrowserPolicy| presence_requirements(&policies, policy, &relation, &def);
            assert_eq!(
                check(&policy),
                Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })
            );
            policy.floors.insert(id, vec![]);
            assert_eq!(
                check(&policy),
                Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })
            );
            policy.floors.insert(id, vec![by.clone()]);
            assert_eq!(check(&policy), Ok(vec![by.clone()]));
        }
        let policy = BrowserPolicy::default();
        let declaration = policies.get_mut(&id).unwrap();
        declaration.integrity = IntegrityExpr::None;
        declaration.authorized_writers = Some(Confidentiality {
            clauses: Default::default(),
        });
        assert_eq!(
            presence_requirements(&policies, &policy, &relation, &def),
            Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })
        );
        relation.declared_floor = None;
        relation.authorized_writers = Some(id);
        assert_eq!(
            presence_requirements(&policies, &policy, &relation, &def),
            Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })
        );
    }
}
