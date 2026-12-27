//! Chooses the complete inputs that can replace a checked view on the wire.
//! The server keeps its own projection for the next change of the page.

use super::*;
use commonfabric_core_compiler::needs::needs;

/// Bound on the combined input rows that the browser draws for one page.
const MAX_ROWS: usize = 50;

/// A short list can still contain large values outside the view. Leave room
/// for the plan, finished windows and the other subscriptions in the frame.
const MAX_INPUT_BYTES: usize = 512 * 1024;

/// For each view, the complete relations that the browser must have. A view
/// can leave this set during a subscription, but cannot enter it again. A
/// finished window on the wire has no edit that turns it back into a query.
#[derive(Clone, Default)]
pub(super) struct Holds {
    views: BTreeMap<ViewId, BTreeSet<RelationId>>,
    // Last complete list sent to this recipient, by generation, batch and owner.
    lists: BTreeMap<RelationId, (u64, u64, [u8; 32])>,
}

impl Holds {
    pub fn new(
        verified: &commonfabric_core_exec::VerifiedPlan,
        policy: &BrowserPolicy,
        demand: &Demand,
    ) -> Self {
        let plan = verified.executable();
        // A checked destination can share its source with another view.
        // A finished window alone would leave the source in that other copy.
        if demand::checked_destinations(plan)
            || plan.templates.iter().any(|(&id, t)| {
                t.has_reviewed_event()
                    || t.holes.values().any(|h| match &h.sink {
                        SinkClass::Trusted { .. } => true,
                        SinkClass::ComponentProperty { property } => {
                            commonfabric_core_verify::emptied_property(property.index_key())
                        }
                        _ => false,
                    })
                    || checked_value(&t.root, &|hole| {
                        // A verified draft is read only from this session.
                        !verified.text_editor(id, hole).is_some_and(|editor| {
                            policy.inputs.get(&editor.input).is_some_and(|field| {
                                field.field == editor.field
                                    && plan.relations[&field.relation].scope == Scope::PerSession
                            })
                        })
                    })
            })
            || demand.project_children
            || demand.opens_parts
            || !demand.member_interfaces.is_empty()
            || demand.join_responses
            || !demand.projected_editors.is_empty()
            || !demand.prediction.is_empty()
            || !demand.targets.is_empty()
            || !plan.interface.reviewed_writers.is_empty()
            || !plan.interface.text_contracts.is_empty()
            || !plan.interface.text_editors.is_empty()
            || plan.views[&demand.subscription.view].template.is_none()
        {
            return Self::default();
        }
        let mut browser = cursor::BrowserInputs::default();
        cursor::inspect(plan, demand.subscription.view, false, &mut browser);
        if demand.text_properties.is_empty() && browser.predicted.is_empty() {
            return Self::default();
        }
        let controllers = views::controllers(
            plan,
            demand.subscription.view,
            demand.remote.iter().copied(),
        );
        if !views::session_fields(plan, policy, controllers.iter().copied()).is_empty()
            && !demand.projected_only
        {
            // A local change can open a region without asking the server.
            // Keep the session synchronized for a later change of hold.
            return Self::default();
        }
        let mut holds = BTreeMap::new();
        for &id in &demand.remote {
            // A prediction updates holes in its own template. Keep independent
            // lists as windows so their edits need no second read of the list.
            // An ordinary root already holds its editable fields.
            let predicts = demand.projected_only && browser.predicted.contains(&id);
            if !predicts && !demand.text_properties.contains_key(&id) {
                continue;
            }
            if let Some(inputs) = inputs(plan, policy, demand, id) {
                holds.insert(id, inputs);
            }
        }
        Self {
            views: holds,
            lists: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    pub fn relations(&self) -> impl Iterator<Item = RelationId> + '_ {
        self.views.values().flatten().copied()
    }

    pub fn omit(&self, image: &mut views::Image) {
        image.retain(|(view, _), _| !self.views.contains_key(view));
    }

    /// Rechecks the complete input set at the same cut as the finished views.
    /// A missing input withdraws all rows, including those of independent lists.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/143
    pub fn deliver(
        &mut self,
        read: &projection::Read,
        verified: &commonfabric_core_exec::VerifiedPlan,
        image: &mut views::Image,
        withdrawn: bool,
        previous: Option<(&Recipient, u32)>,
    ) -> HostResult<Vec<ConfirmedRow>> {
        if withdrawn {
            self.views.clear();
            self.lists.clear();
        }
        if self.is_empty() {
            return Ok(vec![]);
        }
        let policy = read.policy;
        let plan = verified.executable();
        let reader = read.host.reader(read.actor.principal, policy.instance);
        let directory = reader.selection.directory.as_ref();
        let release = Release {
            plan: verified,
            policy,
            session: read.session,
        };
        let (viewer, display) = checked(policy.session(read.session, 0, read.labels.dictionary()))?;
        let classes = |id| portable_class(read.labels, id).ok();
        let mut admission = checked(release.admission([viewer.clearance(), &display], classes))?;
        let mut available = BTreeMap::new();
        let mut remaining = MAX_ROWS;
        let mut bytes = MAX_INPUT_BYTES;
        let mut lists = BTreeMap::new();
        let requested = self.relations().collect::<BTreeSet<_>>();
        for relation in requested {
            let singleton = policy.inputs.values().any(|f| f.relation == relation);
            if directory.is_some_and(|d| {
                d.borrowed.contains_key(&relation) || singleton && !d.unbound_fields()
            }) {
                continue;
            }
            // The recipient already has every stored field of an unchanged
            // list. Check those rows against the current labels and size limits.
            // A singleton needs its original absence labels before binding.
            let revision = directory.filter(|_| !singleton).map(|d| {
                (
                    read.root.positions().generation,
                    read.revision(plan, relation),
                    d.instance,
                )
            });
            let mut rows = if let Some((recipient, sub)) = previous
                && let Some(revision) = revision
                && self.lists.get(&relation) == Some(&revision)
            {
                recipient
                    .confirmed_rows(sub)
                    .filter(|r| r.relation == relation)
                    .cloned()
                    .collect()
            } else if let Some(rows) = collect(read, plan, &reader, relation, remaining)? {
                rows
            } else {
                continue;
            };
            if let Some(revision) = revision {
                if !rows.iter().all(|r| reader.visible(plan, relation, &r.row)) {
                    continue;
                }
                lists.insert(relation, revision);
            }
            if singleton && let Some(directory) = directory {
                // Filling a default can erase the stored absence label. Both
                // the stored field and the bound value must be readable.
                if !rows.iter().all(|entry| admission.admits(entry))
                    || directory.bind(plan, policy, &mut rows).is_err()
                {
                    continue;
                }
                rows.retain(|entry| entry.relation == relation);
            }
            let fields = &plan.relations[&relation].fields;
            if rows.len() > remaining || singleton && rows.len() != 1 {
                continue;
            }
            if !rows.iter().all(|entry| {
                let row = &entry.row;
                // A newer installation can have fields this plan cannot check.
                row.fields
                    .keys()
                    .chain(row.field_labels.keys())
                    .all(|id| fields.contains_key(&FieldId(*id)))
                    && admission.admits(entry)
            }) {
                continue;
            }
            // Size affects the choice only after every field is readable.
            let size = rows
                .iter()
                .flat_map(|r| r.row.fields.values())
                .map(Stored::decoded_bytes)
                .sum::<usize>();
            let Some(left) = bytes.checked_sub(size) else {
                continue;
            };
            bytes = left;
            remaining -= rows.len();
            // Stored positions span other owners. Only the order of this
            // complete collection belongs on the page (LABEL-81).
            rows.sort_unstable_by(|a, b| {
                (&a.row.occurrence, a.row.id).cmp(&(&b.row.occurrence, b.row.id))
            });
            for (index, entry) in rows.iter_mut().enumerate() {
                entry.row.version = 0;
                if entry.row.occurrence.is_some() {
                    entry.row.occurrence = Some((index as u64).to_be_bytes().to_vec());
                }
            }
            available.insert(relation, rows);
        }
        self.views.retain(|view, inputs| {
            inputs.iter().all(|id| available.contains_key(id))
                && image.iter().any(|((id, _), _)| id == view)
                && image
                    .iter()
                    .all(|((id, _), output)| id != view || output.reason.is_none())
        });
        self.lists = lists;
        self.omit(image);
        Ok(self
            .relations()
            .filter_map(|id| available.remove(&id))
            .flatten()
            .collect())
    }
}

/// A mounted list can use a different hold from its parent. A top-level
/// scan with a client-supplied window stays with the server.
fn inputs(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    id: ViewId,
) -> Option<BTreeSet<RelationId>> {
    let mut relations = BTreeSet::new();
    for input in demand::dependencies(plan, [ViewInput::View { view: id }]) {
        let relation = match input {
            ViewInput::View { view } => {
                // A later installation can replace the index while this
                // instance keeps its plan. Both paths must send the same
                // window, including its labels.
                let query = plan.views[&view].query;
                if plan.interface.index_reads.contains_key(&query) {
                    return None;
                }
                let query = &plan.queries[&query];
                if query.nodes.iter().any(|node| {
                    matches!(
                        node.operator,
                        Operator::PerRow { .. }
                            | Operator::PerRowRef { .. }
                            | Operator::Members { .. }
                            | Operator::Input { .. }
                            | Operator::TextSearch { .. }
                            | Operator::Nearest { .. }
                            | Operator::IndexedSearch { .. }
                            | Operator::RecomputedSearch { .. }
                    )
                }) {
                    return None;
                }
                let functions = needs(plan, query.dependencies(plan).functions);
                if functions.elsewhere || functions.server {
                    return None;
                }
                continue;
            }
            ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => relation,
            ViewInput::Binding { input } if plan.inputs[&input].wish.is_none() => {
                policy.inputs.get(&input)?.relation
            }
            ViewInput::PolicyPosition
            | ViewInput::GrantPosition
            | ViewInput::Viewer
            | ViewInput::CurrentDate
            | ViewInput::TimeBucket { .. } => continue,
            _ => return None,
        };
        let def = &plan.relations[&relation];
        if def.scope != Scope::PerSpace
            || def.source != RelationSource::Stored
            || plan
                .interface
                .field_scopes
                .keys()
                .any(|field| field.relation == relation)
            || demand::carries_instances(plan, def) != Some(false)
            || def
                .fields
                .values()
                .any(|field| field.storage == StorageClass::CollaborativeText)
        {
            return None;
        }
        let mut targets = BTreeSet::new();
        demand::include_type_targets(
            plan,
            def.fields.values().map(|field| field.ty.ty).collect(),
            &mut targets,
        )?;
        if !targets.is_empty() {
            return None;
        }
        if !demand.relations.contains(&relation) {
            relations.insert(relation);
        }
    }
    if relations.is_empty() && !demand.text_properties.contains_key(&id) {
        return None;
    }
    if id == demand.subscription.view
        && matches!(
            plan.queries[&plan.views[&id].query].nodes.first()?.operator,
            Operator::Scan { .. }
        )
    {
        return None;
    }
    if plan
        .templates
        .values()
        .any(|t| t.view == id && !client::projected::sites(&t.root).is_empty())
    {
        return None;
    }
    Some(relations)
}

/// An unbound component can require a public string even when the
/// display can read a private one. Keep its blank replacement on the server.
fn checked_value(node: &TemplateNode, checked: &impl Fn(HoleId) -> bool) -> bool {
    let children = match node {
        TemplateNode::Fragment { children } => children,
        TemplateNode::Element {
            tag,
            attributes,
            children,
            ..
        }
        | TemplateNode::Component {
            component: tag,
            properties: attributes,
            children,
            ..
        } => {
            if (!node.uses_native_properties() || tag.index_key().contains(&b'-'))
                && attributes.iter().any(|(name, value)| {
                    name.index_key() == b"value" && value.hole().is_some_and(checked)
                })
            {
                return true;
            }
            children
        }
        TemplateNode::Guest { .. } => return true,
        _ => return false,
    };
    children.iter().any(|child| checked_value(child, checked))
}

/// Reads just the instance's rows. A directory can serve a window without
/// installing the relation in the sequencer. Count that collection before
/// reading any values so a long list stays a window.
fn collect(
    read: &projection::Read,
    plan: &ExecutablePlan,
    reader: &Reader,
    relation: RelationId,
    limit: usize,
) -> HostResult<Option<Vec<ConfirmedRow>>> {
    let key = key(plan, relation);
    let directory = reader.selection.directory.as_ref();
    // A configured collection in a directory can use several author IDs.
    // It has no single owner to seek. Do not let the size of a sibling
    // instance decide whether the root receives a finished window.
    if directory.is_none() && read.host.directory_instances.is_some() {
        return Ok(None);
    }
    let mut rows = vec![];
    if let Some(source) = read.root.relation(key) {
        let mut slots = source.slots();
        for _ in 0..limit {
            let Some(slot) = slots.next() else {
                return Ok(Some(rows));
            };
            let header = source.row_header(slot).ok_or("Missing row header")?;
            if reader.visible(plan, relation, &header) {
                let Some(row) = source.unindexed_row(slot) else {
                    return Ok(None);
                };
                rows.push(confirmed_row(relation, row));
            }
        }
        if slots.next().is_none() {
            return Ok(Some(rows));
        }
        // Even excluded slots count toward the scan limit. Seek just this
        // owner so a large sibling cannot force a change of representation.
        rows.clear();
    }
    if let Some(directory) = directory {
        let complete = read.store.read_accounted(|snapshot| {
            let owner = &directory.instance;
            let count = snapshot.collection_len(key, owner)?;
            if count > limit {
                return Ok(false);
            }
            snapshot.scan_selected(key, Some(owner), |batch| {
                rows.extend(
                    batch
                        .into_iter()
                        .map(|row| confirmed_row(relation, row.into())),
                );
                Ok(())
            })?;
            Ok(rows.len() == count && rows.iter().all(|r| reader.visible(plan, relation, &r.row)))
        })?;
        if !complete {
            return Ok(None);
        }
    } else {
        return Ok(None);
    }
    Ok(Some(rows))
}
