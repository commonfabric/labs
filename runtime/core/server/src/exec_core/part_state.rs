//! The state of an application (DATA-36). Only the server's walk of
//! the installed templates supplies the site, owner and field numbers.

use super::*;
use commonfabric_core_exec::{Datum, Reference, RowKey, World, cfc::PartPolicies};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::instances::{Labeled, StateKey};

#[derive(Clone)]
pub(super) struct Place {
    pub address: Address,
    pub existence: TimedLabel,
}

impl Place {
    pub fn at(
        parent: Option<&Self>,
        instance: [u8; 32],
        lineage: LineageId,
        site: &SubPlanUse,
        owner: &client::projected::Owner,
        choice: Option<(LineageId, ViewId, &Datum)>,
        labels: &mut LabelDictionary,
    ) -> Option<Self> {
        let mut existence = owner.row.record.label.clone();
        for label in owner.selected_by.iter().chain(parent.map(|p| &p.existence)) {
            existence = labels.join_ids(&existence, label).ok()?;
        }
        let owner = match site.mode {
            SubPlanMode::NewSpace => return None,
            SubPlanMode::Once => {
                parent.map_or(Id::from_bytes(instance), |place| place.address.owner)
            }
            SubPlanMode::PerRow { .. } => owner.row.id,
        };
        let site =
            commonfabric_core_exec::instances::part_site(parent.map(|p| p.address.site), site.site);
        let site = if let Some((lineage, view, value)) = choice {
            existence = labels.join_ids(&existence, &value.label).ok()?;
            if let Value::Some(inner) = &*value.value {
                existence = labels.join_ids(&existence, &inner.label).ok()?;
            }
            commonfabric_core_exec::instances::chosen_site(site, lineage, view)
        } else {
            site
        };
        Some(Self {
            address: Address {
                owner,
                site,
                instance,
                lineage: parent.map_or(lineage, |p| p.address.lineage),
            },
            existence,
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Address {
    pub owner: Id,
    pub site: SiteId,
    pub instance: [u8; 32],
    pub lineage: LineageId,
}

impl Address {
    /// The text mapper operates on ordinary rows. Only the value, label
    /// and edit history survive this temporary row.
    pub fn text_seed(
        &self,
        field: commonfabric_core_store::sequencer::text::Field,
        partition: u32,
        value: &Labeled,
    ) -> binding::Row {
        let label = value.label;
        binding::Row {
            id: field.row,
            partition,
            owner: *self.owner.as_bytes(),
            issuer: None,
            labels: binding::RowLabels {
                declared: label,
                derived: label,
                existence: label,
                link: label,
                integrity: label,
            },
            expiry: None,
            version: 0,
            occurrence: None,
            fields: [(field.field, value.value.clone())].into(),
            field_labels: [(field.field, label)].into(),
            reference_labels: Default::default(),
            visibility: Default::default(),
        }
    }

    // A site may declare several fields of one scope. The storage visitor
    // keeps the value and label of each field together under its own key.
    pub fn column(&self, field: &FieldUse) -> SiteId {
        commonfabric_core_exec::instances::state_column(self.site, field.relation, field.field)
    }

    pub fn tab(
        &self,
        space: [u8; 32],
        field: &FieldUse,
    ) -> ([u8; 32], [u8; 32], PlanHash, [u8; 32], FieldUse) {
        (
            space,
            self.instance,
            PlanHash(self.site.0),
            *self.owner.as_bytes(),
            field.clone(),
        )
    }

    pub fn read(
        &self,
        snapshot: &binding::Snapshot<'_>,
        actor: PrincipalId,
        scope: Scope,
        field: &FieldUse,
    ) -> binding::Result<Option<Labeled>> {
        let key = StateKey {
            site: self.column(field),
            lineage: self.lineage,
            partition: match scope {
                Scope::PerSpace => &[0],
                Scope::PerUser => &actor.0,
                Scope::PerSession => return Err(binding::Error::Format("A tab has no stored row")),
            },
        };
        Ok(snapshot
            .owned_state(key, &[self.owner])?
            .remove(&self.owner))
    }
}

pub(crate) type Rows = BTreeMap<RowKey, Address>;

/// Both the delivered view and the event replay use the same sparse join.
/// The view reads a value, and the handler gets the row that supplied it.
#[allow(clippy::too_many_arguments)]
pub(super) fn bind(
    source: &mut impl mounts::Source,
    eval: &Evaluator,
    part: &ExecutablePlan,
    policies: &PartPolicies,
    address: Address,
    existence: &TimedLabel,
    fields: &BTreeMap<InputId, FieldUse>,
    values: &mut BTreeMap<InputId, Datum>,
    passed: impl Fn(&InputId) -> bool,
    labels: &mut LabelDictionary,
) -> Option<(Rows, BTreeMap<RowKey, commonfabric_core_exec::Row>)> {
    let mut rows = BTreeMap::new();
    let mut addresses = Rows::new();
    let actor = source.reader()?;
    let user = actor.0.map(u16::from);
    for (&id, field) in fields {
        let input = &part.inputs[&id];
        if input.wish.is_some() || input.scope.is_none() {
            continue;
        }
        // The read input and the writable alias can be supplied separately.
        // An explicit read stays bound to the page.
        let aliases = || {
            fields.iter().filter_map(|(&state, binding)| {
                (binding == field && part.inputs[&state].scope.is_none() && !passed(&state))
                    .then_some(state)
            })
        };
        if (passed(&id) || values.contains_key(&id)) && aliases().next().is_none() {
            continue;
        }
        let relation = &part.relations[&field.relation];
        let column = &relation.fields[&field.field];
        let default = match column.default {
            Some(id) => {
                let Constant::Value { value, .. } = &part.constants[id.0 as usize] else {
                    continue;
                };
                Some(value)
            }
            None if column.ty.optional || values.contains_key(&id) => None,
            None => continue,
        };
        let partition = match relation.scope {
            Scope::PerSpace => Partition::Space,
            Scope::PerUser => Partition::User(&user),
            Scope::PerSession => Partition::Session(&user),
        };
        let row = RowKey {
            relation: field.relation,
            id: mint(
                eval.identity,
                &Cause::State {
                    owner: address.owner,
                    site: address.site,
                    partition,
                },
            ),
        };
        let floor = policies.field_label(part, field, labels)?;
        let floor = labels.join_ids(existence, &floor).ok()?;
        let stored = source.field(&address, relation.scope, field)?;
        let datum = if let Some((value, shape)) = stored {
            let label = labels.intern(shape).ok()?;
            let label = labels.join_ids(&floor, &label).ok()?;
            client::decode_field(part, column.ty.ty, value, &label).ok()?
        } else if let Some(value) = values.get(&id) {
            let mut initial = value.clone();
            initial.label = labels.join_ids(&floor, &initial.label).ok()?;
            initial
        } else {
            default.map_or_else(
                || Datum::new(Value::Undefined, floor.clone()),
                |value| commonfabric_core_exec::eval::constant_datum(value, &floor),
            )
        };
        let reference = |writable| {
            Datum::new(
                Value::Reference(Reference::Field {
                    row: row.clone(),
                    field: field.field,
                    writable,
                }),
                floor.clone(),
            )
        };
        values.entry(id).or_insert_with(|| {
            if column.storage == StorageClass::CollaborativeText {
                reference(false)
            } else {
                datum.clone()
            }
        });
        for state in aliases() {
            values.insert(state, reference(true));
        }
        addresses.insert(row.clone(), address.clone());
        let stored = rows
            .entry(row)
            .or_insert_with(|| commonfabric_core_exec::Row {
                existence: existence.clone(),
                fields: Default::default(),
            });
        stored.fields.insert(field.field, datum);
    }
    Some((addresses, rows))
}

pub(super) fn enter(
    world: &mut World,
    part: &ExecutablePlan,
    rows: BTreeMap<RowKey, commonfabric_core_exec::Row>,
    policies: &PartPolicies,
    source: &mut impl mounts::Source,
    labels: &mut LabelDictionary,
) -> Option<()> {
    use commonfabric_core_exec::runtime::Destination;
    let actor = source.reader()?;
    let mut texts = Vec::new();
    for (key, row) in rows {
        let relation = &part.relations[&key.relation];
        let declared = &relation.policies;
        if relation.scope != Scope::PerSpace {
            world
                .partitions
                .insert(key.clone(), partition(actor).to_le_bytes().to_vec());
        }
        world.existence.insert(key.relation, row.existence.clone());
        for &field in row.fields.keys() {
            let column = FieldUse {
                relation: key.relation,
                field,
            };
            let floor = policies.field_label(part, &column, labels)?;
            let floor = labels.join_ids(&row.existence, &floor).ok()?;
            world
                .field_labels
                .insert((key.relation, field), floor.clone());
            let def = &relation.fields[&field];
            if def.storage == StorageClass::CollaborativeText && relation.scope != Scope::PerSession
            {
                let address = (key.clone(), field);
                texts.push(collaborative::field(part, &address));
            }
            let policy =
                commonfabric_core_exec::cfc::field_destination(world, declared, def, floor).ok()?;
            world
                .destinations
                .insert(Destination::Field(key.relation, field), policy);
        }
        world.rows.insert(key, row);
    }
    // A position may live in another relation of the same application.
    // Restore it only once every holding row has entered the world.
    for field in texts {
        source.restore_part_text(world, part, field, labels)?;
    }
    Some(())
}

/// Restoring anchors can move a range without rewriting its holding
/// column. Deliver the current offsets to both the template and its handler.
pub(super) fn refresh_positions(
    world: &mut World,
    plan: &ExecutablePlan,
    fields: &BTreeMap<InputId, FieldUse>,
    rows: &Rows,
    inputs: &mut BTreeMap<InputId, Datum>,
    passed: impl Fn(&InputId) -> bool,
) {
    for (row, field) in world.positions.keys() {
        if !rows.contains_key(row) {
            continue;
        }
        for (&id, column) in fields {
            if column.relation != row.relation
                || column.field != *field
                || passed(&id)
                || plan.inputs[&id].scope.is_none()
            {
                continue;
            }
            let Some(value) = world
                .rows
                .get(row)
                .and_then(|r| r.fields.get(field))
                .cloned()
            else {
                continue;
            };
            if let Some(capture) = inputs.get_mut(&id) {
                *capture = value.clone();
            }
            let value =
                commonfabric_core_exec::eval::with_presence(plan, plan.inputs[&id].ty, value);
            for (&q, query) in &plan.queries {
                for param in &query.parameters {
                    if matches!(param.source, ParameterSource::Input {input} if input == id) {
                        world.query_parameters.insert((q, param.id), value.clone());
                    }
                }
            }
        }
    }
}

/// A page supplies storage for its parts' controls and shared editors.
/// A separately installed child uses its own instance. A handler that is
/// only exported has no control here that could write the field.
/// The browser can keep session fields when it composes a part. A server
/// mount binds those fields to the tab columns of this connection.
pub(crate) fn keeps(
    assets: &PlanAssets,
    part: &commonfabric_core_exec::VerifiedPlan<'_>,
    include_session: bool,
    bound: impl Fn(&InputId) -> bool,
) -> bool {
    if assets.installed_plan(part.hash()).is_some() {
        return false;
    }
    part.handlers.values().any(|handler| {
        if !handler.bound {
            return false;
        }
        handler.state.values().any(|id| {
            let TypeDef::Reference {
                kind: RefKind::Writable { row_type, field },
            } = part.types[part.inputs[id].ty.0 as usize]
            else {
                return false;
            };
            !bound(id)
                && part.relations.values().any(|r| {
                    (include_session || r.scope != Scope::PerSession)
                        && r.row_type == row_type
                        && r.fields.contains_key(&field)
                })
        })
    }) || part.shared_editors().any(|(_, _, id)| !bound(&id))
}
