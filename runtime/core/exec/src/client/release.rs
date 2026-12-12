//! Admission of immutable delivery batches at the server release boundary.
use super::*;
use crate::{VerifiedPlan, cfc};
use commonfabric_core_kernel::Label;

/// The authenticated session and current verified plan for one delivery.
pub struct Release<'a> {
    pub plan: &'a VerifiedPlan<'a>,
    pub session: &'a BrowserSession,
    pub policy: &'a BrowserPolicy,
}

/// A baseline and its support rows checked together before serialization.
pub struct CheckedFirst<'a> {
    message: &'a First,
    support: &'a [ConfirmedRow],
    labels: &'a [(u32, Label)],
    changes: Option<RenderBatch>,
}

type FirstParts<'a> = (
    &'a First,
    &'a [ConfirmedRow],
    &'a [(u32, Label)],
    Option<&'a RenderBatch>,
);

impl CheckedFirst<'_> {
    pub fn parts(&self) -> FirstParts<'_> {
        (
            self.message,
            self.support,
            self.labels,
            self.changes.as_ref(),
        )
    }
}

/// A frame whose row edits passed the same checks as a baseline.
pub struct CheckedFrame<'a> {
    message: &'a Frame,
    labels: &'a [(u32, Label)],
}

impl<'a> CheckedFrame<'a> {
    pub fn parts(&self) -> (&Frame, &[(u32, Label)]) {
        (self.message, self.labels)
    }

    pub fn check(
        message: &'a Frame,
        labels: &'a [(u32, Label)],
        releases: &BTreeMap<u32, Release<'_>>,
    ) -> Result<Self, Refusal> {
        let mut used = BTreeSet::new();
        for delta in &message.deltas {
            let release = releases.get(&delta.subscription).ok_or(Refusal::Refused)?;
            if delta.policy.as_ref() != Some(release.policy) {
                return Err(Refusal::Refused);
            }
            release.rows(
                delta.edits.iter().filter_map(|edit| match edit {
                    RowEdit::Put(row) => Some(row.as_ref()),
                    _ => None,
                }),
                labels,
                &mut used,
            )?;
        }
        check_table(labels, &used)?;
        Ok(Self { message, labels })
    }
}

fn check_table(labels: &[(u32, Label)], used: &BTreeSet<u32>) -> Result<(), Refusal> {
    if labels.iter().any(|(id, _)| !used.contains(id)) {
        return Err(Refusal::Refused);
    }
    Ok(())
}

impl Release<'_> {
    pub fn first<'a>(
        &self,
        message: &'a First,
        support: &'a [ConfirmedRow],
        labels: &'a [(u32, Label)],
        include_changes: bool,
    ) -> Result<CheckedFirst<'a>, Refusal> {
        if message.subscription.plan != self.plan.hash()
            || &message.policy != self.policy
            || &message.session != self.session
        {
            return Err(Refusal::Refused);
        }
        let mut used = BTreeSet::new();
        self.rows(message.rows.iter().chain(support), labels, &mut used)?;
        check_table(labels, &used)?;
        let changes = if include_changes {
            let mut first = message.clone();
            first.rows.extend_from_slice(support);
            Some(first.initial_render(labels)?)
        } else {
            None
        };
        Ok(CheckedFirst {
            message,
            support,
            labels,
            changes,
        })
    }

    fn rows<'b>(
        &self,
        rows: impl Iterator<Item = &'b ConfirmedRow>,
        labels: &[(u32, Label)],
        used: &mut BTreeSet<u32>,
    ) -> Result<(), Refusal> {
        let policy = self.policy;
        let mut dictionary = LabelDictionary::new();
        dictionary
            .advance_positions(policy.position)
            .map_err(|_| Refusal::Refused)?;
        let (viewer, display) = policy.session(self.session, 0, &dictionary)?;
        let mut classes = BTreeMap::new();
        for (id, label) in labels {
            let resolved = dictionary
                .intern(label.clone())
                .map_err(|_| Refusal::Refused)?;
            if *id == 0 || classes.insert(*id, resolved).is_some() {
                return Err(Refusal::Refused);
            }
        }
        let plan = self.plan.executable();
        let rows = rows.collect::<Vec<_>>();
        used.extend(policy.bindings.values());
        for entry in &rows {
            let row = &entry.row;
            let relation = plan
                .relations
                .get(&entry.relation)
                .ok_or(Refusal::Refused)?;
            let partition = match relation.scope {
                Scope::PerSpace => 0,
                Scope::PerUser => policy.partition,
                Scope::PerSession => return Err(Refusal::Refused),
            };
            if row.partition != partition
                || row
                    .expiry
                    .is_some_and(|end| end < 0 || (end as u64) < policy.time)
            {
                return Err(Refusal::Refused);
            }
            used.insert(row.labels.existence);
            for id in row.fields.keys().chain(row.field_labels.keys()) {
                used.insert(*row.field_labels.get(id).unwrap_or(&row.labels.derived));
            }
            // Header evidence without a portable representation cannot be discarded.
            if row.labels.declared != 0
                || row.labels.integrity != 0
                || row.labels.link != 0
                || !row.reference_labels.is_empty()
            {
                return Err(Refusal::Refused);
            }
        }
        let world = materialize(
            policy,
            plan,
            rows.into_iter().cloned(),
            &mut dictionary,
            &classes,
        )?;
        for (key, row) in &world.rows {
            let def = &plan.relations[&key.relation];
            let base = cfc::membership(&world, key.relation, &mut dictionary)?;
            let existence = dictionary
                .join_ids(&base, &row.existence)
                .map_err(|_| Refusal::Refused)?;
            for clearance in [viewer.clearance(), &display] {
                if !dictionary
                    .can_access_id(clearance, &existence)
                    .map_err(|_| Refusal::Refused)?
                {
                    return Err(Refusal::Refused);
                }
            }
            for (field, value) in &row.fields {
                let value = cfc::project_field(
                    &world,
                    (key.relation, *field),
                    &def.fields[field].ty,
                    Some(value),
                    &mut dictionary,
                )?;
                for clearance in [viewer.clearance(), &display] {
                    if !cfc::readable(&value, clearance, &mut dictionary)
                        .map_err(|_| Refusal::Refused)?
                    {
                        return Err(Refusal::Refused);
                    }
                }
                for hole in plan
                    .templates
                    .values()
                    .flat_map(|t| t.holes.values())
                    .filter(|hole| hole.field == *field && hole.ty == def.fields[field].ty.ty)
                {
                    if !cfc::sink_allowed(&hole.sink, &value, &world, &display, &mut dictionary)? {
                        return Err(Refusal::Refused);
                    }
                }
            }
        }
        Ok(())
    }
}

impl First {
    /// Computes the portable first paint in a fresh mount namespace.
    pub fn initial_render(&self, labels: &[(u32, Label)]) -> Result<RenderBatch, Refusal> {
        let mut baseline = self.clone();
        baseline.sequence = 1;
        let mut core = BrowserCore::default();
        core.first_with_labels(baseline, labels.to_vec())?;
        core.tick(self.policy.time as f64 * 1000.)
    }
}
