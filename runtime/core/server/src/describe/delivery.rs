//! Maps a released subscription to its public fields and scoped positions.

use super::*;
use crate::protocol::{Dictionaries, Positions, ReadOptions, SubscribeMessage};
use commonfabric_core_abi::describe::project_rows;
use std::collections::BTreeSet;

#[derive(Clone)]
pub(crate) struct Delivery {
    pub hash: PlanHash,
    pub instance: [u8; 32],

    pub count: u32,
    export: u32,
    pub slot: u32,
    fields: BTreeSet<u32>,
    space: bool,
    user: bool,
    skip: bool,
}

impl Delivery {
    pub(crate) fn includes(&self, view: u32, field: u32) -> bool {
        (self.slot == view || self.export == view) && self.fields.contains(&field)
    }

    pub fn new(
        hash: PlanHash,
        plan: &ExecutablePlan,
        request: &mut SubscribeMessage,
        options: &ReadOptions,
    ) -> Option<Self> {
        let export = request.view;
        let slot = view(plan, export)?;
        let def = plan.views.get(&slot)?;
        let query = plan.queries.get(&def.query)?;
        let TypeDef::Row { fields } = plan.types.get(def.row_type.0 as usize)? else {
            return None;
        };
        let mut allowed = fields.keys().map(|f| f.0).collect::<BTreeSet<_>>();
        if let Some(output) = plan.interface.outputs.get(&slot) {
            let exported = output
                .fields
                .values()
                .map(|f| f.field.0)
                .collect::<BTreeSet<_>>();
            allowed.retain(|f| exported.contains(f));
        }
        if let Some(columns) = &options.projection {
            if !columns.iter().all(|id| allowed.contains(id)) {
                return None;
            }
            allowed = columns.iter().copied().collect();
        }
        let mut space = false;
        let mut user = false;
        let mut add = |id: &RelationId| {
            match plan.relations.get(id)?.scope {
                Scope::PerSpace => space = true,
                Scope::PerUser => user = true,
                Scope::PerSession => {}
            }
            Some(())
        };
        for input in &def.inputs {
            match input {
                ViewInput::Relation { relation }
                | ViewInput::BindingRelation { relation, .. }
                | ViewInput::NextExpiry { relation } => add(relation)?,
                ViewInput::ThroughField { field, target } => {
                    add(&field.relation)?;
                    add(target)?;
                }
                _ => {}
            }
        }
        let skip = query.row_set_mode == RowSetMode::Skip;
        let count = request.window.count;
        request.view = slot.0;
        request.include_changes = false;
        if options.once || skip || !space {
            request.positions = None;
        } else if !user && let Some(last) = &mut request.positions {
            // The worker records a zero cursor for an unused user partition.
            last.user = Some(0);
        }
        if options.once && count < 65536 {
            request.window.count += 1;
        }
        Some(Self {
            hash,
            instance: request.instance.as_slice().try_into().ok()?,

            count,
            export,
            slot: slot.0,
            fields: allowed,
            space,
            user,
            skip,
        })
    }

    pub fn release(
        &self,
        sub: u32,
        positions: &mut Positions,
        bytes: &mut Vec<u8>,
        delta: bool,
        tables: &mut Dictionaries,
    ) -> Option<()> {
        let (rows, more) = project_rows(bytes, delta, self.slot, &self.fields, self.count)?;
        *bytes = rows;
        // RULING-PENDING(READ-16). A shared counter cannot serve as a cursor
        // for a listing that omits contributions to that counter.
        if self.skip || !self.space {
            positions.space = 0;
        }
        if self.skip || !self.user {
            positions.user = None;
        }
        tables.identifiers.extend(sub.to_le_bytes());
        tables.identifiers.extend(self.instance);
        tables.identifiers.extend(self.hash.0);
        tables.identifiers.extend(self.export.to_le_bytes());
        tables.identifiers.push(more.into());
        Some(())
    }
}
