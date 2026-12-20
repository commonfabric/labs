//! Accumulates both sides of every matched change before the batch coalesces.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::RuleMode;
use commonfabric_core_kernel::{FactoredLabel, LabelDictionary};
use commonfabric_core_store::schema::outcome::ReasonClass;
use commonfabric_core_store::{
    binding::{Error, Result, Row},
    labels::LabelStore,
    log::RefusalReason,
    sequencer::{EventOverlay, OverlayView, RowId},
    two_commit::{Handoff, SpaceId, Ticket},
};

use super::scheduler::{Rule, Trigger};

fn join(a: &FactoredLabel, b: &FactoredLabel) -> Result<FactoredLabel> {
    let mut d = LabelDictionary::new();
    let mut run = || -> std::result::Result<_, commonfabric_core_kernel::KernelFault> {
        let a = d.intern(a.clone())?;
        let b = d.intern(b.clone())?;
        let result = d.join_ids(&a, &b)?;
        Ok(d.resolve(&result)?.clone())
    };
    run().map_err(|_| Error::Format("Invalid trigger label"))
}

fn class(labels: &LabelStore, id: u32) -> Result<FactoredLabel> {
    if id == 0 {
        return Ok(FactoredLabel::default());
    }
    labels
        .label(id)
        .and_then(|handle| labels.dictionary().resolve(handle).ok())
        .cloned()
        .ok_or(Error::Format("Unresolved rule label"))
}

fn row_label(labels: &LabelStore, row: &Row) -> Result<FactoredLabel> {
    let h = row.labels;
    let mut label = class(labels, h.existence)?;
    for id in [h.declared, h.derived, h.integrity, h.link]
        .into_iter()
        .chain(row.field_labels.values().copied())
        .chain(row.visibility.values().copied())
        .chain(
            row.reference_labels
                .values()
                .flat_map(|r| [r.link, r.supplier, r.requirement]),
        )
    {
        label = join(&label, &class(labels, id)?)?;
    }
    Ok(label)
}

/// Requires the trigger to flow to every affected destination, including
/// membership on removal. The host checks the handler's other dependencies.
pub(super) fn check_flow(
    labels: &LabelStore,
    trigger: &FactoredLabel,
    view: &OverlayView<'_>,
    overlay: &EventOverlay,
) -> std::result::Result<(), RefusalReason> {
    let refused = || RefusalReason::class(ReasonClass::Policy);
    let mut d = LabelDictionary::new();
    let source = d.intern(trigger.clone()).map_err(|_| refused())?;
    let mut fits = |id| {
        let target = d
            .intern(class(labels, id).map_err(|_| refused())?)
            .map_err(|_| refused())?;
        if d.can_write_ids(&source, &target) == Ok(true) {
            Ok(())
        } else {
            Err(refused())
        }
    };
    for (_, row) in &overlay.upserts {
        fits(row.labels.existence)?;
        for field in row.fields.keys() {
            fits(
                row.field_labels
                    .get(field)
                    .copied()
                    .unwrap_or(row.labels.derived),
            )?;
        }
    }
    for &(rel, id) in &overlay.deletes {
        if let Some(before) = view.get(rel, &id).map_err(|_| refused())? {
            fits(before.labels.existence)?
        }
    }
    for request in &overlay.outbox {
        fits(request.label)?
    }
    Ok(())
}

pub(super) struct Changes<'a> {
    pub source: SpaceId,
    pub generation: u64,
    pub batch: u64,
    pub parent: Option<&'a Handoff>,
    pub waiting: &'a [super::scheduler::Waiting],
    pub staged: Vec<Handoff>,
}

impl Changes<'_> {
    /// Called by the sequencer's final check, after version guards and admission.
    pub fn observe(
        &mut self,
        rules: &[Rule],
        labels: &LabelStore,
        view: &OverlayView<'_>,
        overlay: &EventOverlay,
        writer: [u8; 32],
    ) -> Result<()> {
        for declared in rules {
            let mut resolved;
            let rule = if matches!(declared.trigger, Trigger::Writer { .. }) {
                resolved = declared.clone();
                resolved.principal = writer;
                &resolved
            } else {
                declared
            };
            let (Trigger::Writes {
                space,
                relation,
                ref keys,
            }
            | Trigger::Writer {
                space,
                relation,
                ref keys,
            }) = rule.trigger
            else {
                continue;
            };
            if space != self.source {
                continue;
            }
            let mut matched = BTreeMap::new();
            let mut record = |id: RowId, after: Option<&Row>| -> Result<()> {
                if !keys.contains(&id) {
                    return Ok(());
                }
                let before = view.get(relation, &id)?;
                for row in before.as_ref().into_iter().chain(after) {
                    let label = row_label(labels, row)?;
                    let combined = match matched.remove(&id) {
                        Some(old) => join(&old, &label)?,
                        None => label,
                    };
                    matched.insert(id, combined);
                }
                Ok(())
            };
            for (rel, row) in &overlay.upserts {
                if *rel == relation {
                    record(row.id, Some(row))?
                }
            }
            for &(rel, id) in &overlay.deletes {
                if rel == relation {
                    record(id, None)?
                }
            }
            if rule.mode == RuleMode::EveryOccurrence {
                if let Some((key, mut label)) = matched.pop_first() {
                    for other in matched.values() {
                        label = join(&label, other)?
                    }
                    self.push(rule, key, label)?;
                }
            } else {
                for (key, label) in matched {
                    self.push(rule, key, label)?
                }
            }
        }
        Ok(())
    }

    /// Carries the greatest causal depth and every trigger label across merges.
    pub fn push(&mut self, rule: &Rule, key: RowId, mut label: FactoredLabel) -> Result<()> {
        let mut depth = 1;
        if let Some(parent) = self.parent {
            depth = parent
                .depth
                .checked_add(1)
                .ok_or(Error::Format("Rule depth overflow"))?;
            label = join(&label, &parent.label)?;
        }
        let same = |h: &&Handoff| {
            h.ticket.source == self.source
                && h.destination == rule.destination
                && h.rule == rule.id
                && h.principal == rule.principal
                && h.key == key
                && self.parent.is_none_or(|parent| h.ticket != parent.ticket)
        };
        if rule.mode == RuleMode::LatestState {
            if let Some(index) = self.staged.iter().position(|h| same(&h)) {
                let h = &mut self.staged[index];
                h.label = join(&h.label, &label)?;
                h.depth = h.depth.max(depth);
                h.held_until = None;
                return Ok(());
            }
            if let Some(prior) = self.waiting.iter().map(|w| &w.firing).find(same) {
                let mut h = prior.clone();
                h.label = join(&h.label, &label)?;
                h.depth = h.depth.max(depth);
                h.held_until = None;
                self.staged.push(h);
                return Ok(());
            }
        }
        if self.staged.len() >= 1 << 31 {
            return Err(Error::Format("Too many firings"));
        }
        let ordinal = self
            .staged
            .len()
            .try_into()
            .map_err(|_| Error::Format("Too many firings"))?;
        self.staged.push(Handoff {
            ticket: Ticket {
                source: self.source,
                generation: self.generation,
                batch: self.batch,
                ordinal,
            },
            destination: rule.destination,
            rule: rule.id,
            key,
            depth,
            label,
            principal: rule.principal,
            target: rule.target,
            plan: rule.plan,
            held_until: None,
        });
        Ok(())
    }
}
